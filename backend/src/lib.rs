pub mod api;
pub mod auth;
pub mod db;
pub mod error;
pub mod fs_safe;
pub mod scanner;
pub mod scheduler;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

use auth::AuthManager;
use axum::extract::Request;
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS,
    ACCESS_CONTROL_ALLOW_ORIGIN, ORIGIN,
};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::Router;
use db::Database;
use scanner::ScanManager;
use tower_http::services::{ServeDir, ServeFile};

/// Shared lock-free cancellation registry mapping active `job_id` -> cancellation flag.
pub type ScanCancellationMap = Arc<RwLock<HashMap<String, Arc<AtomicBool>>>>;

/// Shared application state injected into Axum handlers.
#[derive(Clone)]
pub struct AppState {
    pub db: Database,
    pub cpu_cores: usize,
    pub runtime_mode: String,
    pub active_scan_cancellations: ScanCancellationMap,
    pub scan_manager: ScanManager,
    pub thumbnail_cache_dir: PathBuf,
    pub auth: AuthManager,
}

impl AppState {
    pub fn new(db: Database) -> Self {
        let cpu_cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        let runtime_mode = api::health::detect_runtime_mode();
        let thumbnail_cache_dir = db.thumbnail_cache_dir();
        let active_scan_cancellations: ScanCancellationMap =
            Arc::new(RwLock::new(HashMap::new()));
        let scan_manager = ScanManager::with_cancellation_map(active_scan_cancellations.clone());

        Self {
            db,
            cpu_cores,
            runtime_mode,
            active_scan_cancellations,
            scan_manager,
            thumbnail_cache_dir,
            auth: AuthManager::disabled(),
        }
    }

    /// Configures optional password protection (`KEEPIO_PASSWORD`).
    /// Passing `None` or an empty/blank string keeps authentication disabled.
    pub fn with_password(mut self, password: Option<String>) -> Self {
        self.auth = AuthManager::from_password(password.as_deref());
        self
    }

    /// Overrides the on-disk thumbnail cache directory (useful for isolated tests).
    pub fn with_thumbnail_cache_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.thumbnail_cache_dir = dir.into();
        self
    }

    /// Overrides the reported runtime mode (`"desktop"` or `"docker"`).
    pub fn with_runtime_mode(mut self, mode: impl Into<String>) -> Self {
        self.runtime_mode = mode.into();
        self
    }
}

/// Drop guard ensuring background tasks spawned for an embedded server (scheduler
/// and any active scan workers) are aborted/cancelled when the server task exits.
struct EmbeddedCleanupGuard {
    scheduler_handle: tokio::task::JoinHandle<()>,
    cancellations: ScanCancellationMap,
}

impl Drop for EmbeddedCleanupGuard {
    fn drop(&mut self) {
        self.scheduler_handle.abort();
        if let Ok(map) = self.cancellations.read() {
            for flag in map.values() {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
    }
}

/// Starts the embedded Keepio Axum HTTP server for Desktop (Tauri) usage.
///
/// Initializes SQLite (`<data_dir>/keepio.db`) and the thumbnail cache directory
/// (`<data_dir>/thumbnails`), auto-prunes expired `activity_logs`, spawns the background
/// job scheduler, binds Axum to `127.0.0.1:0` (OS-assigned ephemeral port), and returns
/// `(bound_port, server_join_handle)`.
pub async fn start_embedded_server(
    data_dir: PathBuf,
) -> Result<(u16, tokio::task::JoinHandle<()>), Box<dyn std::error::Error + Send + Sync>> {
    std::fs::create_dir_all(&data_dir)?;
    let thumbnails_dir = data_dir.join("thumbnails");
    std::fs::create_dir_all(&thumbnails_dir)?;

    let db_path = data_dir.join("keepio.db");
    tracing::info!(
        db = %db_path.display(),
        thumbnails = %thumbnails_dir.display(),
        "Opening Keepio SQLite database (embedded desktop mode)"
    );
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

    let state = AppState::new(db)
        .with_thumbnail_cache_dir(thumbnails_dir)
        .with_runtime_mode("desktop");
    let cleanup_guard = EmbeddedCleanupGuard {
        scheduler_handle: scheduler::spawn_scheduler(state.clone()),
        cancellations: state.active_scan_cancellations.clone(),
    };

    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
    let port = listener.local_addr()?.port();

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        cpu_cores = state.cpu_cores,
        runtime_mode = %state.runtime_mode,
        bind = %format!("127.0.0.1:{port}"),
        thumbnail_cache = %state.thumbnail_cache_dir.display(),
        "Starting embedded Keepio backend"
    );

    let app = build_router(state);
    let handle = tokio::spawn(async move {
        let _cleanup = cleanup_guard;
        if let Err(err) = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        {
            tracing::error!(error = %err, "Embedded Keepio HTTP server exited with error");
        }
    });

    Ok((port, handle))
}

/// Builds the Keepio HTTP router mounted under `/api/v1` without static SPA serving.
pub fn build_router(state: AppState) -> Router {
    build_router_with_static(state, None)
}

/// Builds the full Keepio HTTP router mounted under `/api/v1`, optionally serving the
/// compiled frontend SPA from `static_dir` with `index.html` fallback for client routes.
pub fn build_router_with_static(state: AppState, static_dir: Option<&Path>) -> Router {
    let mut router = Router::new().nest("/api/v1", api::router(state.clone()));

    if let Some(dir) = static_dir {
        let index_html = dir.join("index.html");
        let serve_spa = ServeDir::new(dir).fallback(ServeFile::new(index_html));
        router = router.fallback_service(serve_spa);
    }

    router
        .layer(middleware::from_fn(cors_middleware))
        .with_state(state)
}

/// Lightweight CORS middleware allowing local dev frontends (Vite / Tauri) to call `/api/v1`.
async fn cors_middleware(req: Request, next: Next) -> Response {
    let origin = req
        .headers()
        .get(ORIGIN)
        .and_then(|v| v.to_str().ok())
        .filter(|o| is_allowed_origin(o))
        .map(ToOwned::to_owned);

    if req.method() == Method::OPTIONS {
        let mut resp = StatusCode::NO_CONTENT.into_response();
        apply_cors_headers(resp.headers_mut(), origin.as_deref());
        return resp;
    }

    let mut resp = next.run(req).await;
    apply_cors_headers(resp.headers_mut(), origin.as_deref());
    resp
}

fn is_allowed_origin(origin: &str) -> bool {
    origin.starts_with("http://localhost:")
        || origin.starts_with("http://127.0.0.1:")
        || origin == "http://localhost"
        || origin == "http://127.0.0.1"
        || origin == "tauri://localhost"
        || origin == "http://tauri.localhost"
        || origin == "https://tauri.localhost"
}

fn apply_cors_headers(headers: &mut axum::http::HeaderMap, origin: Option<&str>) {
    if let Some(orig) = origin {
        if let Ok(val) = HeaderValue::from_str(orig) {
            headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, val);
            headers.insert(
                ACCESS_CONTROL_ALLOW_CREDENTIALS,
                HeaderValue::from_static("true"),
            );
        }
    } else {
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    }
    headers.insert(
        ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, PUT, PATCH, DELETE, OPTIONS"),
    );
    headers.insert(
        ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type, Accept, Cache-Control, Last-Event-ID"),
    );
}
