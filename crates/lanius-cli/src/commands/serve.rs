//! Server mode: runs the gateway with the MCP gateway mounted at `/mcp`
//! (when enabled), until SIGINT/SIGTERM. On Unix, SIGHUP re-reads the config
//! file and applies it without a restart, like a settings change in the
//! desktop app. Environment variables still override it.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use lanius_mcp_gateway::Hub;

use crate::settings::{self, Settings};

/// How often idle MCP processes and expired sessions are reaped.
const MCP_REAP_EVERY: Duration = Duration::from_secs(15);

/// Runs the gateway until a shutdown signal arrives.
///
/// Side effects: binds the configured host/port, starts MCP server processes
/// on demand, and stops them all on shutdown.
pub(crate) async fn run(settings: Settings, config_path: Option<PathBuf>) -> Result<()> {
    let hub = Arc::new(Hub::new(&settings.hub_config()));
    let mcp_router = lanius_mcp_gateway::router(Arc::clone(&hub));
    let routes = |settings: &Settings| {
        if settings.mcp_enabled {
            mcp_router.clone()
        } else {
            axum::Router::new()
        }
    };

    let mut handle =
        lanius_core::server::spawn_with_routes(settings.gateway.clone(), routes(&settings))
            .await
            .map_err(|e| anyhow!("{e}"))?;
    if settings.mcp_enabled {
        tracing::info!(
            servers = settings.mcp.servers.len(),
            "MCP gateway enabled at /mcp"
        );
    }
    let reaper = tokio::spawn(Arc::clone(&hub).reap_loop(MCP_REAP_EVERY));

    let mut signals = Signals::install();
    loop {
        match signals.next().await {
            Signal::Shutdown => break,
            Signal::Reload => {
                tracing::info!("SIGHUP received; reloading configuration");
                let next = match settings::load(config_path.as_deref()) {
                    Ok(next) => next,
                    Err(e) => {
                        tracing::error!("reload failed, keeping the running configuration: {e:#}");
                        continue;
                    }
                };
                if let Err(e) = next.gateway.validate() {
                    tracing::error!("reload failed, keeping the running configuration: {e}");
                    continue;
                }
                if let Err(e) = handle
                    .reload_with_routes(next.gateway.clone(), routes(&next))
                    .await
                {
                    tracing::error!("reload failed, keeping the running configuration: {e}");
                    continue;
                }
                hub.reload(&next.hub_config()).await;
                tracing::info!(
                    listening = %handle.local_addr(),
                    mcp_enabled = next.mcp_enabled,
                    "configuration reloaded"
                );
            }
        }
    }

    tracing::info!("shutdown signal received");
    reaper.abort();
    hub.shutdown().await;
    handle.shutdown().await.map_err(|e| anyhow!("{e}"))
}

// Windows has no SIGHUP, so `Reload` is only produced on Unix.
#[cfg_attr(not(unix), allow(dead_code))]
enum Signal {
    Shutdown,
    Reload,
}

/// SIGINT/SIGTERM (shutdown) and SIGHUP (reload) listeners, installed once so
/// a signal arriving during a reload is not lost.
struct Signals {
    #[cfg(unix)]
    int: Option<tokio::signal::unix::Signal>,
    #[cfg(unix)]
    term: Option<tokio::signal::unix::Signal>,
    #[cfg(unix)]
    hup: Option<tokio::signal::unix::Signal>,
}

impl Signals {
    fn install() -> Self {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            let listen = |kind: SignalKind, name: &str| {
                signal(kind)
                    .map_err(|e| tracing::error!("failed to listen for {name}: {e}"))
                    .ok()
            };
            Self {
                int: listen(SignalKind::interrupt(), "SIGINT"),
                term: listen(SignalKind::terminate(), "SIGTERM"),
                hup: listen(SignalKind::hangup(), "SIGHUP"),
            }
        }
        #[cfg(not(unix))]
        Self {}
    }

    async fn next(&mut self) -> Signal {
        #[cfg(unix)]
        {
            tokio::select! {
                () = recv(&mut self.int) => Signal::Shutdown,
                () = recv(&mut self.term) => Signal::Shutdown,
                () = recv(&mut self.hup) => Signal::Reload,
            }
        }
        #[cfg(not(unix))]
        {
            if let Err(e) = tokio::signal::ctrl_c().await {
                tracing::error!("failed to listen for shutdown signal: {e}");
            }
            Signal::Shutdown
        }
    }
}

/// Waits on `signal`, or forever when its handler could not be installed.
#[cfg(unix)]
async fn recv(signal: &mut Option<tokio::signal::unix::Signal>) {
    match signal {
        Some(signal) => {
            signal.recv().await;
        }
        None => std::future::pending().await,
    }
}
