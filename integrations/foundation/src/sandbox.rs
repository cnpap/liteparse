use std::path::Path;
use tokio::process::Command;

/// 配置解析进程可见的文件和资源上限。
/// 清空继承环境，显式设置运行所需的路径。
pub(super) fn parser_command(
    executable: &Path,
    pdfium: &Path,
    tessdata: Option<(&Path, &str)>,
) -> Command {
    let mut command = Command::new("/usr/bin/bwrap");
    command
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
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            "--dev",
            "/dev",
            "--size",
            "16777216",
            "--tmpfs",
            "/tmp",
            "--ro-bind-try",
            "/etc/fonts",
            "/etc/fonts",
            "--ro-bind",
        ])
        .arg(executable)
        .args(["/parser", "--ro-bind"])
        .arg(pdfium)
        .arg("/pdfium/libpdfium.so");
    if let Some((path, _)) = tessdata {
        // 只读挂载本次请求准备的模型目录。
        command.arg("--ro-bind").arg(path).arg("/tessdata");
    }
    command.args([
        "--chdir",
        "/tmp",
        "--clearenv",
        "--setenv",
        "PDFIUM_LIB_PATH",
        "/pdfium",
        "--setenv",
        "HOME",
        "/tmp",
        "--",
        "/usr/bin/prlimit",
        "--as=2147483648:2147483648",
        "--cpu=30:30",
        "--core=0:0",
        "--",
        "/parser",
    ]);
    if let Some((_, language)) = tessdata {
        command.args(["--tessdata", "/tessdata", "--ocr-language", language]);
    }
    command
}
