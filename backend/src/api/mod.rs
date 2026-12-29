pub mod files;
pub mod fs_browse;
pub mod groups;
pub mod health;
pub mod jobs;
pub mod logs;
pub mod quarantine;
pub mod settings;

use axum::routing::{get, post};
use axum::Router;

use crate::error::AppError;
use crate::AppState;

/// Creates the `/api/v1` sub-router.
pub fn router() -> Router<AppState> {
    Router::new()
        // System, Filesystem Browse, Logs & Settings
        .route("/health", get(health::get_health))
        .route("/fs/browse", get(fs_browse::browse_fs))
        .route("/logs", get(logs::list_logs).delete(logs::clear_logs))
        .route(
            "/settings",
            get(settings::get_settings).patch(settings::patch_settings),
        )
        // Jobs & Scan Control
        .route("/jobs", get(jobs::list_jobs).post(jobs::create_job))
        .route(
            "/jobs/{id}",
            get(jobs::get_job)
                .patch(jobs::patch_job)
                .put(jobs::patch_job)
                .delete(jobs::delete_job),
        )
        .route("/jobs/{id}/start", post(jobs::start_job))
        .route("/jobs/{id}/pause", post(jobs::pause_job))
        .route("/jobs/{id}/resume", post(jobs::resume_job))
        .route("/jobs/{id}/cancel", post(jobs::cancel_job))
        .route("/jobs/{id}/events", get(jobs::job_events))
        // Duplicate Review, Dry-Run & Auto-Keep Execution
        .route("/files/{id}/thumbnail", get(files::get_file_thumbnail))
        .route("/jobs/{id}/groups", get(groups::list_job_groups))
        .route("/jobs/{id}/dry-run", post(groups::dry_run_job))
        .route("/jobs/{id}/apply-auto-keep", post(groups::apply_auto_keep))
        .route("/groups/{group_id}/resolve", post(groups::resolve_group))
        .route("/groups/{group_id}/ignore", post(groups::ignore_group))
        // Quarantine & 1-Click Restore
        .route("/quarantine/batches", get(quarantine::list_batches))
        .route(
            "/quarantine/batches/{batch_id}",
            get(quarantine::get_batch_detail),
        )
        .route(
            "/quarantine/batches/{batch_id}/restore",
            post(quarantine::restore_batch),
        )
        .route(
            "/quarantine/items/{log_id}/restore",
            post(quarantine::restore_item),
        )
        .fallback(|| async { AppError::NotFound("API endpoint not found".to_string()) })
}
