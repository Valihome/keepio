use std::net::SocketAddr;
use std::path::PathBuf;

use keepio_backend::api::health::detect_runtime_mode;
use keepio_backend::db::Database;
use keepio_backend::{build_router_with_static, AppState};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("keepio_backend=info")),
        )
        .init();

    let runtime_mode = detect_runtime_mode();
    let db_path = resolve_db_path(&runtime_mode);
    let bind_addr = resolve_bind_addr()?;
    let static_dir = resolve_static_dir();
    let browse_root = resolve_browse_root_display();

    tracing::info!(db = %db_path.display(), "Opening Keepio SQLite database");
    let db = Database::open(&db_path)?;

    match db.prune_activity_logs() {
        Ok(pruned) if pruned > 0 => {
            tracing::info!(pruned, "Auto-pruned expired/excess activity_logs on startup");
        }
        Ok(_) => {}
        Err(err) => {
            tracing::warn!(error = %err, "Failed to auto-prune activity_logs on startup");
        }
    }

    let password = std::env::var("KEEPIO_PASSWORD")
        .ok()
        .filter(|p| !p.trim().is_empty());
    let state = AppState::new(db).with_password(password);
    let _scheduler_handle = keepio_backend::scheduler::spawn_scheduler(state.clone());

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        cpu_cores = state.cpu_cores,
        runtime_mode = %state.runtime_mode,
        auth_enabled = state.auth.is_enabled(),
        bind = %bind_addr,
        browse_root = %browse_root,
        thumbnail_cache = %state.thumbnail_cache_dir.display(),
        static_dir = static_dir.as_deref().map(|p| p.display().to_string()).as_deref().unwrap_or("disabled"),
        "Starting Keepio backend"
    );

    let app = build_router_with_static(state, static_dir.as_deref());
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;

    Ok(())
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn resolve_bind_addr() -> Result<SocketAddr, std::net::AddrParseError> {
    let raw = env_non_empty("KEEPIO_BIND_ADDR")
        .or_else(|| env_non_empty("KEEPIO_BIND"))
        .unwrap_or_else(|| "0.0.0.0:8080".to_string());
    raw.parse()
}

fn resolve_db_path(runtime_mode: &str) -> PathBuf {
    if let Some(configured) = env_non_empty("KEEPIO_DB_PATH") {
        return PathBuf::from(configured);
    }

    if runtime_mode == "docker" || cfg!(unix) {
        PathBuf::from("/data/keepio.db")
    } else {
        PathBuf::from("keepio.db")
    }
}

fn resolve_static_dir() -> Option<PathBuf> {
    let dir = env_non_empty("KEEPIO_STATIC_DIR").map(PathBuf::from)?;
    if dir.is_dir() {
        Some(dir)
    } else {
        tracing::warn!(
            static_dir = %dir.display(),
            "KEEPIO_STATIC_DIR is set but directory does not exist; static SPA serving disabled"
        );
        None
    }
}

fn resolve_browse_root_display() -> String {
    if let Some(root) = env_non_empty("KEEPIO_BROWSE_ROOT") {
        return root;
    }

    #[cfg(windows)]
    {
        "drives (A:\\..Z:\\)".to_string()
    }

    #[cfg(not(windows))]
    {
        if std::path::Path::new("/mnt").is_dir() {
            "/mnt".to_string()
        } else {
            "/".to_string()
        }
    }
}

async fn shutdown_signal() {
    if let Err(err) = tokio::signal::ctrl_c().await {
        tracing::error!(error = %err, "Failed to listen for shutdown signal");
    } else {
        tracing::info!("Shutdown signal received, stopping Keepio backend");
    }
}
