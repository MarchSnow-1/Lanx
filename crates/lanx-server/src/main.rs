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
        Some("--create-account") => run_create_account(&arguments[1..]),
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

fn parse_username_arg(flag: &str, args: &[String]) -> Option<String> {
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
                    usage_error(&format!("unknown argument `{other}` for `{flag}`"));
                }
            }
        }
    }
    username
}

fn open_configured_store() -> (
    Option<lanx_server::config::ServerConfig>,
    std::sync::Arc<dyn lanx_db::Store>,
) {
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
    (loaded_config, store)
}

const MAX_PASSWORD_INPUT_BYTES: u64 = 1024;

fn read_password_from_reader<R: std::io::Read>(reader: R) -> Result<String, &'static str> {
    let mut password = String::new();
    let mut limited = reader.take(MAX_PASSWORD_INPUT_BYTES + 1);
    limited
        .read_to_string(&mut password)
        .map_err(|_| "failed to read password from stdin")?;
    if (password.len() as u64) > MAX_PASSWORD_INPUT_BYTES {
        return Err("password from stdin exceeds maximum length (1024 bytes)");
    }
    Ok(password.trim_end_matches(&['\r', '\n'][..]).to_owned())
}

fn read_or_generate_password() -> (String, bool) {
    let password = if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        match read_password_from_reader(std::io::stdin()) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("lanx-server: {error}");
                std::process::exit(1);
            }
        }
    } else {
        String::new()
    };
    if !password.is_empty() {
        return (password, false);
    }
    match generate_random_password() {
        Ok(value) => (value, true),
        Err(error) => {
            eprintln!("lanx-server: failed to generate random password: {error}");
            std::process::exit(1);
        }
    }
}

fn current_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn run_create_account(args: &[String]) {
    let raw_username = parse_username_arg("--create-account", args);
    let username = match raw_username {
        Some(raw) => {
            let trimmed = raw.trim().to_owned();
            if !lanx_server::config::is_valid_admin_username(&trimmed) {
                usage_error(
                    "`--username` must be non-empty visible ASCII within the allowed length",
                );
            }
            trimmed
        }
        None => match generate_random_username() {
            Ok(name) => name,
            Err(error) => {
                eprintln!("lanx-server: failed to generate random username: {error}");
                std::process::exit(1);
            }
        },
    };
    let (loaded_config, store) = open_configured_store();
    let config_has_admin = loaded_config
        .as_ref()
        .is_some_and(|cfg| cfg.admin_username.is_some() || cfg.admin_password_hash.is_some());
    if let Err(message) = ensure_no_existing_admin_account(store.as_ref(), config_has_admin) {
        eprintln!("lanx-server: {message}");
        std::process::exit(1);
    }
    let (password, generated) = read_or_generate_password();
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
    if let Err(error) = store.set_settings(&settings, current_unix_ms()) {
        eprintln!("lanx-server: failed to write admin account to database: {error}");
        std::process::exit(1);
    }
    println!("lanx-server: admin account created");
    println!("lanx-server: admin username: {username}");
    if generated {
        println!("lanx-server: admin password: {password}");
        println!("lanx-server: save this password now (it is shown only once)");
    }
}

fn ensure_no_existing_admin_account(
    store: &dyn lanx_db::Store,
    config_has_admin: bool,
) -> Result<(), String> {
    match (
        store.setting(lanx_server::web::ADMIN_USERNAME_SETTING_KEY),
        store.setting(lanx_server::web::ADMIN_PASSWORD_HASH_SETTING_KEY),
    ) {
        (Err(error), _) | (_, Err(error)) => {
            Err(format!("failed to read admin settings from database: {error}"))
        }
        (Ok(Some(_)), _) | (_, Ok(Some(_))) => Err(
            "an admin account already exists; refusing to create a new account via --create-account"
                .to_owned(),
        ),
        (Ok(None), Ok(None)) if config_has_admin => Err(
            "admin credentials are already configured in server.toml; start lanx-server to migrate or use --reset-password"
                .to_owned(),
        ),
        (Ok(None), Ok(None)) => Ok(()),
    }
}

fn generate_random_username() -> Result<String, &'static str> {
    let mut bytes = [0u8; 4];
    getrandom::fill(&mut bytes).map_err(|_| "system random generator unavailable")?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("admin-{hex}"))
}

fn run_reset_password(args: &[String]) {
    let Some(username) = parse_username_arg("--reset-password", args)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
    else {
        eprintln!(
            "lanx-server: --reset-password requires --username <USER> (refusing to reset without an explicit username)"
        );
        eprintln!("example: lanx-server --reset-password --username admin");
        std::process::exit(2);
    };
    let (loaded_config, store) = open_configured_store();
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
    let (password, generated) = read_or_generate_password();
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
    if let Err(error) = store.set_settings(&settings, current_unix_ms()) {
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
    println!("       lanx-server --create-account [--username <USER>]");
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

    #[test]
    fn ensure_no_existing_admin_account_allows_only_empty_state() {
        let store = lanx_db::open("sqlite://:memory:").expect("store");
        store.migrate().expect("migrate");
        assert!(ensure_no_existing_admin_account(store.as_ref(), false).is_ok());
        assert!(ensure_no_existing_admin_account(store.as_ref(), true).is_err());

        let mut partial = std::collections::BTreeMap::new();
        partial.insert(
            lanx_server::web::ADMIN_USERNAME_SETTING_KEY.to_owned(),
            "example-admin".to_owned(),
        );
        store.set_settings(&partial, 1_000).expect("store partial");
        assert!(ensure_no_existing_admin_account(store.as_ref(), false).is_err());
    }

    #[test]
    fn read_password_from_reader_trims_and_rejects_oversized_input() {
        assert_eq!(
            read_password_from_reader(b"example-pass\r\n".as_slice()).expect("valid password"),
            "example-pass"
        );
        assert_eq!(
            read_password_from_reader(b"".as_slice()).expect("empty stdin"),
            ""
        );
        let oversized = vec![b'a'; (MAX_PASSWORD_INPUT_BYTES + 1) as usize];
        assert!(read_password_from_reader(oversized.as_slice()).is_err());
    }
}
