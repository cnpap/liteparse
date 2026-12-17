use std::{io, path::Path, process::Command};

/// 用同一份有效 Office 文档分别触发转换输入与输出上限。
/// 保证失败由字节数限制引起。
pub(super) fn check(converter: &Path, docx: &[u8]) -> io::Result<()> {
    for limit in ["--input-bytes", "--pdf-bytes"] {
        use std::{io::Write, process::Stdio};
        let mut child = Command::new(converter)
            .args(["docx", limit, "1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let sent = child.stdin.take().unwrap().write_all(docx);
        let result = child.wait_with_output()?;
        if let Err(error) = sent {
            assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
        }
        assert!(!result.status.success(), "{limit}");
        assert!(result.stdout.is_empty(), "{limit}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("FileTooLarge"),
            "{limit}: {:?}",
            result.stderr
        );
    }
    Ok(())
}
