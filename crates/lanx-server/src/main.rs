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
    let existing_username = store
        .setting(lanx_server::web::ADMIN_USERNAME_SETTING_KEY)
        .ok()
        .flatten()
        .or_else(|| loaded_config.and_then(|cfg| cfg.admin_username));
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
        password = generate_random_password();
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

fn generate_random_password() -> String {
    let mut bytes = [0u8; 18];
    let _ = getrandom::fill(&mut bytes);
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    bytes
        .iter()
        .map(|b| ALPHABET[(*b as usize) % ALPHABET.len()] as char)
        .collect()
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
