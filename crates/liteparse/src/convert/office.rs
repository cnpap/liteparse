use clap::{Parser, ValueEnum};
use std::fs::File;
use std::io::{self, Read, Seek};
use std::num::NonZeroUsize;
use std::os::fd::FromRawFd;
use std::process::Stdio;
use std::time::Duration;
use tokio::{io::AsyncReadExt, process::Command};

/// 描述转换格式及输入输出上限。
/// 启动时检查参数，避免把任意扩展名交给转换器。
#[derive(Parser)]
pub(super) struct Args {
    /// Office format used to name the private input file.
    format: Format,
    /// Maximum size of the input body.
    #[arg(long, default_value = "33554432")]
    input_bytes: NonZeroUsize,
    /// Maximum size of the returned PDF.
    #[arg(long, default_value = "33554432")]
    pdf_bytes: NonZeroUsize,
}

/// 支持通过 LibreOffice 转成 PDF 的格式。
/// 按格式为沙箱内的输入选择扩展名。
#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Doc,
    Docx,
    Xls,
    Xlsx,
    Ppt,
    Pptx,
}

/// 以匿名文件传入 Office 文档。
/// 等待沙箱生成 PDF，限制处理时间和输出大小。
pub(super) async fn convert(args: Args) -> io::Result<Vec<u8>> {
    let name = match args.format {
        Format::Doc => "input.doc",
        Format::Docx => "input.docx",
        Format::Xls => "input.xls",
        Format::Xlsx => "input.xlsx",
        Format::Ppt => "input.ppt",
        Format::Pptx => "input.pptx",
    };
    // Keep the authorized copy anonymous so even a forced exit leaves no host file.
    let fd = unsafe { libc::memfd_create(c"liteparse-input".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: memfd_create returned a new descriptor owned by this process.
    let mut input = unsafe { File::from_raw_fd(fd) };
    let max = args.input_bytes.get() as u64;
    if io::copy(
        &mut io::stdin().lock().take(max.saturating_add(1)),
        &mut input,
    )? > max
    {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    input.rewind()?;

    // Linux deployment uses merged /usr and distribution-installed LibreOffice.
    // A private PID namespace kills remaining descendants when its init exits.
    let mut child = Command::new("/usr/bin/bwrap")
        .args([
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--die-with-parent",
            "--new-session",
            "--cap-drop",
            "ALL",
            "--ro-bind-try",
            "/usr/bin",
            "/usr/bin",
            "--ro-bind-try",
            "/usr/lib",
            "/usr/lib",
            "--ro-bind-try",
            "/usr/lib64",
            "/usr/lib64",
            "--ro-bind-try",
            "/usr/share/fonts",
            "/usr/share/fonts",
            "--ro-bind-try",
            "/usr/share/fontconfig",
            "/usr/share/fontconfig",
            "--ro-bind-try",
            "/usr/share/libreoffice",
            "/usr/share/libreoffice",
            "--ro-bind-try",
            "/usr/share/hunspell",
            "/usr/share/hunspell",
            "--ro-bind-try",
            "/usr/share/hyphen",
            "/usr/share/hyphen",
            "--ro-bind-try",
            "/usr/share/mythes",
            "/usr/share/mythes",
            "--symlink",
            "usr/bin",
            "/bin",
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--size",
            "134217728",
            "--tmpfs",
            "/tmp",
            "--ro-bind-try",
            "/etc/fonts",
            "/etc/fonts",
            "--ro-bind-try",
            "/etc/libreoffice",
            "/etc/libreoffice",
            "--size",
            "134217728",
            "--tmpfs",
            "/job",
            "--ro-bind-data",
            "0",
        ])
        .arg(format!("/job/{name}"))
        .args([
            "--chdir",
            "/job",
            "--clearenv",
            "--setenv",
            "HOME",
            "/job",
            "--setenv",
            "PATH",
            "/usr/bin:/bin",
            "--",
            // Bound each converter process before loading a document.
            "/usr/bin/prlimit",
            "--as=2147483648:2147483648",
            "--fsize=134217728:134217728",
            "--cpu=90:90",
            "--core=0:0",
            "--",
            "/usr/bin/bash",
            "-c",
            // Keep conversion diagnostics off the PDF pipe. The PDF and profile
            // are created only inside /job, which disappears with the namespace.
            r#"/usr/bin/soffice -env:UserInstallation=file:///job/profile --headless --convert-to pdf --outdir /job "$1" >&2 && exec /usr/bin/cat /job/input.pdf"#,
            "lit-convert",
            name,
        ])
        .stdin(Stdio::from(input))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let max = args.pdf_bytes.get();
    let mut stdout = child
        .stdout
        .take()
        .expect("configured PDF pipe")
        .take((max as u64).saturating_add(1));
    let mut bytes = Vec::new();
    let result = tokio::time::timeout(Duration::from_secs(120), async {
        stdout.read_to_end(&mut bytes).await?;
        if bytes.len() > max {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let status = child.wait().await?;
        if !status.success() {
            return Err(io::Error::other(format!(
                "LibreOffice conversion failed ({status})"
            )));
        }
        Ok::<_, io::Error>(())
    })
    .await;
    let result = result.unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()));
    if result.is_err() {
        let _ = child.kill().await;
    }
    result?;
    if !bytes.starts_with(b"%PDF-") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}
