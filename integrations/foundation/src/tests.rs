use std::{fs, io, net::TcpListener, os::unix::fs::PermissionsExt};

/// 使用生产解析器相同的启动器运行探针。
/// 验证进程只能访问显式挂载的文件，并且无法访问宿主网络。
#[tokio::test]
async fn parser_cannot_access_host_file_or_network() -> io::Result<()> {
    let host = tempfile::tempdir()?;
    let secret = host.path().join("host-only");
    fs::write(&secret, b"host data")?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let probe = host.path().join("probe");
    fs::write(
        &probe,
        b"#!/usr/bin/bash\nset -eu\nread -r path\nread -r port\n[[ ! -e $path ]]\n[[ -r /pdfium/libpdfium.so ]]\n[[ ! -w /parser ]]\nif (: > /dev/tcp/127.0.0.1/$port) 2>/dev/null; then exit 1; fi\nprintf isolated\n",
    )?;
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o700))?;
    let request = format!("{}\n{port}\n", secret.display());
    let result = super::parse(
        &probe,
        &secret,
        request.into_bytes(),
        super::Mode::Layout,
        None,
    )
    .await?;
    assert_eq!(result, b"isolated");

    // 原生 worker 被信号终止时，应返回普通请求错误。
    fs::write(&probe, b"#!/usr/bin/bash\nkill -KILL $$\n")?;
    let error = super::parse(&probe, &secret, Vec::new(), super::Mode::Layout, None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Document parsing failed"));
    Ok(())
}

/// 子进程持续占用输出管道时，请求仍应遵守任务时限。
#[tokio::test]
async fn parser_times_out_with_open_pipe() -> io::Result<()> {
    use std::time::Duration;

    let host = tempfile::tempdir()?;
    let probe = host.path().join("probe");
    fs::write(&probe, b"#!/usr/bin/bash\n/usr/bin/sleep 60 &\nwait\n")?;
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o700))?;
    let error = super::run(
        super::parser_command(&probe, &probe, None),
        Vec::new(),
        "Document parsing",
        Duration::from_secs(1),
    )
    .await
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    Ok(())
}

/// 取消请求时应关闭真实启动进程和后代进程的输出管道。
#[tokio::test]
async fn cancelling_parser_closes_descendant_pipe() -> io::Result<()> {
    use std::{process::Stdio, time::Duration};
    use tokio::io::AsyncReadExt;

    let host = tempfile::tempdir()?;
    let probe = host.path().join("probe");
    fs::write(
        &probe,
        b"#!/usr/bin/bash\n/usr/bin/sleep 60 &\nprintf ready\nwait\n",
    )?;
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o700))?;
    let mut child = super::parser_command(&probe, &probe, None)
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdout = child.stdout.take().unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut ready = [0; 5];
        stdout.read_exact(&mut ready).await?;
        assert_eq!(&ready, b"ready");
        // 丢弃启动进程句柄，模拟请求取消时的清理过程。
        drop(child);
        assert_eq!(stdout.read(&mut ready).await?, 0);
        Ok(())
    })
    .await
    .map_err(|_| io::ErrorKind::TimedOut)?
}
