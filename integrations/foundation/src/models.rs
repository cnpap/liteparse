use std::{io, os::unix::fs::PermissionsExt, path::Path};
use vfs::Session;

const MAX_MODEL_BYTES: usize = 32 * 1024 * 1024;

/// 通过当前会话读取本次选定的模型，限制模型的总大小。
/// 将文件放进私有目录，直到解析进程结束后再删除。
pub(super) async fn stage(
    session: &Session,
    dir: &Path,
    language: &str,
) -> io::Result<tempfile::TempDir> {
    let languages: Vec<_> = language.split('+').collect();
    if languages.len() > 8
        || languages.iter().any(|name| {
            name.is_empty()
                || name.len() > 32
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid OCR language list",
        ));
    }
    let staging = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let mut remaining = MAX_MODEL_BYTES;
    for name in languages {
        let file = format!("{name}.traineddata");
        let path = dir.join(&file);
        let bytes = session
            .read_limited(&path, remaining)
            .await
            .map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("OCR model {}: {error}", path.display()),
                )
            })?;
        remaining -= bytes.len();
        tokio::fs::write(staging.path().join(file), bytes).await?;
    }
    Ok(staging)
}
