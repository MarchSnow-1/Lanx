//! 启动流程：打开数据库、读取 TLS 材料、绑定监听、启动监听线程并汇总退出原因
//! 对外错误文案固定且不含 DSN、token 或配置原文
//!
//! Startup flow: open the database, read TLS material, bind listeners, start listener threads and collect the exit reason
//! Outward error text is fixed and contains no DSN, token or raw configuration

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::net::{SocketAddr, TcpListener};
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use lanx_connect::{AuthFn, ConnectError, HttpAppFn, ReportFn, ServerOptions};
use lanx_db::Store;
use lanx_proto::{
    AgentReport, constant_time_eq_digest, is_valid_agent_id, is_valid_token, token_digest,
};

#[cfg(feature = "tls")]
use crate::config::{self, ConfigError};
use crate::files::{PermissionError, ReadError};
#[cfg(feature = "tls")]
use crate::files::{check_private_permissions, read_limited};
use crate::ingest::{Ingest, IngestOptions, db_error_category, server_now_ms};
use crate::services::current_actions_for_agent;
use crate::static_files::StaticServer;
use crate::web::{DEFAULT_TLS_RELOAD_INTERVAL_SECONDS, ReportListenAddrs, ReportTlsConfig, WebApp};

/// TLS 证书与私钥文件的读取上限（各 1 MiB）
/// Read limit for each TLS certificate and private key file (1 MiB)
#[cfg(feature = "tls")]
const MAX_TLS_FILE_BYTES: usize = 1024 * 1024;

/// 等待退出信号时监听线程结果通道的轮询间隔
/// Poll interval for the listener result channel while waiting for a shutdown signal
const SHUTDOWN_POLL_INTERVAL: Duration = Duration::from_millis(200);
/// 收到退出信号后等待后台任务收尾的最长时间
/// Maximum time to wait for background tasks to wind down after a shutdown signal
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// 启动失败原因，文案不包含敏感配置
/// Startup failure reason whose text contains no sensitive configuration
#[derive(Debug)]
pub enum StartupError {
    /// 配置加载或校验失败
    /// Configuration loading or validation failed
    Config(ConfigError),
    /// 数据库无法打开
    /// The database cannot be opened
    Database(&'static str),
    /// 数据库迁移失败
    /// Database migration failed
    Migrate(&'static str),
    /// 配置了 TLS 监听但本次构建没有启用 tls 特性
    /// A TLS listener is configured but this build was compiled without the tls feature
    TlsNotEnabled,
    /// TLS 监听缺少证书或私钥路径
    /// The TLS listener lacks a certificate or private key path
    TlsMaterialMissing,
    /// TLS 材料文件无法读取
    /// A TLS material file cannot be read
    TlsFile {
        /// 文件种类，例如 certificate
        /// File kind such as certificate
        kind: &'static str,
        /// 文件路径
        /// File path
        path: PathBuf,
        /// 读取错误
        /// Read error
        error: ReadError,
    },
    /// TLS 私钥文件权限过宽
    /// The TLS private key file permissions are too open
    TlsPermissions {
        /// 文件种类，例如 private key
        /// File kind such as private key
        kind: &'static str,
        /// 文件路径
        /// File path
        path: PathBuf,
        /// 权限错误
        /// Permission error
        error: PermissionError,
    },
    /// 监听地址无法绑定
    /// The listener address cannot be bound
    Bind {
        /// 绑定失败的地址
        /// Address that failed to bind
        address: SocketAddr,
    },
    /// 监听线程无法启动
    /// A listener thread cannot be started
    ThreadSpawn,
    /// 监听线程返回错误
    /// A listener thread returned an error
    Listener {
        /// 监听名称，例如 plain
        /// Listener name such as plain
        name: &'static str,
        /// 连接层错误
        /// Connection layer error
        error: ConnectError,
    },
    /// 监听线程在没有错误的情况下结束，说明服务无法继续
    /// A listener thread ended without an error, which means the service cannot continue
    ListenerStopped {
        /// 监听名称，例如 plain
        /// Listener name such as plain
        name: &'static str,
    },
    /// 配置的 `web_dir` 不是已存在的目录或无法规范化
    /// The configured `web_dir` is not an existing directory or cannot be canonicalized
    WebDir,
}

impl fmt::Display for StartupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(error) => write!(f, "{error}"),
            Self::Database(category) => {
                write!(f, "failed to open the database ({category})")
            }
            Self::Migrate(category) => {
                write!(f, "failed to migrate the database ({category})")
            }
            Self::TlsNotEnabled => write!(
                f,
                "a TLS listener is configured but this build was compiled without the `tls` feature"
            ),
            Self::TlsMaterialMissing => {
                write!(f, "the TLS certificate or private key path is missing")
            }
            Self::TlsFile { kind, path, error } => {
                write!(
                    f,
                    "cannot read the TLS {kind} `{}`: {error}",
                    path.display()
                )
            }
            Self::TlsPermissions { kind, path, error } => {
                write!(f, "the TLS {kind} `{}` {error}", path.display())
            }
            Self::Bind { address } => write!(f, "cannot bind the listener on {address}"),
            Self::ThreadSpawn => write!(f, "cannot start a listener thread"),
            Self::Listener { name, error } => {
                write!(f, "the {name} listener failed: {error}")
            }
            Self::ListenerStopped { name } => {
                write!(f, "the {name} listener stopped unexpectedly")
            }
            Self::WebDir => write!(f, "the configured `web_dir` is not an existing directory"),
        }
    }
}

impl std::error::Error for StartupError {}

/// 运行服务端直到某个监听失败，正常运行时不会返回
/// Run the server until a listener fails; it does not return while the service runs normally
pub fn run() -> Result<(), StartupError> {
    let config = config::load().map_err(StartupError::Config)?;
    println!("lanx-server: version {}", lanx_proto::version());
    // 容器中作为 PID 1 运行时内核会忽略未安装处理函数的 SIGTERM，这里显式注册退出标记
    // The kernel ignores SIGTERM without an installed handler when running as PID 1 in a container, so register an explicit shutdown flag
    let shutdown = Arc::new(AtomicBool::new(false));
    let signal_flag = Arc::clone(&shutdown);
    if let Err(error) = ctrlc::set_handler(move || {
        signal_flag.store(true, Ordering::SeqCst);
    }) {
        eprintln!("lanx-server: failed to install the shutdown signal handler: {error}");
    }

    let store = lanx_db::open(&config.database)
        .map_err(|error| StartupError::Database(db_error_category(&error)))?;
    store
        .migrate()
        .map_err(|error| StartupError::Migrate(db_error_category(&error)))?;
    let saved_settings = store.all_settings().unwrap_or_default();
    let effective_web_listen = resolve_startup_web_listen(&saved_settings, config.web_listen);
    let effective_report_listen = ReportListenAddrs {
        http: resolve_startup_report_listen(&saved_settings, "http_listen", config.http_listen),
        ws: resolve_startup_report_listen(&saved_settings, "ws_listen", config.ws_listen),
        tcp: resolve_startup_report_listen(&saved_settings, "tcp_listen", config.tcp_listen),
    };

    let effective_web_tls_cert =
        resolve_startup_web_tls_path(&saved_settings, "web_tls_cert", config.web_tls_cert.clone());
    let effective_web_tls_key =
        resolve_startup_web_tls_path(&saved_settings, "web_tls_key", config.web_tls_key.clone());
    let effective_http_tls_cert =
        resolve_startup_web_tls_path(&saved_settings, "http_tls_cert", None);
    let effective_http_tls_key =
        resolve_startup_web_tls_path(&saved_settings, "http_tls_key", None);
    let effective_ws_tls_cert = resolve_startup_web_tls_path(&saved_settings, "ws_tls_cert", None);
    let effective_ws_tls_key = resolve_startup_web_tls_path(&saved_settings, "ws_tls_key", None);
    let effective_reload_interval_seconds = saved_settings
        .get("tls_reload_interval_seconds")
        .and_then(|raw| raw.parse::<u64>().ok())
        .filter(|secs| (10..=86_400).contains(secs))
        .unwrap_or(DEFAULT_TLS_RELOAD_INTERVAL_SECONDS);
    let initial_reload_interval = Duration::from_secs(effective_reload_interval_seconds);
    let has_web_tls = effective_web_tls_cert.is_some() && effective_web_tls_key.is_some();
    let has_agent_tls = config.agent_tls_cert.is_some() && config.agent_tls_key.is_some();
    let web_tls_paths = match (
        effective_web_tls_cert.clone(),
        effective_web_tls_key.clone(),
    ) {
        (Some(cert), Some(key)) => Some((cert, key)),
        _ => None,
    };
    let agent_tls_paths = match (config.agent_tls_cert.clone(), config.agent_tls_key.clone()) {
        (Some(cert), Some(key)) => Some((cert, key)),
        _ => None,
    };
    let initial_report_tls = ReportTlsConfig {
        http_cert: effective_http_tls_cert
            .as_deref()
            .and_then(|p| p.to_str())
            .map(str::to_owned),
        http_key: effective_http_tls_key
            .as_deref()
            .and_then(|p| p.to_str())
            .map(str::to_owned),
        ws_cert: effective_ws_tls_cert
            .as_deref()
            .and_then(|p| p.to_str())
            .map(str::to_owned),
        ws_key: effective_ws_tls_key
            .as_deref()
            .and_then(|p| p.to_str())
            .map(str::to_owned),
        reload_interval_seconds: effective_reload_interval_seconds,
    };

    #[cfg(feature = "tls")]
    let web_tls_resolver = if let Some((cert_path, key_path)) = web_tls_paths.clone() {
        let (cert_pem, key_pem) = read_tls_material(Some(&cert_path), Some(&key_path))?;
        Some(Arc::new(
            lanx_connect::ReloadableCertResolver::new(
                cert_path,
                key_path,
                &cert_pem,
                &key_pem,
                initial_reload_interval,
            )
            .map_err(|_| StartupError::TlsMaterialMissing)?,
        ))
    } else {
        None
    };
    #[cfg(feature = "tls")]
    let agent_tls_material = if has_agent_tls {
        Some(read_tls_material(
            config.agent_tls_cert.as_deref(),
            config.agent_tls_key.as_deref(),
        )?)
    } else {
        None
    };
    #[cfg(feature = "tls")]
    let agent_tls_resolver = match (agent_tls_paths.clone(), agent_tls_material.as_ref()) {
        (Some((cert_path, key_path)), Some((cert_pem, key_pem))) => Some(Arc::new(
            lanx_connect::ReloadableCertResolver::new(
                cert_path,
                key_path,
                cert_pem,
                key_pem,
                initial_reload_interval,
            )
            .map_err(|_| StartupError::TlsMaterialMissing)?,
        )),
        _ => None,
    };
    #[cfg(not(feature = "tls"))]
    if has_web_tls || has_agent_tls || config.legacy_tls_listen.is_some() {
        return Err(StartupError::TlsNotEnabled);
    }

    let static_server = match config.web_dir.as_deref() {
        Some(directory) => StaticServer::from_directory(directory, config.web_csp.as_deref())
            .map_err(|_| StartupError::WebDir)?,
        None => StaticServer::embedded(config.web_csp.as_deref()),
    };

    let shared_web_agent =
        effective_web_listen.is_some() && effective_web_listen == config.agent_listen;
    let mut bound_addrs = HashSet::new();

    let web_listener = match effective_web_listen {
        Some(address) => {
            bound_addrs.insert(address);
            Some((address, bind(address)?))
        }
        None => None,
    };
    let agent_listener = if shared_web_agent {
        None
    } else {
        match config.agent_listen {
            Some(address) if bound_addrs.insert(address) => Some((address, bind(address)?)),
            _ => None,
        }
    };
    #[cfg(feature = "tls")]
    let legacy_tls_listener = match config.legacy_tls_listen {
        Some(address) if bound_addrs.insert(address) => Some((address, bind(address)?)),
        _ => None,
    };
    let static_addrs = bound_addrs;

    println!(
        "lanx-server: database driver `{}`",
        dsn_scheme(&config.database)
    );
    println!(
        "lanx-server: dashboard login: {}",
        if config.admin_username.is_some() && config.admin_password_hash.is_some() {
            "admin credentials configured"
        } else {
            "admin credentials not configured"
        }
    );
    if let Some(address) = effective_web_listen {
        if shared_web_agent {
            let mode = if has_web_tls || has_agent_tls {
                "tls https/wss"
            } else {
                "plain tcp/ws/http"
            };
            println!("lanx-server: listening on {address} (shared web+agent, {mode})");
        } else {
            let mode = if has_web_tls { "https" } else { "http" };
            println!("lanx-server: web listening on {address} ({mode})");
        }
        if !address.ip().is_loopback() && !has_web_tls && config.web_allow_insecure {
            println!(
                "lanx-server: warning: the plain web listener on {address} exposes traffic without encryption; prefer TLS"
            );
        }
    }
    if !shared_web_agent && let Some(address) = config.agent_listen {
        let mode = if has_agent_tls {
            "tls https/wss"
        } else {
            "plain tcp/ws/http"
        };
        println!("lanx-server: agent listening on {address} ({mode})");
        if !address.ip().is_loopback() && !has_agent_tls && config.agent_allow_insecure {
            println!(
                "lanx-server: warning: the plain agent listener on {address} exposes tokens and reports without encryption; prefer TLS"
            );
        }
    }
    #[cfg(feature = "tls")]
    if let Some((address, _)) = legacy_tls_listener.as_ref() {
        println!("lanx-server: listening on {address} (tls https/wss)");
    }

    let auth: AuthFn = {
        let store = Arc::clone(&store);
        Arc::new(move |agent_id: &str, token: &str| authenticate_agent(&store, agent_id, token))
    };
    let reject_auth: AuthFn = Arc::new(|_agent_id: &str, _token: &str| false);

    let ingest = Arc::new(Ingest::new(
        Arc::clone(&store),
        IngestOptions {
            min_report_interval_ms: config.min_report_interval_ms,
            reports_per_agent: config.reports_per_agent,
            reports_max_bytes_per_agent: config.reports_max_bytes_per_agent,
            traffic_retention_days: config.traffic_retention_days,
            online_retention_days: config.online_retention_days,
            service_retention_days: config.service_retention_days,
            online_window_ms: config.offline_after_seconds.saturating_mul(1000),
        },
    ));
    let web_app = Arc::new(WebApp::new(
        Arc::clone(&store),
        static_server,
        config.admin_username.as_deref(),
        config.admin_password_hash.as_deref(),
        config.offline_after_seconds,
        config.session_ttl_seconds,
        config.public_homepage,
        config.online_retention_days,
    ));
    let offline_after_handle = web_app.offline_after_seconds_handle();
    let on_report: ReportFn = {
        let ingest = Arc::clone(&ingest);
        let store = Arc::clone(&store);
        let offline_after = Arc::clone(&offline_after_handle);
        Arc::new(move |report| {
            ingest.set_online_window_ms(
                offline_after
                    .load(std::sync::atomic::Ordering::Relaxed)
                    .saturating_mul(1000),
            );
            handle_report(&ingest, store.as_ref(), report, server_now_ms())
        })
    };
    let app: HttpAppFn = Arc::clone(&web_app).into_app_fn();

    let options = ServerOptions {
        max_connections: config.max_connections,
        handshake_timeout: config.handshake_timeout,
        idle_timeout: config.idle_timeout,
        max_message_bytes: config.max_message_bytes,
        max_inflight_bytes: config.max_inflight_bytes,
    };

    let (sender, receiver) = mpsc::channel::<(&'static str, Result<(), ConnectError>)>();

    if let Some((_, listener)) = web_listener {
        let sender = sender.clone();
        let thread_options = options.clone();
        let thread_auth = if shared_web_agent {
            Arc::clone(&auth)
        } else {
            Arc::clone(&reject_auth)
        };
        let thread_report = Arc::clone(&on_report);
        let thread_app = Arc::clone(&app);
        #[cfg(feature = "tls")]
        let thread_tls = web_tls_resolver.clone().or_else(|| {
            if shared_web_agent {
                agent_tls_resolver.clone()
            } else {
                None
            }
        });
        thread::Builder::new()
            .name("lanx-server-web".to_owned())
            .spawn(move || {
                #[cfg(feature = "tls")]
                let result = if let Some(resolver) = thread_tls {
                    lanx_connect::serve_tls_with_app_resolver(
                        listener,
                        thread_options,
                        resolver,
                        thread_auth,
                        thread_report,
                        thread_app,
                    )
                } else {
                    lanx_connect::serve_plain_with_app(
                        listener,
                        thread_options,
                        thread_auth,
                        thread_report,
                        thread_app,
                    )
                };
                #[cfg(not(feature = "tls"))]
                let result = lanx_connect::serve_plain_with_app(
                    listener,
                    thread_options,
                    thread_auth,
                    thread_report,
                    thread_app,
                );
                let _ = sender.send(("web", result));
            })
            .map_err(|_| StartupError::ThreadSpawn)?;
    }

    if let Some((_, listener)) = agent_listener {
        let sender = sender.clone();
        let thread_options = options.clone();
        let thread_auth = Arc::clone(&auth);
        let thread_report = Arc::clone(&on_report);
        #[cfg(feature = "tls")]
        let thread_tls = agent_tls_material.clone();
        thread::Builder::new()
            .name("lanx-server-agent".to_owned())
            .spawn(move || {
                #[cfg(feature = "tls")]
                let result = if let Some((cert_pem, key_pem)) = thread_tls {
                    lanx_connect::serve_tls(
                        listener,
                        thread_options,
                        cert_pem,
                        key_pem,
                        thread_auth,
                        thread_report,
                    )
                } else {
                    lanx_connect::serve_plain(listener, thread_options, thread_auth, thread_report)
                };
                #[cfg(not(feature = "tls"))]
                let result =
                    lanx_connect::serve_plain(listener, thread_options, thread_auth, thread_report);
                let _ = sender.send(("agent", result));
            })
            .map_err(|_| StartupError::ThreadSpawn)?;
    }

    #[cfg(feature = "tls")]
    if let Some((_, listener)) = legacy_tls_listener {
        let Some(resolver) = agent_tls_resolver
            .clone()
            .or_else(|| web_tls_resolver.clone())
        else {
            return Err(StartupError::TlsMaterialMissing);
        };
        let sender = sender.clone();
        let thread_options = options.clone();
        let thread_auth = Arc::clone(&auth);
        let thread_report = Arc::clone(&on_report);
        let thread_app = Arc::clone(&app);
        thread::Builder::new()
            .name("lanx-server-tls".to_owned())
            .spawn(move || {
                let result = lanx_connect::serve_tls_with_app_resolver(
                    listener,
                    thread_options,
                    resolver,
                    thread_auth,
                    thread_report,
                    thread_app,
                );
                let _ = sender.send(("tls", result));
            })
            .map_err(|_| StartupError::ThreadSpawn)?;
    }

    let report_manager = Arc::new(Mutex::new(ReportListenerManager::new(
        options.clone(),
        Arc::clone(&auth),
        Arc::clone(&on_report),
        web_tls_paths,
        agent_tls_paths,
        initial_reload_interval,
        config.agent_allow_insecure,
        static_addrs,
    )));
    if let Ok(mut manager) = report_manager.lock()
        && let Err(code) = manager.reconcile(effective_report_listen, initial_report_tls)
    {
        eprintln!("lanx-server: failed to start initial report listeners ({code})");
    }
    web_app.set_default_web_listen(config.web_listen);
    web_app.set_default_web_tls(
        config
            .web_tls_cert
            .as_deref()
            .and_then(|path| path.to_str()),
        config.web_tls_key.as_deref().and_then(|path| path.to_str()),
    );
    let restart_flag = Arc::clone(&shutdown);
    web_app.set_restart_callback(Arc::new(move || {
        let restart_flag = Arc::clone(&restart_flag);
        // 延迟触发退出信号，让管理端请求先完整返回 HTTP 200 响应
        // Delay setting the shutdown flag so the admin HTTP 200 response completes before exit begins
        let _ = thread::Builder::new()
            .name("lanx-server-restart".to_owned())
            .spawn(move || {
                thread::sleep(Duration::from_millis(300));
                println!("lanx-server: restart requested from webui; exiting gracefully");
                restart_flag.store(true, Ordering::SeqCst);
            });
    }));
    let reloader_manager = Arc::clone(&report_manager);
    #[cfg(feature = "tls")]
    let web_reloader_resolver = web_tls_resolver.clone();
    web_app.set_report_listener_reloader(
        ReportListenAddrs {
            http: config.http_listen,
            ws: config.ws_listen,
            tcp: config.tcp_listen,
        },
        Arc::new(move |target, tls_config| {
            #[cfg(feature = "tls")]
            if let Some(resolver) = web_reloader_resolver.as_ref() {
                resolver.set_interval(Duration::from_secs(tls_config.reload_interval_seconds));
            }
            let mut manager = reloader_manager.lock().map_err(|_| "internal_error")?;
            manager.reconcile(target, tls_config)
        }),
    );

    let alert_shutdown = Arc::new(AtomicBool::new(false));
    let ddns_shutdown = Arc::new(AtomicBool::new(false));
    let alert_evaluator = crate::notifications::spawn_alert_evaluator(
        Arc::clone(&store),
        offline_after_handle,
        Arc::clone(&alert_shutdown),
    );
    let ddns_worker = crate::ddns::spawn_worker(Arc::clone(&store), Arc::clone(&ddns_shutdown));

    drop(sender);
    let listener_failure = loop {
        if shutdown.load(Ordering::Relaxed) {
            break None;
        }
        match receiver.recv_timeout(SHUTDOWN_POLL_INTERVAL) {
            Ok((name, Ok(()))) => {
                if shutdown.load(Ordering::Relaxed) {
                    break None;
                }
                break Some(StartupError::ListenerStopped { name });
            }
            Ok((name, Err(error))) => break Some(StartupError::Listener { name, error }),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                break Some(StartupError::ListenerStopped { name: "all" });
            }
        }
    };
    let Some(listener_failure) = listener_failure else {
        // 收到退出信号后通知后台任务停止，最多等待有限时间让当前工作收尾后成功退出
        // On a shutdown signal, notify background tasks and wait at most a bounded time for current work before exiting successfully
        println!("lanx-server: shutting down");
        alert_shutdown.store(true, Ordering::Relaxed);
        ddns_shutdown.store(true, Ordering::Relaxed);
        if let Ok(mut manager) = report_manager.lock() {
            manager.stop_all();
        }
        let (finished_tx, finished_rx) = mpsc::channel();
        for handle in [alert_evaluator, ddns_worker] {
            let finished_tx = finished_tx.clone();
            thread::spawn(move || {
                let _ = handle.join();
                let _ = finished_tx.send(());
            });
        }
        drop(finished_tx);
        let deadline = Instant::now() + SHUTDOWN_GRACE;
        for _ in 0..2 {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            if finished_rx.recv_timeout(remaining).is_err() {
                break;
            }
        }
        return Ok(());
    };
    Err(listener_failure)
}

fn bind(address: SocketAddr) -> Result<TcpListener, StartupError> {
    TcpListener::bind(address).map_err(|_| StartupError::Bind { address })
}

fn resolve_startup_web_listen(
    saved: &BTreeMap<String, String>,
    fallback: Option<SocketAddr>,
) -> Option<SocketAddr> {
    saved
        .get("web_listen")
        .map(|raw| raw.trim())
        .filter(|raw| !raw.is_empty())
        .and_then(|raw| raw.parse::<SocketAddr>().ok())
        .or(fallback)
}

// 数据库中存在该键时优先使用其值，空字符串表示显式关闭 Web TLS
// Prefer the database value when present; an empty string explicitly disables Web TLS
fn resolve_startup_web_tls_path(
    saved: &BTreeMap<String, String>,
    key: &str,
    fallback: Option<PathBuf>,
) -> Option<PathBuf> {
    match saved.get(key) {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(PathBuf::from(trimmed))
            }
        }
        None => fallback,
    }
}

// 数据库中存在该键时优先使用其值，空字符串表示显式关闭对应额外监听
// Prefer the database value when present; an empty string explicitly disables that extra listener
fn resolve_startup_report_listen(
    saved: &BTreeMap<String, String>,
    key: &str,
    fallback: Option<SocketAddr>,
) -> Option<SocketAddr> {
    match saved.get(key) {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                trimmed.parse::<SocketAddr>().ok()
            }
        }
        None => fallback,
    }
}

struct ActiveReportListener {
    addr: SocketAddr,
    cert_pair: Option<(PathBuf, PathBuf)>,
    #[cfg(feature = "tls")]
    resolver: Option<Arc<lanx_connect::ReloadableCertResolver>>,
    shutdown: Arc<AtomicBool>,
    handle: thread::JoinHandle<()>,
}

// 管理可动态启停的 HTTP/WS/TCP 额外上报监听线程，避免修改上报端口时重启整个服务端
// Manage dynamically startable/stoppable HTTP/WS/TCP report listener threads so changing report ports needs no server restart
struct ReportListenerManager {
    options: ServerOptions,
    auth: AuthFn,
    on_report: ReportFn,
    web_tls_paths: Option<(PathBuf, PathBuf)>,
    agent_tls_paths: Option<(PathBuf, PathBuf)>,
    reload_interval: Duration,
    agent_allow_insecure: bool,
    static_addrs: HashSet<SocketAddr>,
    active: HashMap<&'static str, ActiveReportListener>,
}

impl ReportListenerManager {
    #[allow(clippy::too_many_arguments)]
    fn new(
        options: ServerOptions,
        auth: AuthFn,
        on_report: ReportFn,
        web_tls_paths: Option<(PathBuf, PathBuf)>,
        agent_tls_paths: Option<(PathBuf, PathBuf)>,
        reload_interval: Duration,
        agent_allow_insecure: bool,
        static_addrs: HashSet<SocketAddr>,
    ) -> Self {
        Self {
            options,
            auth,
            on_report,
            web_tls_paths,
            agent_tls_paths,
            reload_interval,
            agent_allow_insecure,
            static_addrs,
            active: HashMap::new(),
        }
    }

    fn resolve_tls_pair(
        &self,
        name: &'static str,
        tls_config: &ReportTlsConfig,
    ) -> Option<(PathBuf, PathBuf)> {
        let explicit = match name {
            "http" => match (&tls_config.http_cert, &tls_config.http_key) {
                (Some(cert), Some(key)) => Some((PathBuf::from(cert), PathBuf::from(key))),
                _ => None,
            },
            "ws" => match (&tls_config.ws_cert, &tls_config.ws_key) {
                (Some(cert), Some(key)) => Some((PathBuf::from(cert), PathBuf::from(key))),
                _ => None,
            },
            _ => None,
        };
        if explicit.is_some() {
            return explicit;
        }
        // 留空时优先复用 WebUI TLS（若已配置），否则回落到旧版 agent TLS
        // Reuse WebUI TLS when empty, otherwise fall back to legacy agent TLS
        if name == "tcp" {
            self.agent_tls_paths
                .clone()
                .or_else(|| self.web_tls_paths.clone())
        } else {
            self.web_tls_paths
                .clone()
                .or_else(|| self.agent_tls_paths.clone())
        }
    }

    fn reconcile(
        &mut self,
        target: ReportListenAddrs,
        tls_config: ReportTlsConfig,
    ) -> Result<(), &'static str> {
        self.reload_interval = Duration::from_secs(tls_config.reload_interval_seconds);
        #[cfg(feature = "tls")]
        for active in self.active.values() {
            if let Some(resolver) = active.resolver.as_ref() {
                resolver.set_interval(self.reload_interval);
            }
        }
        let entries = [
            ("http", target.http),
            ("ws", target.ws),
            ("tcp", target.tcp),
        ];
        for (name, addr_opt) in entries {
            let cert_pair = self.resolve_tls_pair(name, &tls_config);
            if let Some(addr) = addr_opt
                && !addr.ip().is_loopback()
                && cert_pair.is_none()
                && !self.agent_allow_insecure
            {
                return Err("insecure_listen_not_allowed");
            }
            #[cfg(not(feature = "tls"))]
            if addr_opt.is_some() && cert_pair.is_some() {
                return Err("tls_not_enabled");
            }
        }

        // 先绑定所有需要变更的新端口，失败时保持原有监听不受影响
        // Bind all new or changed listeners before stopping existing ones so failures leave active listeners running
        struct PendingBind {
            name: &'static str,
            addr: SocketAddr,
            listener: TcpListener,
            cert_pair: Option<(PathBuf, PathBuf)>,
            #[cfg(feature = "tls")]
            resolver: Option<Arc<lanx_connect::ReloadableCertResolver>>,
        }
        let mut pending_binds: Vec<PendingBind> = Vec::new();
        let mut pending_addrs = HashSet::new();
        for (name, addr_opt) in entries {
            let cert_pair = self.resolve_tls_pair(name, &tls_config);
            if let Some(current) = self.active.get(name)
                && Some(current.addr) == addr_opt
                && current.cert_pair == cert_pair
            {
                pending_addrs.insert(current.addr);
            }
        }
        for (name, addr_opt) in entries {
            let cert_pair = self.resolve_tls_pair(name, &tls_config);
            let current_addr = self.active.get(name).map(|item| item.addr);
            let current_cert = self
                .active
                .get(name)
                .and_then(|item| item.cert_pair.clone());
            if current_addr == addr_opt && current_cert == cert_pair {
                continue;
            }
            let Some(addr) = addr_opt else {
                continue;
            };
            if self.static_addrs.contains(&addr) {
                continue;
            }
            // 允许同一组新配置中不同协议指向同一地址时只绑定一次
            // When multiple report protocols share one newly requested address, bind it only once
            if !pending_addrs.insert(addr) {
                continue;
            }
            #[cfg(feature = "tls")]
            let resolver = if let Some((ref cert_path, ref key_path)) = cert_pair {
                let (cert_pem, key_pem) = read_tls_material(Some(cert_path), Some(key_path))
                    .map_err(|_| "tls_cert_load_failed")?;
                Some(Arc::new(
                    lanx_connect::ReloadableCertResolver::new(
                        cert_path.clone(),
                        key_path.clone(),
                        &cert_pem,
                        &key_pem,
                        self.reload_interval,
                    )
                    .map_err(|_| "tls_cert_invalid")?,
                ))
            } else {
                None
            };
            let listener = TcpListener::bind(addr).map_err(|_| "listen_bind_failed")?;
            pending_binds.push(PendingBind {
                name,
                addr,
                listener,
                cert_pair,
                #[cfg(feature = "tls")]
                resolver,
            });
        }

        for (name, addr_opt) in entries {
            let cert_pair = self.resolve_tls_pair(name, &tls_config);
            let current_addr = self.active.get(name).map(|item| item.addr);
            let current_cert = self
                .active
                .get(name)
                .and_then(|item| item.cert_pair.clone());
            if current_addr == addr_opt && current_cert == cert_pair {
                continue;
            }
            if let Some(old) = self.active.remove(name) {
                old.shutdown.store(true, Ordering::Relaxed);
                let _ = old.handle.join();
                println!(
                    "lanx-server: {name} report listener stopped on {}",
                    old.addr
                );
            }
        }

        for pending in pending_binds {
            let name = pending.name;
            let addr = pending.addr;
            let listener = pending.listener;
            let shutdown = Arc::new(AtomicBool::new(false));
            let thread_shutdown = Arc::clone(&shutdown);
            let thread_options = self.options.clone();
            let thread_auth = Arc::clone(&self.auth);
            let thread_report = Arc::clone(&self.on_report);
            #[cfg(feature = "tls")]
            let thread_resolver = pending.resolver.clone();
            let mode = if pending.cert_pair.is_some() {
                "tls"
            } else {
                "plain"
            };
            let handle = thread::Builder::new()
                .name(format!("lanx-server-{name}"))
                .spawn(move || {
                    #[cfg(feature = "tls")]
                    let result = if let Some(resolver) = thread_resolver {
                        lanx_connect::serve_tls_with_resolver_until(
                            listener,
                            thread_options,
                            resolver,
                            thread_auth,
                            thread_report,
                            thread_shutdown,
                        )
                    } else {
                        lanx_connect::serve_plain_until(
                            listener,
                            thread_options,
                            thread_auth,
                            thread_report,
                            thread_shutdown,
                        )
                    };
                    #[cfg(not(feature = "tls"))]
                    let result = lanx_connect::serve_plain_until(
                        listener,
                        thread_options,
                        thread_auth,
                        thread_report,
                        thread_shutdown,
                    );
                    if let Err(error) = result {
                        eprintln!("lanx-server: {name} report listener exited: {error}");
                    }
                })
                .map_err(|_| "listen_bind_failed")?;
            println!("lanx-server: {name} report listener started on {addr} ({mode})");
            self.active.insert(
                name,
                ActiveReportListener {
                    addr,
                    cert_pair: pending.cert_pair,
                    #[cfg(feature = "tls")]
                    resolver: pending.resolver,
                    shutdown,
                    handle,
                },
            );
        }
        Ok(())
    }

    fn stop_all(&mut self) {
        for (name, old) in self.active.drain() {
            old.shutdown.store(true, Ordering::Relaxed);
            let _ = old.handle.join();
            println!(
                "lanx-server: {name} report listener stopped on {}",
                old.addr
            );
        }
    }
}

#[cfg(feature = "tls")]
fn read_tls_material(
    cert_path: Option<&Path>,
    key_path: Option<&Path>,
) -> Result<(Vec<u8>, Vec<u8>), StartupError> {
    let cert_path = cert_path.ok_or(StartupError::TlsMaterialMissing)?;
    let key_path = key_path.ok_or(StartupError::TlsMaterialMissing)?;

    let cert =
        read_limited(cert_path, MAX_TLS_FILE_BYTES).map_err(|error| StartupError::TlsFile {
            kind: "certificate",
            path: cert_path.to_path_buf(),
            error,
        })?;
    check_private_permissions(key_path).map_err(|error| StartupError::TlsPermissions {
        kind: "private key",
        path: key_path.to_path_buf(),
        error,
    })?;
    let key =
        read_limited(key_path, MAX_TLS_FILE_BYTES).map_err(|error| StartupError::TlsFile {
            kind: "private key",
            path: key_path.to_path_buf(),
            error,
        })?;
    Ok((cert, key))
}

/// 只取 DSN 的 scheme 用于启动日志，格式不符合时返回 unknown 而不回显原文
/// Take only the DSN scheme for the startup log, returning unknown instead of echoing the source when the form does not match
pub fn dsn_scheme(dsn: &str) -> &str {
    match dsn.find("://") {
        Some(index)
            if !dsn[..index].is_empty()
                && dsn[..index].bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.')
                }) =>
        {
            &dsn[..index]
        }
        _ => "unknown",
    }
}

/// 接受数据库托管凭证，数据库查询失败按拒绝处理并记录类别
/// Accept database-managed credentials, treating a database failure as a rejection and logging its category
fn authenticate_agent(store: &Arc<dyn Store>, agent_id: &str, token: &str) -> bool {
    if !is_valid_agent_id(agent_id) || !is_valid_token(token) {
        return false;
    }
    let digest = token_digest(token);
    match store.agent_credential_digest(agent_id) {
        Ok(Some(expected)) => constant_time_eq_digest(&expected, &digest),
        Ok(None) => false,
        Err(error) => {
            eprintln!(
                "lanx-server: failed to read an agent credential ({})",
                db_error_category(&error)
            );
            false
        }
    }
}

/// 先读取动作列表再保存报告，读取失败时报告不落库，Agent 重试不会产生重复记录
/// 动作列表与修订号取自读取时刻，保存报告期间的管理端变更会在下一次上报生效
///
/// Read the action list before storing the report, so a read failure stores nothing and an agent retry creates no duplicate
/// The action list and revision come from the read instant, so admin changes made while the report is stored apply on the next report
fn handle_report(
    ingest: &Ingest,
    store: &dyn Store,
    report: &AgentReport,
    server_time_ms: u64,
) -> Result<lanx_connect::ReportAck, String> {
    let (actions, actions_revision) = match current_actions_for_agent(store, &report.agent_id) {
        Ok(value) => value,
        Err(error) => {
            eprintln!(
                "lanx-server: failed to read service actions ({})",
                db_error_category(&error)
            );
            return Err("report rejected".to_owned());
        }
    };
    ingest.handle(report)?;
    Ok(lanx_connect::ReportAck {
        server_time_ms,
        actions,
        actions_revision,
    })
}

#[cfg(test)]
mod tests {
    use super::StartupError;
    use super::authenticate_agent;
    use super::dsn_scheme;
    use super::handle_report;
    #[cfg(all(unix, feature = "tls"))]
    use super::read_tls_material;
    use crate::ingest::{Ingest, IngestOptions};
    use lanx_db::{DbError, Store};
    use lanx_proto::token_digest;
    use lanx_proto::{AgentReport, CpuMetrics, MemoryMetrics, Metrics, SCHEMA_VERSION};
    use std::sync::Arc;

    #[test]
    fn extracts_only_the_dsn_scheme() {
        assert_eq!(dsn_scheme("sqlite://lanx.db"), "sqlite");
        assert_eq!(dsn_scheme("SQLite://C:/ProgramData/Lanx/lanx.db"), "SQLite");
        assert_eq!(dsn_scheme("no-scheme"), "unknown");
        assert_eq!(dsn_scheme("://missing"), "unknown");
        assert_eq!(dsn_scheme("sqlite://"), "sqlite");
    }

    #[test]
    fn accepts_config_and_database_credentials() {
        const CONFIG_TOKEN: &str = "example-config-token-0123456789abcdef0123456789";
        const WEBUI_TOKEN: &str = "example-webui-token-0123456789abcdef0123456789";

        let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
        store.migrate().expect("migrate the in-memory store");
        store
            .upsert_agent_credential("example-webui", &token_digest(WEBUI_TOKEN), 1_000)
            .expect("store the example credential");
        store
            .upsert_agent_credential("example-config", &token_digest(WEBUI_TOKEN), 1_000)
            .expect("store a stale example credential");

        assert!(authenticate_agent(&store, "example-config", WEBUI_TOKEN));
        assert!(authenticate_agent(&store, "example-webui", WEBUI_TOKEN));
        assert!(!authenticate_agent(&store, "example-webui", CONFIG_TOKEN));
        assert!(!authenticate_agent(&store, "example-config", CONFIG_TOKEN));
        assert!(!authenticate_agent(&store, "example-unknown", WEBUI_TOKEN));
        assert!(!authenticate_agent(&store, "example-config", "short"));
    }

    struct FailingActionsStore;

    impl Store for FailingActionsStore {
        fn migrate(&self) -> lanx_db::Result<()> {
            Ok(())
        }

        fn save_report(&self, _report: &AgentReport, _received_ms: u64) -> lanx_db::Result<()> {
            Ok(())
        }

        fn list_agents(&self) -> lanx_db::Result<Vec<lanx_db::AgentSummary>> {
            Ok(Vec::new())
        }

        fn latest_report(&self, _agent_id: &str) -> lanx_db::Result<Option<AgentReport>> {
            Ok(None)
        }

        fn report_history(
            &self,
            _agent_id: &str,
            _limit: usize,
        ) -> lanx_db::Result<Vec<AgentReport>> {
            Ok(Vec::new())
        }

        fn prune_agent_reports(&self, _agent_id: &str, _keep: usize) -> lanx_db::Result<u64> {
            Ok(0)
        }

        fn prune_agent_reports_to_bytes(
            &self,
            _agent_id: &str,
            _max_bytes: usize,
        ) -> lanx_db::Result<u64> {
            Ok(0)
        }

        fn setting(&self, _key: &str) -> lanx_db::Result<Option<String>> {
            Err(DbError::LockPoisoned)
        }
    }

    #[test]
    fn actions_read_failure_does_not_store_the_report() {
        let storage = lanx_db::open("sqlite://:memory:").expect("in-memory store");
        storage.migrate().expect("migrate the in-memory store");
        storage
            .upsert_agent_credential(
                "example",
                &token_digest("example-token-0123456789abcdef0123456789"),
                1_000,
            )
            .expect("store agent credential");
        let ingest = Ingest::new(
            Arc::clone(&storage),
            IngestOptions {
                min_report_interval_ms: 0,
                ..IngestOptions::default()
            },
        );
        assert!(handle_report(&ingest, &FailingActionsStore, &sample_report(), 10_000).is_err());
        assert!(
            storage
                .report_history("example", 10)
                .expect("history")
                .is_empty()
        );
    }

    #[test]
    fn successful_ack_carries_actions_and_stores_the_report() {
        let storage = lanx_db::open("sqlite://:memory:").expect("in-memory store");
        storage.migrate().expect("migrate the in-memory store");
        storage
            .upsert_agent_credential(
                "example",
                &token_digest("example-token-0123456789abcdef0123456789"),
                1_000,
            )
            .expect("store agent credential");
        let ingest = Ingest::new(
            Arc::clone(&storage),
            IngestOptions {
                min_report_interval_ms: 0,
                ..IngestOptions::default()
            },
        );
        let ack =
            handle_report(&ingest, storage.as_ref(), &sample_report(), 10_000).expect("report ack");
        assert_eq!(ack.server_time_ms, 10_000);
        assert!(ack.actions.is_empty());
        assert_eq!(ack.actions_revision, 0);
        assert_eq!(
            storage
                .report_history("example", 10)
                .expect("history")
                .len(),
            1
        );
    }

    fn sample_report() -> AgentReport {
        AgentReport {
            schema_version: SCHEMA_VERSION,
            agent_id: "example".to_owned(),
            hostname: "example-host".to_owned(),
            os: "linux".to_owned(),
            arch: "x86_64".to_owned(),
            agent_version: "example-version".to_owned(),
            os_name: None,
            os_version: None,
            cpu_model: None,
            region: None,
            public_ip: None,
            egress_ipv4: None,
            egress_ipv6: None,
            timestamp_ms: 1_000,
            metrics: Metrics {
                cpu: CpuMetrics {
                    usage_percent: 0.0,
                    per_core_percent: Vec::new(),
                },
                memory: MemoryMetrics {
                    total_bytes: 0,
                    used_bytes: 0,
                    available_bytes: 0,
                    swap_total_bytes: 0,
                    swap_used_bytes: 0,
                },
                disks: Vec::new(),
                networks: Vec::new(),
                processes: None,
                connections: None,
                load: None,
                uptime_seconds: 1,
            },
            service_results: Vec::new(),
        }
    }

    #[test]
    fn reports_an_invalid_web_directory_with_fixed_text() {
        let rendered = StartupError::WebDir.to_string();
        assert_eq!(
            rendered,
            "the configured `web_dir` is not an existing directory"
        );
    }

    #[cfg(all(unix, feature = "tls"))]
    #[test]
    fn rejects_a_tls_private_key_with_loose_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let base = std::env::temp_dir();
        let suffix = std::process::id();
        let config_path = base.join(format!("lanx-server-app-{suffix}-config.toml"));
        let cert_path = base.join(format!("lanx-server-app-{suffix}-cert.pem"));
        let key_path = base.join(format!("lanx-server-app-{suffix}-key.pem"));

        std::fs::write(&cert_path, b"example certificate").expect("write the certificate");
        std::fs::write(&key_path, b"example private key").expect("write the private key");
        std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o644))
            .expect("loosen the private key");
        std::fs::write(
            &config_path,
            format!(
                "listen = \"127.0.0.1:8080\"\ntls_listen = \"127.0.0.1:8443\"\ntls_cert = \"{}\"\ntls_key = \"{}\"\ndatabase = \"sqlite://:memory:\"\n",
                cert_path.display(),
                key_path.display()
            ),
        )
        .expect("write the configuration");
        std::fs::set_permissions(&config_path, std::fs::Permissions::from_mode(0o600))
            .expect("restrict the configuration");

        let config = crate::config::load_from(&config_path).expect("valid configuration");
        let error = read_tls_material(
            config.web_tls_cert.as_deref(),
            config.web_tls_key.as_deref(),
        )
        .expect_err("loose private key permissions");
        assert!(matches!(&error, StartupError::TlsPermissions { .. }));
        let rendered = error.to_string();
        assert!(rendered.contains("private key"));
        assert!(!rendered.contains("example private key"));

        std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600))
            .expect("restrict the private key");
        let (cert, key) = read_tls_material(
            config.web_tls_cert.as_deref(),
            config.web_tls_key.as_deref(),
        )
        .expect("private key accepted");
        assert_eq!(cert, b"example certificate");
        assert_eq!(key, b"example private key");

        let _ = std::fs::remove_file(&config_path);
        let _ = std::fs::remove_file(&cert_path);
        let _ = std::fs::remove_file(&key_path);
    }
}
