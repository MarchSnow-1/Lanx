//! 动态启停的 HTTP/WS/TCP 额外上报监听管理器，支持每协议独立 TLS 路径与热加载
//! Dynamically managed HTTP/WS/TCP report listener threads with per-protocol TLS paths and hot-reload

use std::collections::{HashMap, HashSet};
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use lanx_connect::{AuthFn, ReportFn, ServerOptions};

#[cfg(feature = "tls")]
use crate::app::read_tls_material;
use crate::web::{ReportListenAddrs, ReportTlsConfig};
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
pub(crate) struct ReportListenerManager {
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
    pub(crate) fn new(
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

    pub(crate) fn reconcile(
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
            let listener = lanx_connect::bind_listener(addr).map_err(|_| "listen_bind_failed")?;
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

    pub(crate) fn stop_all(&mut self) {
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
