//! Lanx Server 可执行入口，处理显式配置生成参数并运行服务
//! Lanx Server executable entry point that handles the explicit configuration generation flag and runs the service

#![forbid(unsafe_code)]

use std::ffi::OsStr;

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

fn usage_error(message: &str) -> ! {
    eprintln!("lanx-server: {message}");
    print_usage();
    std::process::exit(2);
}

fn print_usage() {
    println!("usage: lanx-server");
    println!("       lanx-server --init-config [PATH]");
    println!("       lanx-server --help");
}
