//! Lanx Server 可执行入口，处理显式配置生成参数并运行服务
//! Lanx Server executable entry point that handles the explicit configuration generation flag and runs the service

#![forbid(unsafe_code)]

use std::ffi::OsStr;
use std::io::Read as _;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.first().map(String::as_str) {
        Some("--init-config") => {
            if arguments.len() > 2 {
                usage_error("`--init-config` accepts at most one path");
            }
            let path = lanx_server::config::init_config_path(arguments.get(1).map(OsStr::new));
            if let Err(error) = lanx_server::config::initialize_config(&path) {
                eprintln!("lanx-server: {error}");
                std::process::exit(1);
            }
        }
        Some("--reset-password") => run_reset_password(&arguments[1..]),
        Some("--help" | "-h") => print_usage(),
        Some(other) => usage_error(&format!("unknown argument `{other}`")),
        None => {
            if let Err(error) = lanx_server::app::run() {
                eprintln!("lanx-server: {error}");
                std::process::exit(1);
            }
        }
    }
}

fn run_reset_password(args: &[String]) {
    let mut username: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--username" | "-u" => {
                let Some(val) = args.get(i + 1) else {
                    usage_error("`--username` requires a value");
                };
                username = Some(val.clone());
                i += 2;
            }
            other => {
                if let Some(val) = other.strip_prefix("--username=") {
                    username = Some(val.to_owned());
                    i += 1;
                } else {
                    usage_error(&format!(
                        "unknown argument `{other}` for `--reset-password`"
                    ));
                }
            }
        }
    }
    let Some(username) = username
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
    else {
        eprintln!(
            "lanx-server: --reset-password requires --username <USER> (refusing to reset without an explicit username)"
        );
        eprintln!("example: lanx-server --reset-password --username admin");
        std::process::exit(2);
    };
    let loaded_config = lanx_server::config::load().ok();
    let dsn = std::env::var("LANX_DATABASE_URL")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .or_else(|| loaded_config.as_ref().map(|cfg| cfg.database.clone()));
    let Some(dsn) = dsn else {
        eprintln!(
            "lanx-server: unable to resolve database DSN (set LANX_DATABASE_URL or configure LANX_CONFIG)"
        );
        std::process::exit(1);
    };
    let store = match lanx_db::open(&dsn) {
        Ok(store) => store,
        Err(error) => {
            eprintln!("lanx-server: failed to open database: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = store.migrate() {
        eprintln!("lanx-server: failed to migrate database: {error}");
        std::process::exit(1);
    }
    let existing_username = match resolve_existing_admin_username(
        store.as_ref(),
        loaded_config.and_then(|cfg| cfg.admin_username),
    ) {
        Ok(value) => value,
        Err(message) => {
            eprintln!("lanx-server: {message}");
            std::process::exit(1);
        }
    };
    match existing_username.as_deref() {
        None => {
            eprintln!(
                "lanx-server: no existing admin account found; refusing to create a new account via --reset-password"
            );
            std::process::exit(1);
        }
        Some(existing) if existing != username => {
            eprintln!(
                "lanx-server: admin account `{username}` does not match the existing account; refusing to create or rename an account via --reset-password"
            );
            std::process::exit(1);
        }
        Some(_) => {}
    }
    let mut password = String::new();
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        let _ = std::io::stdin().read_to_string(&mut password);
        password = password.trim_end_matches(&['\r', '\n'][..]).to_owned();
    }
    let generated = password.is_empty();
    if generated {
        password = match generate_random_password() {
            Ok(value) => value,
            Err(error) => {
                eprintln!("lanx-server: failed to generate random password: {error}");
                std::process::exit(1);
            }
        };
    }
    let Some(hash) = lanx_server::session::hash_admin_password(&password) else {
        eprintln!("lanx-server: failed to hash new admin password");
        std::process::exit(1);
    };
    let mut settings = std::collections::BTreeMap::new();
    settings.insert(
        lanx_server::web::ADMIN_USERNAME_SETTING_KEY.to_owned(),
        username.clone(),
    );
    settings.insert(
        lanx_server::web::ADMIN_PASSWORD_HASH_SETTING_KEY.to_owned(),
        hash,
    );
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    if let Err(error) = store.set_settings(&settings, now_ms) {
        eprintln!("lanx-server: failed to write reset password to database: {error}");
        std::process::exit(1);
    }
    let _ = store.clear_sessions();
    println!(
        "lanx-server: admin password reset for `{username}` and all existing sessions cleared"
    );
    if generated {
        println!("lanx-server: new admin password: {password}");
        println!("lanx-server: save this password now (it is shown only once)");
    }
}

fn resolve_existing_admin_username(
    store: &dyn lanx_db::Store,
    config_username: Option<String>,
) -> Result<Option<String>, String> {
    match (
        store.setting(lanx_server::web::ADMIN_USERNAME_SETTING_KEY),
        store.setting(lanx_server::web::ADMIN_PASSWORD_HASH_SETTING_KEY),
    ) {
        (Err(error), _) | (_, Err(error)) => {
            Err(format!("failed to read admin settings from database: {error}"))
        }
        (Ok(Some(existing)), _) => Ok(Some(existing)),
        (Ok(None), Ok(Some(_))) => Err(
            "database contains admin_password_hash without admin_username; refusing to reset"
                .to_owned(),
        ),
        (Ok(None), Ok(None)) => Ok(config_username),
    }
}

fn generate_random_password() -> Result<String, &'static str> {
    const PASSWORD_LEN: usize = 18;
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    // 拒绝采样消除取模偏差：256 = 4 * 57 + 28，丢弃 >= 228 的字节
    // Rejection sampling eliminates modulo bias: 256 = 4 * 57 + 28, discard bytes >= 228
    const REJECT_AT: u8 = (256 - (256 % ALPHABET.len())) as u8;
    let mut out = String::with_capacity(PASSWORD_LEN);
    let mut buf = [0u8; 32];
    while out.len() < PASSWORD_LEN {
        getrandom::fill(&mut buf).map_err(|_| "system random generator unavailable")?;
        for &byte in &buf {
            if byte < REJECT_AT {
                out.push(ALPHABET[(byte as usize) % ALPHABET.len()] as char);
                if out.len() == PASSWORD_LEN {
                    break;
                }
            }
        }
    }
    Ok(out)
}

fn usage_error(message: &str) -> ! {
    eprintln!("lanx-server: {message}");
    print_usage();
    std::process::exit(2);
}

fn print_usage() {
    println!("usage: lanx-server");
    println!("       lanx-server --init-config [PATH]");
    println!("       lanx-server --reset-password --username <USER>");
    println!("       lanx-server --help");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generate_random_password_has_expected_length_and_entropy() {
        let a = generate_random_password().expect("password a");
        let b = generate_random_password().expect("password b");
        assert_eq!(a.len(), 18);
        assert_eq!(b.len(), 18);
        assert_ne!(a, b);
    }

    #[test]
    fn resolve_existing_admin_username_handles_partial_and_empty_db() {
        let store = lanx_db::open("sqlite://:memory:").expect("store");
        store.migrate().expect("migrate");
        assert_eq!(
            resolve_existing_admin_username(store.as_ref(), Some("example-cfg".to_owned()))
                .expect("empty db fallback"),
            Some("example-cfg".to_owned())
        );

        let mut partial = std::collections::BTreeMap::new();
        partial.insert(
            lanx_server::web::ADMIN_PASSWORD_HASH_SETTING_KEY.to_owned(),
            "example-hash".to_owned(),
        );
        store.set_settings(&partial, 1_000).expect("store partial");
        assert!(
            resolve_existing_admin_username(store.as_ref(), Some("example-cfg".to_owned()))
                .is_err()
        );
    }
}
