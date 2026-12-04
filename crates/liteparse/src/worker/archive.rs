use std::io::{self, Cursor, Read};

/// 打开 Office 压缩包并限制条目数及实际解压字节数。
/// 通过检查后，才交由格式解析器读取 XML。
pub(super) fn open(input: &[u8]) -> io::Result<zip::ZipArchive<Cursor<&[u8]>>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(input)).map_err(io::Error::other)?;
    let mut remaining = 64 * 1024 * 1024;
    if archive.len() > 4096 {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(io::Error::other)?;
        if entry.size() > remaining {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let size = io::copy(&mut entry.take(remaining + 1), &mut io::sink())?;
        remaining = remaining
            .checked_sub(size)
            .ok_or(io::ErrorKind::FileTooLarge)?;
    }
    Ok(archive)
}
