use std::path::Path;

use axum::extract::State;
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::AppState;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    pub cpu_cores: usize,
    pub runtime_mode: String,
}

/// Detects whether Keepio is running inside a Docker/container environment or on Desktop.
pub fn detect_runtime_mode() -> String {
    if let Ok(mode) = std::env::var("KEEPIO_RUNTIME_MODE") {
        let normalized = mode.trim().to_ascii_lowercase();
        if matches!(normalized.as_str(), "docker" | "desktop") {
            return normalized;
        }
    }

    if Path::new("/.dockerenv").exists() {
        "docker".to_string()
    } else {
        "desktop".to_string()
    }
}

/// `GET /api/v1/health`
pub async fn get_health(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        cpu_cores: state.cpu_cores,
        runtime_mode: state.runtime_mode,
    })
}
