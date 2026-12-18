//! DSN 解析
//! DSN parsing

use crate::error::{DbError, Result};

/// 解析后的 DSN：scheme 与数据库位置
/// Parsed DSN: scheme and database location
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Dsn<'a> {
    /// scheme 原文，大小写由调用方处理
    /// Raw scheme text; callers decide case handling
    pub(crate) scheme: &'a str,
    /// `://` 之后的数据库位置，原样保留
    /// Database location after `://`, kept verbatim
    pub(crate) location: &'a str,
}

/// 按 `<scheme>://<location>` 拆分 DSN，scheme 不区分大小写，location 不做百分号解码
/// Split a DSN as `<scheme>://<location>`; the scheme is case-insensitive and the location is not percent-decoded
pub(crate) fn parse_dsn(dsn: &str) -> Result<Dsn<'_>> {
    let Some(separator) = dsn.find("://") else {
        return Err(DbError::InvalidDsn {
            reason: "expected the form `<scheme>://<location>`",
        });
    };
    let scheme = &dsn[..separator];
    let location = &dsn[separator + 3..];
    let mut chars = scheme.chars();
    let valid_scheme = matches!(chars.next(), Some(first) if first.is_ascii_alphabetic())
        && chars.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        });
    if !valid_scheme {
        return Err(DbError::InvalidDsn {
            reason: "scheme must start with a letter and contain only letters, digits, `+`, `-` or `.`",
        });
    }
    if location.is_empty() {
        return Err(DbError::InvalidDsn {
            reason: "database location after `://` is empty",
        });
    }
    if location.contains('\0') {
        return Err(DbError::InvalidDsn {
            reason: "database location contains a NUL byte",
        });
    }
    Ok(Dsn { scheme, location })
}

#[cfg(test)]
mod tests {
    use super::{Dsn, parse_dsn};

    #[test]
    fn parses_supported_forms() {
        assert_eq!(
            parse_dsn("sqlite:///var/lib/lanx/lanx.db").expect("unix absolute path"),
            Dsn {
                scheme: "sqlite",
                location: "/var/lib/lanx/lanx.db",
            }
        );
        assert_eq!(
            parse_dsn("sqlite://C:/ProgramData/Lanx/lanx.db")
                .expect("windows absolute path")
                .location,
            "C:/ProgramData/Lanx/lanx.db"
        );
        assert_eq!(
            parse_dsn("sqlite://lanx.db")
                .expect("relative path")
                .location,
            "lanx.db"
        );
        assert_eq!(
            parse_dsn("sqlite://:memory:")
                .expect("memory database")
                .location,
            ":memory:"
        );
        assert_eq!(
            parse_dsn("SQLite://lanx.db")
                .expect("uppercase scheme")
                .scheme,
            "SQLite"
        );
    }

    #[test]
    fn rejects_invalid_forms() {
        for dsn in [
            "",
            "sqlite",
            "sqlite:/lanx.db",
            "://lanx.db",
            "sqlite://",
            "sq lite://lanx.db",
            "1sqlite://lanx.db",
            "sqlite://exa\0mple.db",
        ] {
            assert!(parse_dsn(dsn).is_err(), "{dsn:?}");
        }
    }
}
