//! 在隔离进程中转换 Office 文档并解析 PDF。

#[cfg(target_os = "linux")]
mod models;
#[cfg(target_os = "linux")]
mod plugin;
mod sandbox;

use sandbox::parser_command;
use std::{io, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

/// Foundation Bash 的 LiteParse 命令插件。
/// 创建后注册到 Bash 会话，文档读写继续使用当前请求的 VFS 权限。
#[cfg(target_os = "linux")]
pub use plugin::LiteParsePlugin;

/// 每次请求允许传入和返回的最大字节数。
pub(crate) const MAX_BYTES: usize = 16 * 1024 * 1024;

/// 决定解析进程返回版面、截图或 Office 结构。
/// 截图模式只处理指定的一页。
pub(crate) enum Mode {
    Layout,
    Page(std::num::NonZeroU32),
    Docx,
    Xlsx,
}

/// 将已获授权的 Office 文档送入转换进程。
/// 从标准输出收取 PDF，并限制转换时间和输出大小。
pub(crate) async fn convert(
    executable: &Path,
    format: &str,
    bytes: Vec<u8>,
) -> io::Result<Vec<u8>> {
    let limit = MAX_BYTES.to_string();
    let mut command = Command::new(executable);
    command.args([format, "--input-bytes", &limit, "--pdf-bytes", &limit]);
    run(
        command,
        bytes,
        "Office conversion",
        Duration::from_secs(125),
    )
    .await
}

/// 为每次请求启动独立的进程和网络命名空间。
/// 原生解析器只获取文档字节、运行库和已授权的模型。
pub(crate) async fn parse(
    executable: &Path,
    pdfium: &Path,
    bytes: Vec<u8>,
    mode: Mode,
    tessdata: Option<(&Path, &str)>,
) -> io::Result<Vec<u8>> {
    let mut command = parser_command(
        executable,
        pdfium,
        tessdata.filter(|_| matches!(mode, Mode::Layout)),
    );
    match mode {
        Mode::Layout => {}
        Mode::Docx => {
            command.args(["--structured", "docx"]);
        }
        Mode::Xlsx => {
            command.args(["--structured", "xlsx"]);
        }
        Mode::Page(page) => {
            command.arg("--page").arg(page.to_string());
        }
    }
    run(command, bytes, "Document parsing", Duration::from_secs(45)).await
}

/// 并行写入输入和读取结果，避免管道互相等待。
/// 超时或输出超限时终止进程并等待退出。
async fn run(
    mut command: Command,
    bytes: Vec<u8>,
    operation: &str,
    timeout: Duration,
) -> io::Result<Vec<u8>> {
    let mut child = command
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = child.stdin.take().expect("configured worker stdin");
    let mut stdout = child
        .stdout
        .take()
        .expect("configured worker stdout")
        .take(MAX_BYTES as u64 + 1);
    let mut result = Vec::new();
    let transfer = tokio::time::timeout(timeout, async {
        let send = async move { Ok(stdin.write_all(&bytes).await) };
        let receive = async {
            stdout.read_to_end(&mut result).await?;
            if result.len() > MAX_BYTES {
                return Err(io::Error::from(io::ErrorKind::FileTooLarge));
            }
            Ok(())
        };
        let (sent, ()) = tokio::try_join!(send, receive)?;
        let status = child.wait().await?;
        if status.success() {
            sent?;
        }
        Ok::<_, io::Error>(status)
    })
    .await;
    let status = match transfer {
        Ok(result) => result,
        Err(_) => Err(io::ErrorKind::TimedOut.into()),
    };
    if status.is_err() {
        // 等启动器退出后再返回。启动器退出会关闭命名空间中的子进程。
        let _ = child.kill().await;
    }
    let status = status?;
    if !status.success() {
        return Err(io::Error::other(format!("{operation} failed ({status})")));
    }
    Ok(result)
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
