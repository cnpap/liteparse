//! 转换一份已获授权的 Office 文档。

#[cfg(target_os = "linux")]
mod office;

/// 解析转换参数，启动隔离进程。
/// 转换成功时仅向标准输出写入 PDF。
#[cfg(target_os = "linux")]
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    use clap::Parser;

    let args = office::Args::parse();
    let pdf = office::convert(args).await?;
    std::io::Write::write_all(&mut std::io::stdout().lock(), &pdf)
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "lit-convert requires Linux and bubblewrap",
    ))
}
