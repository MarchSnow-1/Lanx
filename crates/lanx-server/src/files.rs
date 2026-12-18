//! 带字节上限的文件读取与 Unix 私有权限检查
//! File reading with byte limits and Unix private-permission checks

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// 读取文件时可能出现的错误，不携带路径与文件内容
/// Error that may occur while reading a file; it carries neither the path nor file content
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    /// 无法打开文件
    /// The file cannot be opened
    Open,
    /// 读取过程中失败
    /// Reading failed
    Read,
    /// 文件超过调用方给出的字节上限
    /// The file exceeds the byte limit given by the caller
    TooLarge {
        /// 允许的最大字节数
        /// Maximum allowed byte count
        limit: usize,
    },
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open => write!(f, "cannot open the file"),
            Self::Read => write!(f, "cannot read the file"),
            Self::TooLarge { limit } => write!(f, "the file exceeds the {limit} byte limit"),
        }
    }
}

impl std::error::Error for ReadError {}

/// 文件权限不符合私有要求时的错误，只含固定类别
/// Error for a file whose permissions are not private, containing only a fixed category
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionError {
    /// 组或其他用户可以访问该文件
    /// The file is accessible by group or other users
    AccessibleByGroupOrOthers,
}

impl fmt::Display for PermissionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AccessibleByGroupOrOthers => write!(
                f,
                "is accessible by group or other users; expected mode 600 or stricter"
            ),
        }
    }
}

impl std::error::Error for PermissionError {}

/// 读取整个文件，超过 `limit` 字节时返回 `TooLarge` 而不继续占用内存
/// Read a whole file, returning `TooLarge` instead of using more memory once it exceeds `limit` bytes
pub fn read_limited(path: &Path, limit: usize) -> Result<Vec<u8>, ReadError> {
    let file = File::open(path).map_err(|_| ReadError::Open)?;
    if let Ok(metadata) = file.metadata()
        && metadata.len() > u64::try_from(limit).unwrap_or(u64::MAX)
    {
        return Err(ReadError::TooLarge { limit });
    }
    let mut buffer = Vec::new();
    let read_limit = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    file.take(read_limit)
        .read_to_end(&mut buffer)
        .map_err(|_| ReadError::Read)?;
    if buffer.len() > limit {
        return Err(ReadError::TooLarge { limit });
    }
    Ok(buffer)
}

/// 在 Unix 上要求文件权限位 `mode & 0o077` 为 0，否则返回固定类别错误；非 Unix 平台直接通过
/// 该检查只看权限位，不检查属主、父目录或 Windows ACL
///
/// On Unix require the file permission bits `mode & 0o077` to be 0, otherwise return a fixed-category error; non-Unix platforms have no matching bits and return Ok
/// The check only inspects permission bits, not the owner, parent directories or Windows ACLs
#[cfg(unix)]
pub fn check_private_permissions(path: &Path) -> Result<(), PermissionError> {
    use std::os::unix::fs::PermissionsExt;

    if let Ok(metadata) = std::fs::metadata(path)
        && metadata.permissions().mode() & 0o077 != 0
    {
        return Err(PermissionError::AccessibleByGroupOrOthers);
    }
    Ok(())
}

/// 非 Unix 平台没有对应的权限位检查，因此直接通过
/// Non-Unix platforms have no matching permission bits to inspect, so the check passes
#[cfg(not(unix))]
pub fn check_private_permissions(_path: &Path) -> Result<(), PermissionError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    #[cfg(unix)]
    use super::PermissionError;
    use super::{ReadError, check_private_permissions, read_limited};

    fn temp_path(name: &str) -> PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!("lanx-server-files-{}-{name}", std::process::id()));
        path
    }

    fn write_private(path: &Path, contents: &[u8]) {
        std::fs::write(path, contents).expect("write the temporary file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .expect("restrict the temporary file");
        }
    }

    #[test]
    fn reads_files_within_the_limit() {
        let path = temp_path("small");
        write_private(&path, b"example");

        assert_eq!(
            read_limited(&path, 7).expect("read within the limit"),
            b"example"
        );
        assert_eq!(
            read_limited(&path, 1024).expect("read within the limit"),
            b"example"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rejects_files_above_the_limit() {
        let path = temp_path("large");
        write_private(&path, &[b'x'; 32]);

        assert_eq!(
            read_limited(&path, 31),
            Err(ReadError::TooLarge { limit: 31 })
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn reports_missing_files_without_a_path() {
        let path = temp_path("missing");
        let _ = std::fs::remove_file(&path);
        assert_eq!(read_limited(&path, 1024), Err(ReadError::Open));
        assert!(!ReadError::Open.to_string().contains("lanx-server-files"));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_loose_permissions_on_unix() {
        use std::os::unix::fs::PermissionsExt;

        let path = temp_path("permissions");
        write_private(&path, b"example");
        assert_eq!(check_private_permissions(&path), Ok(()));

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
            .expect("loosen the temporary file");
        assert_eq!(
            check_private_permissions(&path),
            Err(PermissionError::AccessibleByGroupOrOthers)
        );
        let rendered = PermissionError::AccessibleByGroupOrOthers.to_string();
        assert!(!rendered.contains("example"));
        let _ = std::fs::remove_file(&path);
    }

    #[cfg(not(unix))]
    #[test]
    fn skips_permission_checks_off_unix() {
        let path = temp_path("permissions");
        std::fs::write(&path, b"example").expect("write the temporary file");
        assert_eq!(check_private_permissions(&path), Ok(()));
        let _ = std::fs::remove_file(&path);
    }
}
