use std::path::Path;

use axum::extract::{Path as AxumPath, Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::db::quarantine::{QuarantineBatchDetail, QuarantineBatchSummary, QuarantineLogItem};
use crate::error::AppError;
use crate::fs_safe::{move_file_safe, normalize_path_string};
use crate::AppState;

#[derive(Debug, Default, Deserialize)]
pub struct BatchItemsQuery {
    pub page: Option<u64>,
    pub limit: Option<u64>,
    pub status: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct QuarantineBatchListResponse {
    pub batches: Vec<QuarantineBatchSummary>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RestoreItemError {
    pub log_id: i64,
    pub quarantine_path: String,
    pub original_path: String,
    pub error: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RestoreBatchResponse {
    pub batch_id: String,
    pub restored_count: usize,
    pub items: Vec<QuarantineLogItem>,
    pub errors: Vec<RestoreItemError>,
}

/// `GET /api/v1/quarantine/batches`
pub async fn list_batches(
    State(state): State<AppState>,
) -> Result<Json<QuarantineBatchListResponse>, AppError> {
    let db = state.db.clone();
    let batches = tokio::task::spawn_blocking(move || db.list_quarantine_batches())
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;

    Ok(Json(QuarantineBatchListResponse { batches }))
}

/// `GET /api/v1/quarantine/batches/{batch_id}`
pub async fn get_batch_detail(
    State(state): State<AppState>,
    AxumPath(batch_id): AxumPath<String>,
    Query(query): Query<BatchItemsQuery>,
) -> Result<Json<QuarantineBatchDetail>, AppError> {
    if let Some(ref st) = query.status {
        if !matches!(st.as_str(), "quarantined" | "restored" | "purged" | "all") {
            return Err(AppError::BadRequest(
                "Invalid 'status': expected 'quarantined', 'restored', 'purged', or 'all'"
                    .to_string(),
            ));
        }
    }

    let page = query.page.unwrap_or(1);
    let limit = query.limit.unwrap_or(25);
    let status = query.status;

    let db = state.db.clone();
    let bid = batch_id.clone();
    let detail = tokio::task::spawn_blocking(move || {
        db.get_quarantine_batch_detail(&bid, page, limit, status.as_deref())
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??
    .ok_or_else(|| AppError::NotFound(format!("Quarantine batch '{batch_id}' not found")))?;

    Ok(Json(detail))
}

/// `POST /api/v1/quarantine/batches/{batch_id}/restore` (Undo 1-Click)
pub async fn restore_batch(
    State(state): State<AppState>,
    AxumPath(batch_id): AxumPath<String>,
) -> Result<Json<RestoreBatchResponse>, AppError> {
    let db = state.db.clone();
    let bid = batch_id.clone();
    let (batch_job_id, items_to_restore) = tokio::task::spawn_blocking(move || {
        let Some(items) = db.list_quarantined_items_in_batch(&bid)? else {
            return Ok(None);
        };
        let job_id = db
            .get_quarantine_batch_detail(&bid, 1, 1, Some("all"))?
            .and_then(|d| d.batch.job_id);
        Ok::<_, rusqlite::Error>(Some((job_id, items)))
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??
    .ok_or_else(|| AppError::NotFound(format!("Quarantine batch '{batch_id}' not found")))?;

    let mut restored_items = Vec::new();
    let mut errors = Vec::new();

    for item in items_to_restore {
        let q_path = item.quarantine_path.clone();
        let orig_path = item.original_path.clone();
        let full_hash = item.full_hash.clone();

        let move_res = tokio::task::spawn_blocking(move || {
            move_file_safe(Path::new(&q_path), Path::new(&orig_path), Some(&full_hash))
        })
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;

        match move_res {
            Ok(actual_restored_path) => {
                let restored_str = normalize_path_string(&actual_restored_path);
                let had_collision = restored_str != item.original_path;
                let orig_for_log = item.original_path.clone();
                let restored_for_log = restored_str.clone();
                let jid_for_log = batch_job_id.clone();
                let db_c = state.db.clone();
                let log_id = item.id;
                let updated = tokio::task::spawn_blocking(move || {
                    let rec = db_c.mark_quarantine_item_restored(log_id, &restored_str)?;
                    if had_collision {
                        let details = format!(
                            "Cale originală: {orig_for_log}\nRestaurat ca: {restored_for_log}"
                        );
                        db_c.log_activity(
                            jid_for_log.as_deref(),
                            "warn",
                            "restore",
                            "Coliziune la restaurare rezolvată fără suprascriere (_1/_2)",
                            Some(&details),
                        );
                    }
                    Ok::<_, rusqlite::Error>(rec)
                })
                .await
                .map_err(|e| AppError::Internal(e.to_string()))??;
                restored_items.push(updated);
            }
            Err(err) => {
                let err_str = err.to_string();
                tracing::warn!(
                    log_id = item.id,
                    quarantine_path = %item.quarantine_path,
                    original_path = %item.original_path,
                    error = %err_str,
                    "Failed to restore quarantined file"
                );
                let db_err = state.db.clone();
                let jid_err = batch_job_id.clone();
                let q_for_log = item.quarantine_path.clone();
                let o_for_log = item.original_path.clone();
                let e_for_log = err_str.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let details = format!(
                        "Carantină: {q_for_log}\nDestinație: {o_for_log}\nEroare: {e_for_log}"
                    );
                    db_err.log_activity(
                        jid_err.as_deref(),
                        "error",
                        "restore",
                        "Eroare la restaurarea fișierului din carantină",
                        Some(&details),
                    );
                })
                .await;

                errors.push(RestoreItemError {
                    log_id: item.id,
                    quarantine_path: item.quarantine_path,
                    original_path: item.original_path,
                    error: err_str,
                });
            }
        }
    }

    let restored_count = restored_items.len();
    let err_count = errors.len();
    let db_summary = state.db.clone();
    let bid_summary = batch_id.clone();
    let jid_summary = batch_job_id;
    let _ = tokio::task::spawn_blocking(move || {
        let level = if err_count > 0 { "warn" } else { "success" };
        let short_bid = &bid_summary[..bid_summary.len().min(8)];
        let msg = format!(
            "Restaurare 1-Click pe lotul #{short_bid}: {restored_count} fișier(e) restaurate"
        );
        let details = format!("Batch ID: {bid_summary}\nRestaurate: {restored_count}\nErori: {err_count}");
        db_summary.log_activity(
            jid_summary.as_deref(),
            level,
            "restore",
            &msg,
            Some(&details),
        );
    })
    .await;

    Ok(Json(RestoreBatchResponse {
        batch_id,
        restored_count,
        items: restored_items,
        errors,
    }))
}

/// `POST /api/v1/quarantine/items/{log_id}/restore`
pub async fn restore_item(
    State(state): State<AppState>,
    AxumPath(log_id): AxumPath<i64>,
) -> Result<Json<QuarantineLogItem>, AppError> {
    let db = state.db.clone();
    let (item, batch_job_id) = tokio::task::spawn_blocking(move || {
        let Some(item) = db.get_quarantine_log_item(log_id)? else {
            return Ok(None);
        };
        let job_id = db
            .get_quarantine_batch_detail(&item.batch_id, 1, 1, Some("all"))?
            .and_then(|d| d.batch.job_id);
        Ok::<_, rusqlite::Error>(Some((item, job_id)))
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??
    .ok_or_else(|| AppError::NotFound(format!("Quarantine log item {log_id} not found")))?;

    if item.status != "quarantined" {
        return Err(AppError::Conflict(format!(
            "Quarantine item {log_id} cannot be restored because its status is '{}'",
            item.status
        )));
    }

    let q_path = item.quarantine_path.clone();
    let orig_path = item.original_path.clone();
    let full_hash = item.full_hash.clone();

    let actual_restored = tokio::task::spawn_blocking(move || {
        move_file_safe(Path::new(&q_path), Path::new(&orig_path), Some(&full_hash))
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??;

    let restored_str = normalize_path_string(&actual_restored);
    let had_collision = restored_str != item.original_path;
    let orig_for_log = item.original_path.clone();
    let restored_for_log = restored_str.clone();
    let batch_id_for_log = item.batch_id.clone();
    let db_c = state.db.clone();
    let updated = tokio::task::spawn_blocking(move || {
        let rec = db_c.mark_quarantine_item_restored(log_id, &restored_str)?;
        let details = format!(
            "Batch ID: {batch_id_for_log}\nOriginal: {orig_for_log}\nRestaurat la: {restored_for_log}"
        );
        db_c.log_activity(
            batch_job_id.as_deref(),
            "success",
            "restore",
            "Fișier restaurat din carantină (Undo 1-Click)",
            Some(&details),
        );
        if had_collision {
            db_c.log_activity(
                batch_job_id.as_deref(),
                "warn",
                "restore",
                "Coliziune la restaurare rezolvată fără suprascriere (_1/_2)",
                Some(&details),
            );
        }
        Ok::<_, rusqlite::Error>(rec)
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??;

    Ok(Json(updated))
}
