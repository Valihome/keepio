use std::collections::{HashMap, HashSet};
use std::path::Path;

use axum::extract::{Path as AxumPath, Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::dedup::{DuplicateItemView, PaginatedDuplicateGroups};
use crate::db::quarantine::{NewQuarantineEntry, QuarantineLogItem};
use crate::error::AppError;
use crate::fs_safe::{build_quarantine_target_path, move_file_safe, normalize_path_string};
use crate::AppState;

const DRY_RUN_ACTION_PREVIEW_LIMIT: usize = 500;

#[derive(Debug, Default, Deserialize)]
pub struct ListGroupsQuery {
    pub page: Option<u64>,
    pub limit: Option<u64>,
    pub status: Option<String>,
    pub sort: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DryRunPlannedAction {
    pub group_id: i64,
    pub file_id: i64,
    pub original_path: String,
    pub planned_quarantine_path: String,
    pub file_size: i64,
    pub reason: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DryRunResponse {
    pub job_id: String,
    pub groups_affected: usize,
    pub files_to_quarantine: usize,
    pub files_to_keep: usize,
    pub reclaimable_bytes: i64,
    pub reclaimable_gb: f64,
    pub actions: Vec<DryRunPlannedAction>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ResolveGroupRequest {
    pub quarantine_file_ids: Option<Vec<i64>>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct FileMoveError {
    pub file_id: i64,
    pub path: String,
    pub error: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ResolveGroupResponse {
    pub group_id: i64,
    pub batch_id: Option<String>,
    pub files_moved: usize,
    pub total_bytes: i64,
    pub items: Vec<QuarantineLogItem>,
    pub errors: Vec<FileMoveError>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct IgnoreGroupResponse {
    pub group_id: i64,
    pub status: String,
    pub pairs_added: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ApplyAutoKeepResponse {
    pub job_id: String,
    pub batch_id: Option<String>,
    pub groups_resolved: usize,
    pub files_moved: usize,
    pub total_bytes: i64,
    pub items: Vec<QuarantineLogItem>,
    pub errors: Vec<FileMoveError>,
}

/// `GET /api/v1/jobs/{id}/groups`
pub async fn list_job_groups(
    State(state): State<AppState>,
    AxumPath(job_id): AxumPath<String>,
    Query(query): Query<ListGroupsQuery>,
) -> Result<Json<PaginatedDuplicateGroups>, AppError> {
    if let Some(ref st) = query.status {
        if !matches!(st.as_str(), "pending" | "resolved" | "ignored" | "all") {
            return Err(AppError::BadRequest(
                "Invalid 'status': expected 'pending', 'resolved', 'ignored', or 'all'".to_string(),
            ));
        }
    }
    if let Some(ref sort) = query.sort {
        if !matches!(sort.as_str(), "size_desc" | "size_asc" | "count_desc") {
            return Err(AppError::BadRequest(
                "Invalid 'sort': expected 'size_desc', 'size_asc', or 'count_desc'".to_string(),
            ));
        }
    }

    let db = state.db.clone();
    let jid = job_id.clone();
    let exists = tokio::task::spawn_blocking(move || db.get_job(&jid))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??
        .is_some();

    if !exists {
        return Err(AppError::NotFound(format!("Job '{job_id}' not found")));
    }

    let page = query.page.unwrap_or(1);
    let limit = query.limit.unwrap_or(25);
    let status = query.status;
    let sort = query.sort;

    let db = state.db.clone();
    let result = tokio::task::spawn_blocking(move || {
        db.list_duplicate_groups_paginated(
            &job_id,
            page,
            limit,
            status.as_deref(),
            sort.as_deref(),
        )
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??;

    Ok(Json(result))
}

/// `POST /api/v1/jobs/{id}/dry-run`
/// Simulates Auto-Keep on all pending duplicate groups without touching disk or DB.
pub async fn dry_run_job(
    State(state): State<AppState>,
    AxumPath(job_id): AxumPath<String>,
) -> Result<Json<DryRunResponse>, AppError> {
    let db = state.db.clone();
    let jid = job_id.clone();
    let (job, groups) = tokio::task::spawn_blocking(move || {
        let Some(job) = db.get_job(&jid)? else {
            return Ok(None);
        };
        let groups = db.list_pending_duplicate_groups(&jid)?;
        Ok::<_, rusqlite::Error>(Some((job, groups)))
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??
    .ok_or_else(|| AppError::NotFound(format!("Job '{job_id}' not found")))?;

    let quarantine_dir = Path::new(&job.quarantine_dir);
    let mut groups_affected = 0usize;
    let mut files_to_quarantine = 0usize;
    let mut files_to_keep = 0usize;
    let mut reclaimable_bytes = 0i64;
    let mut actions = Vec::new();

    for group in groups {
        let mut group_has_quarantine = false;

        for item in group.items {
            if item.recommendation == "QUARANTINE"
                && !item.is_read_only
                && item.file_status == "ok"
            {
                group_has_quarantine = true;
                files_to_quarantine += 1;
                reclaimable_bytes += item.size;

                if actions.len() < DRY_RUN_ACTION_PREVIEW_LIMIT {
                    let planned = build_quarantine_target_path(
                        quarantine_dir,
                        "<batch_id>",
                        Path::new(&item.path),
                        item.folder_path.as_deref().map(Path::new),
                    );
                    actions.push(DryRunPlannedAction {
                        group_id: group.id,
                        file_id: item.file_id,
                        original_path: item.path,
                        planned_quarantine_path: normalize_path_string(&planned),
                        file_size: item.size,
                        reason: item.reason,
                    });
                }
            } else {
                files_to_keep += 1;
            }
        }

        if group_has_quarantine {
            groups_affected += 1;
        }
    }

    let reclaimable_gb = (reclaimable_bytes as f64) / (1024.0 * 1024.0 * 1024.0);

    Ok(Json(DryRunResponse {
        job_id,
        groups_affected,
        files_to_quarantine,
        files_to_keep,
        reclaimable_bytes,
        reclaimable_gb,
        actions,
    }))
}

/// `POST /api/v1/groups/{group_id}/resolve`
pub async fn resolve_group(
    State(state): State<AppState>,
    AxumPath(group_id): AxumPath<i64>,
    body: Option<Json<ResolveGroupRequest>>,
) -> Result<Json<ResolveGroupResponse>, AppError> {
    let req = body.map(|Json(b)| b).unwrap_or_default();

    let db = state.db.clone();
    let (group, job) = tokio::task::spawn_blocking(move || {
        let Some(group) = db.get_duplicate_group(group_id)? else {
            return Ok(None);
        };
        let Some(job) = db.get_job(&group.job_id)? else {
            return Ok(None);
        };
        Ok::<_, rusqlite::Error>(Some((group, job)))
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??
    .ok_or_else(|| AppError::NotFound(format!("Duplicate group {group_id} not found")))?;

    if state.scan_manager.is_job_active(&job.id) {
        return Err(AppError::Conflict(format!(
            "Job '{}' is currently active; pause/cancel or wait for scan completion first",
            job.id
        )));
    }

    let items_by_file_id: HashMap<i64, &DuplicateItemView> =
        group.items.iter().map(|i| (i.file_id, i)).collect();

    let selected_items: Vec<DuplicateItemView> = match req.quarantine_file_ids {
        Some(ids) => {
            if ids.is_empty() {
                return Err(AppError::BadRequest(
                    "'quarantine_file_ids' must not be empty".to_string(),
                ));
            }
            let unique_ids: HashSet<i64> = ids.into_iter().collect();
            let mut chosen = Vec::with_capacity(unique_ids.len());

            for fid in &unique_ids {
                let Some(item) = items_by_file_id.get(fid) else {
                    return Err(AppError::BadRequest(format!(
                        "File {fid} does not belong to duplicate group {group_id}"
                    )));
                };
                if item.is_read_only {
                    return Err(AppError::BadRequest(format!(
                        "Cannot quarantine file '{}' because it belongs to a Read-Only folder",
                        item.path
                    )));
                }
                if item.file_status != "ok" {
                    return Err(AppError::Conflict(format!(
                        "File '{}' is not eligible for quarantine (status='{}')",
                        item.path, item.file_status
                    )));
                }
                chosen.push((*item).clone());
            }

            if chosen.len() >= group.items.len() {
                return Err(AppError::BadRequest(
                    "At least one file in the duplicate group must be kept".to_string(),
                ));
            }
            chosen
        }
        None => group
            .items
            .iter()
            .filter(|i| i.recommendation == "QUARANTINE" && !i.is_read_only && i.file_status == "ok")
            .cloned()
            .collect(),
    };

    if selected_items.is_empty() {
        return Ok(Json(ResolveGroupResponse {
            group_id,
            batch_id: None,
            files_moved: 0,
            total_bytes: 0,
            items: Vec::new(),
            errors: Vec::new(),
        }));
    }

    let batch_id = Uuid::new_v4().to_string();
    let quarantine_dir = job.quarantine_dir.clone();
    let hash_sig = group.hash_signature.clone();

    let (entries, errors) = tokio::task::spawn_blocking(move || {
        move_items_to_quarantine(
            Path::new(&quarantine_dir),
            &batch_id,
            &selected_items,
            &hash_sig,
        )
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?;

    let db_err = state.db.clone();
    for move_err in &errors {
        let fid = move_err.file_id;
        let msg = move_err.error.clone();
        let path = move_err.path.clone();
        let jid = job.id.clone();
        let db_c = db_err.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _ = db_c.mark_file_error_by_id(fid, &msg);
            let details = format!("Cale: {path}\nEroare: {msg}");
            db_c.log_activity(
                Some(&jid),
                "error",
                "quarantine",
                "Eroare la mutarea fișierului în carantină",
                Some(&details),
            );
        })
        .await;
    }

    if entries.is_empty() {
        return Ok(Json(ResolveGroupResponse {
            group_id,
            batch_id: None,
            files_moved: 0,
            total_bytes: 0,
            items: Vec::new(),
            errors,
        }));
    }

    let total_bytes: i64 = entries.iter().map(|e| e.entry.file_size).sum();
    let batch_id_for_db = entries[0].batch_id.clone();
    let collisions: Vec<(String, String, String)> = entries
        .iter()
        .filter(|e| e.entry.quarantine_path != e.desired_quarantine_path)
        .map(|e| {
            (
                e.entry.original_path.clone(),
                e.desired_quarantine_path.clone(),
                e.entry.quarantine_path.clone(),
            )
        })
        .collect();
    let new_entries: Vec<NewQuarantineEntry> = entries.into_iter().map(|e| e.entry).collect();
    let resolved_groups = if errors.is_empty() {
        vec![group_id]
    } else {
        Vec::new()
    };

    let db_rec = state.db.clone();
    let job_id_for_db = job.id.clone();
    let bid_clone = batch_id_for_db.clone();
    let err_count = errors.len();
    let logged = tokio::task::spawn_blocking(move || {
        let recorded = db_rec.record_quarantine_batch(
            &bid_clone,
            Some(&job_id_for_db),
            &new_entries,
            &resolved_groups,
        )?;
        let level = if err_count > 0 { "warn" } else { "success" };
        let short_bid = &bid_clone[..bid_clone.len().min(8)];
        let msg = format!(
            "Mutat în carantină (grup #{group_id}): {} fișier(e) ({} eliberați), lot #{short_bid}",
            recorded.len(),
            format_bytes_human(total_bytes)
        );
        let details = format!("Batch ID: {bid_clone}\nGrup: #{group_id}");
        db_rec.log_activity(Some(&job_id_for_db), level, "quarantine", &msg, Some(&details));

        for (orig, desired, actual) in collisions {
            let col_details = format!(
                "Original: {orig}\nDestinație dorită: {desired}\nSalvat ca: {actual}"
            );
            db_rec.log_activity(
                Some(&job_id_for_db),
                "warn",
                "quarantine",
                "Coliziune în carantină rezolvată fără suprascriere (_1/_2)",
                Some(&col_details),
            );
        }
        Ok::<_, rusqlite::Error>(recorded)
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??;

    Ok(Json(ResolveGroupResponse {
        group_id,
        batch_id: Some(batch_id_for_db),
        files_moved: logged.len(),
        total_bytes,
        items: logged,
        errors,
    }))
}

/// `POST /api/v1/groups/{group_id}/ignore`
pub async fn ignore_group(
    State(state): State<AppState>,
    AxumPath(group_id): AxumPath<i64>,
) -> Result<Json<IgnoreGroupResponse>, AppError> {
    let db = state.db.clone();
    let pairs_added = tokio::task::spawn_blocking(move || db.ignore_duplicate_group(group_id))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??
        .ok_or_else(|| AppError::NotFound(format!("Duplicate group {group_id} not found")))?;

    Ok(Json(IgnoreGroupResponse {
        group_id,
        status: "ignored".to_string(),
        pairs_added,
    }))
}

/// `POST /api/v1/jobs/{id}/apply-auto-keep`
/// Moves all `QUARANTINE`-recommended items across pending duplicate groups of `job_id`
/// into a single quarantine batch (enforcing Zero Overwrite and Read-Only protection).
pub async fn apply_auto_keep(
    State(state): State<AppState>,
    AxumPath(job_id): AxumPath<String>,
) -> Result<Json<ApplyAutoKeepResponse>, AppError> {
    if state.scan_manager.is_job_active(&job_id) {
        return Err(AppError::Conflict(format!(
            "Job '{job_id}' is currently active; wait for scan completion before applying Auto-Keep"
        )));
    }

    let db = state.db.clone();
    let jid = job_id.clone();
    let (job, groups) = tokio::task::spawn_blocking(move || {
        let Some(job) = db.get_job(&jid)? else {
            return Ok(None);
        };
        let groups = db.list_pending_duplicate_groups(&jid)?;
        Ok::<_, rusqlite::Error>(Some((job, groups)))
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??
    .ok_or_else(|| AppError::NotFound(format!("Job '{job_id}' not found")))?;

    let batch_id = Uuid::new_v4().to_string();
    let quarantine_dir = job.quarantine_dir.clone();

    let mut plan: Vec<(i64, String, Vec<DuplicateItemView>)> = Vec::new();
    for group in groups {
        let to_move: Vec<DuplicateItemView> = group
            .items
            .into_iter()
            .filter(|i| i.recommendation == "QUARANTINE" && !i.is_read_only && i.file_status == "ok")
            .collect();
        if !to_move.is_empty() {
            plan.push((group.id, group.hash_signature, to_move));
        }
    }

    if plan.is_empty() {
        return Ok(Json(ApplyAutoKeepResponse {
            job_id,
            batch_id: None,
            groups_resolved: 0,
            files_moved: 0,
            total_bytes: 0,
            items: Vec::new(),
            errors: Vec::new(),
        }));
    }

    let bid_for_move = batch_id.clone();
    let (all_entries, all_collisions, all_errors, resolved_group_ids) =
        tokio::task::spawn_blocking(move || {
            let mut entries = Vec::new();
            let mut collisions = Vec::new();
            let mut errors = Vec::new();
            let mut resolved_groups = Vec::new();
            let qdir = Path::new(&quarantine_dir);

            for (group_id, hash_sig, items) in plan {
                let (moved, errs) = move_items_to_quarantine(qdir, &bid_for_move, &items, &hash_sig);
                let group_ok = errs.is_empty() && !moved.is_empty();
                for m in moved {
                    if m.entry.quarantine_path != m.desired_quarantine_path {
                        collisions.push((
                            m.entry.original_path.clone(),
                            m.desired_quarantine_path,
                            m.entry.quarantine_path.clone(),
                        ));
                    }
                    entries.push(m.entry);
                }
                errors.extend(errs);
                if group_ok {
                    resolved_groups.push(group_id);
                }
            }

            (entries, collisions, errors, resolved_groups)
        })
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;

    for move_err in &all_errors {
        let fid = move_err.file_id;
        let msg = move_err.error.clone();
        let path = move_err.path.clone();
        let jid = job_id.clone();
        let db_c = state.db.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _ = db_c.mark_file_error_by_id(fid, &msg);
            let details = format!("Cale: {path}\nEroare: {msg}");
            db_c.log_activity(
                Some(&jid),
                "error",
                "quarantine",
                "Eroare la mutarea fișierului în carantină (Auto-Keep)",
                Some(&details),
            );
        })
        .await;
    }

    if all_entries.is_empty() {
        return Ok(Json(ApplyAutoKeepResponse {
            job_id,
            batch_id: None,
            groups_resolved: 0,
            files_moved: 0,
            total_bytes: 0,
            items: Vec::new(),
            errors: all_errors,
        }));
    }

    let total_bytes: i64 = all_entries.iter().map(|e| e.file_size).sum();
    let groups_resolved = resolved_group_ids.len();

    let db_rec = state.db.clone();
    let bid_db = batch_id.clone();
    let jid_db = job_id.clone();
    let err_count = all_errors.len();
    let logged = tokio::task::spawn_blocking(move || {
        let recorded = db_rec.record_quarantine_batch(
            &bid_db,
            Some(&jid_db),
            &all_entries,
            &resolved_group_ids,
        )?;
        let level = if err_count > 0 { "warn" } else { "success" };
        let short_bid = &bid_db[..bid_db.len().min(8)];
        let msg = format!(
            "Auto-Keep aplicat: {} fișier(e) mutate în carantină ({} eliberați), lot #{short_bid}",
            recorded.len(),
            format_bytes_human(total_bytes)
        );
        let details = format!(
            "Batch ID: {bid_db}\nGrupuri rezolvate: {groups_resolved}\nFișiere mutate: {}",
            recorded.len()
        );
        db_rec.log_activity(Some(&jid_db), level, "quarantine", &msg, Some(&details));

        for (orig, desired, actual) in all_collisions {
            let col_details = format!(
                "Original: {orig}\nDestinație dorită: {desired}\nSalvat ca: {actual}"
            );
            db_rec.log_activity(
                Some(&jid_db),
                "warn",
                "quarantine",
                "Coliziune în carantină rezolvată fără suprascriere (_1/_2)",
                Some(&col_details),
            );
        }
        Ok::<_, rusqlite::Error>(recorded)
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??;

    Ok(Json(ApplyAutoKeepResponse {
        job_id,
        batch_id: Some(batch_id),
        groups_resolved,
        files_moved: logged.len(),
        total_bytes,
        items: logged,
        errors: all_errors,
    }))
}

struct MovedRecord {
    batch_id: String,
    desired_quarantine_path: String,
    entry: NewQuarantineEntry,
}

fn format_bytes_human(bytes: i64) -> String {
    if bytes <= 0 {
        return "0 B".to_string();
    }
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if idx <= 1 {
        format!("{:.0} {}", val, UNITS[idx])
    } else {
        format!("{:.2} {}", val, UNITS[idx])
    }
}

fn move_items_to_quarantine(
    quarantine_dir: &Path,
    batch_id: &str,
    items: &[DuplicateItemView],
    fallback_hash: &str,
) -> (Vec<MovedRecord>, Vec<FileMoveError>) {
    let mut moved = Vec::new();
    let mut errors = Vec::new();

    for item in items {
        let src = Path::new(&item.path);
        let desired_dest = build_quarantine_target_path(
            quarantine_dir,
            batch_id,
            src,
            item.folder_path.as_deref().map(Path::new),
        );
        let desired_str = normalize_path_string(&desired_dest);
        let full_hash = item
            .full_hash
            .as_deref()
            .filter(|h| !h.is_empty())
            .unwrap_or(fallback_hash);

        match move_file_safe(src, &desired_dest, Some(full_hash)) {
            Ok(actual_dest) => {
                moved.push(MovedRecord {
                    batch_id: batch_id.to_string(),
                    desired_quarantine_path: desired_str,
                    entry: NewQuarantineEntry {
                        file_id: Some(item.file_id),
                        original_path: item.path.clone(),
                        quarantine_path: normalize_path_string(&actual_dest),
                        file_size: item.size,
                        full_hash: full_hash.to_string(),
                        reason: item.reason.clone(),
                    },
                });
            }
            Err(err) => {
                tracing::warn!(
                    path = %item.path,
                    error = %err,
                    "Failed to move duplicate file into quarantine"
                );
                errors.push(FileMoveError {
                    file_id: item.file_id,
                    path: item.path.clone(),
                    error: err.to_string(),
                });
            }
        }
    }

    (moved, errors)
}
