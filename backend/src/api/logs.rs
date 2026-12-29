use axum::extract::{Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::db::logs::PaginatedActivityLogs;
use crate::error::AppError;
use crate::AppState;

#[derive(Debug, Default, Deserialize)]
pub struct ListLogsQuery {
    pub page: Option<u64>,
    pub limit: Option<u64>,
    /// Single level (`info` | `success` | `warn` | `error`) or comma-separated list (e.g. `warn,error`).
    pub level: Option<String>,
    pub job_id: Option<String>,
    pub category: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ClearLogsQuery {
    pub job_id: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ClearLogsResponse {
    pub deleted: u64,
}

/// `GET /api/v1/logs`
pub async fn list_logs(
    State(state): State<AppState>,
    Query(query): Query<ListLogsQuery>,
) -> Result<Json<PaginatedActivityLogs>, AppError> {
    let levels = parse_levels(query.level.as_deref())?;

    if let Some(ref cat) = query.category {
        if !matches!(
            cat.as_str(),
            "scan" | "quarantine" | "restore" | "system" | "scheduler"
        ) {
            return Err(AppError::BadRequest(
                "Invalid 'category': expected 'scan', 'quarantine', 'restore', 'system', or 'scheduler'"
                    .to_string(),
            ));
        }
    }

    let page = query.page.unwrap_or(1);
    let limit = query.limit.unwrap_or(50);
    let job_id = query.job_id.filter(|s| !s.trim().is_empty());
    let category = query.category;

    let db = state.db.clone();
    let result = tokio::task::spawn_blocking(move || {
        db.list_activity_logs(
            page,
            limit,
            &levels,
            job_id.as_deref(),
            category.as_deref(),
        )
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??;

    Ok(Json(result))
}

/// `DELETE /api/v1/logs`
pub async fn clear_logs(
    State(state): State<AppState>,
    Query(query): Query<ClearLogsQuery>,
) -> Result<Json<ClearLogsResponse>, AppError> {
    let job_id = query.job_id.filter(|s| !s.trim().is_empty());
    let db = state.db.clone();
    let deleted =
        tokio::task::spawn_blocking(move || db.clear_activity_logs(job_id.as_deref()))
            .await
            .map_err(|e| AppError::Internal(e.to_string()))??;

    Ok(Json(ClearLogsResponse { deleted }))
}

fn parse_levels(raw: Option<&str>) -> Result<Vec<String>, AppError> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Vec::new());
    };

    if raw == "all" {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    for part in raw.split(',') {
        let lvl = part.trim();
        if !matches!(lvl, "info" | "success" | "warn" | "error") {
            return Err(AppError::BadRequest(format!(
                "Invalid 'level' value '{lvl}': expected 'info', 'success', 'warn', or 'error'"
            )));
        }
        if !out.iter().any(|existing| existing == lvl) {
            out.push(lvl.to_string());
        }
    }

    Ok(out)
}
