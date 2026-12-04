//! 从标准输入读取已授权的文档，输出 JSON 或 PNG。

mod archive;
mod docx;
mod xlsx;

use clap::{Parser, ValueEnum};
use liteparse::{LiteParse, LiteParseConfig, types::PdfInput};
use std::io::{self, Read, Write};
use std::num::NonZeroU32;

const MAX_BYTES: usize = 16 * 1024 * 1024;

/// 描述单次解析请求的输出和 OCR 设置。
/// 模型路径指向沙箱内部的只读挂载。
#[derive(Parser)]
struct Args {
    /// Extract document structure without rendering.
    #[arg(long, conflicts_with_all = ["page", "tessdata"])]
    structured: Option<Format>,
    /// Render a single 1-based page instead of extracting text.
    #[arg(long)]
    page: Option<NonZeroU32>,
    /// Mounted, read-only Tesseract model directory for offline OCR.
    #[arg(long, conflicts_with = "page")]
    tessdata: Option<String>,
    /// Plus-separated Tesseract language codes.
    #[arg(long, requires = "tessdata")]
    ocr_language: Option<String>,
}

/// 列出支持直接读取结构的 Office 格式。
/// 每种格式交给独立的正文或单元格解析器。
#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Docx,
    Xlsx,
}

/// 先读取受限大小的输入，再选择结构提取、版面解析或截图。
/// 将结果写到标准输出，由调用方决定如何保存。
#[tokio::main(flavor = "current_thread")]
async fn main() -> io::Result<()> {
    let args = Args::parse();
    let mut input = Vec::new();
    io::stdin()
        .lock()
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut input)?;
    if input.len() > MAX_BYTES {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    if let Some(format) = args.structured {
        let output = match format {
            Format::Docx => docx::parse(&input)?,
            Format::Xlsx => xlsx::parse(&input)?,
        };
        if output.len() > MAX_BYTES {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        return io::stdout().lock().write_all(&output);
    }
    let pdf = liteparse::image_pdf::pdf_or_image_to_pdf(input).map_err(io::Error::other)?;
    if pdf.len() > MAX_BYTES {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    #[cfg(not(feature = "tesseract"))]
    if args.tessdata.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "worker built without Tesseract",
        ));
    }
    let parser = LiteParse::embedded(LiteParseConfig {
        ocr_enabled: args.tessdata.is_some(),
        ocr_language: args.ocr_language.unwrap_or_else(|| "eng".into()),
        num_workers: 1,
        quiet: true,
        max_pages: 100,
        ..Default::default()
    })
    .map_err(io::Error::other)?;
    #[cfg(feature = "tesseract")]
    let parser = match args.tessdata {
        Some(path) => parser.with_ocr_engine(std::sync::Arc::new(
            liteparse::ocr::tesseract::TesseractOcrEngine::offline(path),
        )),
        None => parser,
    };
    let input = PdfInput::Bytes(pdf);
    let output = if let Some(page) = args.page {
        parser
            .screenshot_input(input, Some(vec![page.get()]))
            .await
            .map_err(io::Error::other)?
            .pop()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "page out of range"))?
            .image_bytes
    } else {
        let result = parser.parse_input(input).await.map_err(io::Error::other)?;
        liteparse::output::json::format_json_result(&result, false)
            .map_err(io::Error::other)?
            .into_bytes()
    };
    if output.len() > MAX_BYTES {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    io::stdout().lock().write_all(&output)
}
