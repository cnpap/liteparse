//! 将文档解析命令接入当前 Bash 会话。

use crate::{MAX_BYTES, Mode, convert, models, parse};
use bash::{
    Plugin, Registry,
    bashkit::{self, Builtin, BuiltinContext, ExecResult},
};
use clap::Parser;
use std::{
    io,
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::Semaphore;
use vfs::Session;

/// 保存部署侧的程序路径，供每次请求注册 lit。
/// 同一实例的副本共享并发额度。
#[derive(Clone)]
pub struct LiteParsePlugin {
    converter: PathBuf,
    parser: PathBuf,
    pdfium: PathBuf,
    slots: Arc<Semaphore>,
}

impl LiteParsePlugin {
    /// 接收部署侧安装的转换器、解析器和 PDFium 库。
    /// 程序路径必须独立于当前 Bash 工作目录。
    pub fn new(converter: PathBuf, parser: PathBuf, pdfium: PathBuf) -> io::Result<Self> {
        if [&converter, &parser, &pdfium]
            .iter()
            .any(|path| !path.is_absolute())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected absolute worker and PDFium paths",
            ));
        }
        Ok(Self {
            converter,
            parser,
            pdfium,
            slots: Arc::new(Semaphore::new(2)),
        })
    }
}

impl Plugin for LiteParsePlugin {
    /// 将当前请求的权限会话绑定到 lit 命令。
    /// 注册后每次调用都从同一个虚拟工作区读写文件。
    fn install(&self, registry: &mut Registry<'_>) -> io::Result<()> {
        registry.command(
            "lit",
            Lit {
                session: registry.session().clone(),
                plugin: self.clone(),
            },
        )
    }
}

/// 定义 lit parse 接受的文档、输出及 OCR 参数。
/// 参数组合由命令行语法检查，路径由当前会话解释。
#[derive(Parser)]
struct Args {
    input: PathBuf,
    #[arg(short, long)]
    output: Option<PathBuf>,
    #[arg(long, requires = "tessdata_path")]
    ocr_language: Option<String>,
    #[arg(long)]
    tessdata_path: Option<PathBuf>,
    #[arg(long, requires = "output", conflicts_with_all = ["structured", "tessdata_path"])]
    page: Option<NonZeroU32>,
    #[arg(long, conflicts_with = "tessdata_path")]
    structured: bool,
    #[arg(long, value_parser = ["tesseract"], requires = "tessdata_path")]
    ocr_backend: Option<String>,
}

/// 保存当前请求的文件权限与进程配置。
/// 每次调用都使用这个会话读写工作区。
struct Lit {
    session: Session,
    plugin: LiteParsePlugin,
}

#[async_trait::async_trait]
impl Builtin for Lit {
    /// 校验命令和选项，再交给文档处理流程。
    /// 参数错误和任务失败使用不同退出码，便于脚本处理。
    async fn execute(&self, ctx: BuiltinContext<'_>) -> bashkit::Result<ExecResult> {
        let args = match ctx.args {
            [command, rest @ ..] if command == "parse" => rest,
            _ => return Ok(ExecResult::err("usage: lit parse INPUT [OPTIONS]", 2)),
        };
        let args = match Args::try_parse_from(
            std::iter::once("lit parse").chain(args.iter().map(String::as_str)),
        ) {
            Ok(args) => args,
            Err(error) if error.exit_code() == 0 => return Ok(ExecResult::ok(error.to_string())),
            Err(error) => return Ok(ExecResult::err(error.to_string(), 2)),
        };
        Ok(match self.parse(ctx.cwd, args).await {
            Ok(bytes) => ExecResult::ok(bytes),
            Err(error) => ExecResult::err(format!("lit: {error}"), 1),
        })
    }
}

impl Lit {
    /// 先取得执行额度并检查输出权限，再从工作区读取文档和模型。
    /// 按文档类型转换或解析，最后经同一会话写回结果。
    async fn parse(&self, cwd: &Path, args: Args) -> io::Result<Vec<u8>> {
        let path = cwd.join(args.input);
        let output = args.output.map(|path| cwd.join(path));
        let output = output.as_deref();
        let _permit = self
            .plugin
            .slots
            .acquire()
            .await
            .map_err(io::Error::other)?;
        if let Some(output) = output {
            self.session.check_file_write(output).await?;
        }
        let bytes = self.session.read_limited(&path, MAX_BYTES).await?;
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let mode = if args.structured {
            match ext.as_str() {
                "docx" => Mode::Docx,
                "xlsx" => Mode::Xlsx,
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "--structured requires DOCX or XLSX",
                    ));
                }
            }
        } else if let Some(page) = args.page {
            Mode::Page(page)
        } else {
            Mode::Layout
        };
        let language = args.ocr_language.as_deref().unwrap_or("eng");
        let staging = match args.tessdata_path {
            Some(dir) => Some(models::stage(&self.session, &cwd.join(dir), language).await?),
            None => None,
        };
        let tessdata = staging.as_ref().map(|dir| (dir.path(), language));
        let bytes = match (&mode, ext.as_str()) {
            (Mode::Layout | Mode::Page(_), "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx") => {
                convert(&self.plugin.converter, &ext, bytes).await?
            }
            _ => bytes,
        };
        let result = parse(
            &self.plugin.parser,
            &self.plugin.pdfium,
            bytes,
            mode,
            tessdata,
        )
        .await?;
        if let Some(output) = output {
            self.session.write(output, result).await?;
            return Ok(Vec::new());
        }
        Ok(result)
    }
}
