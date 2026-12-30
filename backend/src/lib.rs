pub mod api;
pub mod auth;
pub mod db;
pub mod error;
pub mod fs_safe;
pub mod scanner;
pub mod scheduler;

use std::collections::HashMap;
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
