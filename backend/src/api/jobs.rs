use std::collections::HashSet;
use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::Json;
use futures_util::stream::{self, Stream, StreamExt};
use serde::{Deserialize, Serialize};
use tokio_stream::wrappers::BroadcastStream;

use crate::db::jobs::{
    normalize_extension_list, normalize_schedule_cron, CreateJobInput, Job, JobFolderInput,
    UpdateJobInput,
};
use crate::error::AppError;
use crate::scanner::ScanEvent;
use crate::AppState;

#[derive(Debug, Serialize, Deserialize)]
pub struct JobListResponse {
    pub jobs: Vec<Job>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DeleteJobResponse {
    pub deleted: bool,
    pub id: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct JobActionResponse {
    pub job_id: String,
    pub status: String,
}

/// `GET /api/v1/jobs`
pub async fn list_jobs(State(state): State<AppState>) -> Result<Json<JobListResponse>, AppError> {
    let db = state.db.clone();
    let jobs = tokio::task::spawn_blocking(move || db.list_jobs())
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;

    Ok(Json(JobListResponse { jobs }))
}

/// `GET /api/v1/jobs/{id}`
pub async fn get_job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Job>, AppError> {
    let db = state.db.clone();
    let job_id = id.clone();
    let job = tokio::task::spawn_blocking(move || db.get_job(&job_id))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??
        .ok_or_else(|| AppError::NotFound(format!("Job '{id}' not found")))?;

    Ok(Json(job))
}

/// `POST /api/v1/jobs`
pub async fn create_job(
    State(state): State<AppState>,
    Json(input): Json<CreateJobInput>,
) -> Result<(StatusCode, Json<Job>), AppError> {
    validate_create_job(&input)?;

    let db = state.db.clone();
    let created = tokio::task::spawn_blocking(move || db.create_job(&input))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;

    Ok((StatusCode::CREATED, Json(created)))
}

/// `PATCH /api/v1/jobs/{id}` and `PUT /api/v1/jobs/{id}`
pub async fn patch_job(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<UpdateJobInput>,
) -> Result<Json<Job>, AppError> {
    validate_update_job(&input)?;

    if state.scan_manager.is_job_active(&id) {
        return Err(AppError::Conflict(format!(
            "Job '{id}' cannot be modified while running or paused"
        )));
    }

    let db = state.db.clone();
    let job_id = id.clone();
    let updated = tokio::task::spawn_blocking(move || db.update_job(&job_id, &input))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??
        .ok_or_else(|| AppError::NotFound(format!("Job '{id}' not found")))?;

    Ok(Json(updated))
}

/// `DELETE /api/v1/jobs/{id}`
pub async fn delete_job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DeleteJobResponse>, AppError> {
    if state.scan_manager.is_job_active(&id) {
        return Err(AppError::Conflict(format!(
            "Job '{id}' cannot be deleted while running or paused; cancel it first"
        )));
    }

    let db = state.db.clone();
    let job_id = id.clone();
    let deleted = tokio::task::spawn_blocking(move || db.delete_job(&job_id))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;

    if !deleted {
        return Err(AppError::NotFound(format!("Job '{id}' not found")));
    }

    Ok(Json(DeleteJobResponse { deleted: true, id }))
}

/// `POST /api/v1/jobs/{id}/start`
pub async fn start_job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<JobActionResponse>), AppError> {
    let db = state.db.clone();
    let job_id = id.clone();
    let job = tokio::task::spawn_blocking(move || db.get_job(&job_id))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??
        .ok_or_else(|| AppError::NotFound(format!("Job '{id}' not found")))?;

    if job.folders.is_empty() {
        return Err(AppError::BadRequest(
            "Cannot start a job with no configured folders".to_string(),
        ));
    }

    state
        .scan_manager
        .start_job(state.db.clone(), job, state.cpu_cores)
        .await?;

    Ok((
        StatusCode::ACCEPTED,
        Json(JobActionResponse {
            job_id: id,
            status: "running".to_string(),
        }),
    ))
}

/// `POST /api/v1/jobs/{id}/pause`
pub async fn pause_job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<JobActionResponse>, AppError> {
    if !state.scan_manager.is_job_active(&id) {
        ensure_job_exists(&state, &id).await?;
    }
    state.scan_manager.pause_job(&state.db, &id).await?;

    Ok(Json(JobActionResponse {
        job_id: id,
        status: "paused".to_string(),
    }))
}

/// `POST /api/v1/jobs/{id}/resume`
pub async fn resume_job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<JobActionResponse>, AppError> {
    if !state.scan_manager.is_job_active(&id) {
        ensure_job_exists(&state, &id).await?;
    }
    state.scan_manager.resume_job(&state.db, &id).await?;

    Ok(Json(JobActionResponse {
        job_id: id,
        status: "running".to_string(),
    }))
}

/// `POST /api/v1/jobs/{id}/cancel`
///
/// Signals lock-free cancellation immediately without waiting on SQLite or the current
/// file I/O operation, returning `200 OK` with `{"job_id": ..., "status": "stopping"}`.
pub async fn cancel_job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<JobActionResponse>, AppError> {
    // Fast path: active scan found in lock-free in-memory registry -> flip AtomicBool
    // and return immediately with zero SQLite blocking.
    if state.scan_manager.request_cancel(&id) {
        return Ok(Json(JobActionResponse {
            job_id: id,
            status: "stopping".to_string(),
        }));
    }

    // Slow path: scan is not active in memory. Check SQLite to distinguish 404,
    // stale running/paused rows from a prior restart, or an already-finished scan.
    let job = ensure_job_exists(&state, &id).await?;
    if matches!(job.status.as_str(), "running" | "paused") {
        let db = state.db.clone();
        let jid = id.clone();
        tokio::task::spawn_blocking(move || db.set_job_status(&jid, "cancelled", false))
            .await
            .map_err(|e| AppError::Internal(e.to_string()))??;

        return Ok(Json(JobActionResponse {
            job_id: id,
            status: "cancelled".to_string(),
        }));
    }

    Err(AppError::Conflict(format!(
        "Job '{id}' is already '{}' and not currently active",
        job.status
    )))
}

/// `GET /api/v1/jobs/{id}/events` (SSE stream)
pub async fn job_events(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, AppError> {
    let job = ensure_job_exists(&state, &id).await?;
    let (latest, rx) = state.scan_manager.subscribe(&id);

    let initial_event = latest.unwrap_or_else(|| ScanEvent::snapshot_from_job(&job));
    let initial_stream = stream::once(async move { Ok::<Event, Infallible>(to_sse_event(&initial_event)) });

    let live_stream = BroadcastStream::new(rx).filter_map(|msg| async move {
        match msg {
            Ok(evt) => Some(Ok::<Event, Infallible>(to_sse_event(&evt))),
            Err(_) => None,
        }
    });

    let combined = initial_stream.chain(live_stream);

    Ok(Sse::new(combined).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    ))
}

fn to_sse_event(evt: &ScanEvent) -> Event {
    let payload = serde_json::to_string(evt).unwrap_or_else(|_| "{}".to_string());
    Event::default().event("scan_progress").data(payload)
}

async fn ensure_job_exists(state: &AppState, id: &str) -> Result<Job, AppError> {
    let db = state.db.clone();
    let job_id = id.to_string();
    tokio::task::spawn_blocking(move || db.get_job(&job_id))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??
        .ok_or_else(|| AppError::NotFound(format!("Job '{id}' not found")))
}

fn validate_create_job(input: &CreateJobInput) -> Result<(), AppError> {
    if input.name.trim().is_empty() {
        return Err(AppError::BadRequest("Job 'name' must not be empty".to_string()));
    }
    if input.quarantine_dir.trim().is_empty() {
        return Err(AppError::BadRequest(
            "Job 'quarantine_dir' must not be empty".to_string(),
        ));
    }
    if let Some(ref profile) = input.throttle_profile {
        validate_throttle_profile(profile)?;
    }
    if let Some(ref mode) = input.scan_mode {
        validate_scan_mode(mode)?;
    }
    normalize_extension_list(input.include_extensions.as_deref()).map_err(AppError::BadRequest)?;
    normalize_extension_list(input.exclude_extensions.as_deref()).map_err(AppError::BadRequest)?;
    if let Some(min_size) = input.min_file_size_bytes {
        validate_min_file_size(min_size)?;
    }
    normalize_schedule_cron(input.schedule_cron.as_deref()).map_err(AppError::BadRequest)?;
    if let Some(hour) = input.schedule_hour {
        validate_schedule_hour(hour)?;
    }
    validate_folders(&input.folders)?;
    Ok(())
}

fn validate_update_job(input: &UpdateJobInput) -> Result<(), AppError> {
    if let Some(ref name) = input.name {
        if name.trim().is_empty() {
            return Err(AppError::BadRequest("Job 'name' must not be empty".to_string()));
        }
    }
    if let Some(ref qdir) = input.quarantine_dir {
        if qdir.trim().is_empty() {
            return Err(AppError::BadRequest(
                "Job 'quarantine_dir' must not be empty".to_string(),
            ));
        }
    }
    if let Some(ref profile) = input.throttle_profile {
        validate_throttle_profile(profile)?;
    }
    if let Some(ref mode) = input.scan_mode {
        validate_scan_mode(mode)?;
    }
    if let Some(ref raw_inc) = input.include_extensions {
        normalize_extension_list(raw_inc.as_deref()).map_err(AppError::BadRequest)?;
    }
    if let Some(ref raw_exc) = input.exclude_extensions {
        normalize_extension_list(raw_exc.as_deref()).map_err(AppError::BadRequest)?;
    }
    if let Some(min_size) = input.min_file_size_bytes {
        validate_min_file_size(min_size)?;
    }
    if let Some(ref raw_cron) = input.schedule_cron {
        normalize_schedule_cron(raw_cron.as_deref()).map_err(AppError::BadRequest)?;
    }
    if let Some(hour) = input.schedule_hour {
        validate_schedule_hour(hour)?;
    }
    if let Some(ref folders) = input.folders {
        validate_folders(folders)?;
    }
    Ok(())
}

fn validate_min_file_size(min_size: i64) -> Result<(), AppError> {
    if min_size < 0 {
        return Err(AppError::BadRequest(
            "Invalid 'min_file_size_bytes': must be 0 or greater".to_string(),
        ));
    }
    Ok(())
}

fn validate_schedule_hour(hour: i64) -> Result<(), AppError> {
    if !(0..=23).contains(&hour) {
        return Err(AppError::BadRequest(
            "Invalid 'schedule_hour': must be between 0 and 23".to_string(),
        ));
    }
    Ok(())
}

fn validate_throttle_profile(profile: &str) -> Result<(), AppError> {
    if !matches!(profile, "silent" | "balanced" | "turbo") {
        return Err(AppError::BadRequest(
            "Invalid 'throttle_profile': supported values are 'silent', 'balanced', and 'turbo'"
                .to_string(),
        ));
    }
    Ok(())
}

fn validate_scan_mode(mode: &str) -> Result<(), AppError> {
    if !matches!(mode, "exact" | "media") {
        return Err(AppError::BadRequest(
            "Invalid 'scan_mode': supported values are 'exact' and 'media'".to_string(),
        ));
    }
    Ok(())
}

fn validate_folders(folders: &[JobFolderInput]) -> Result<(), AppError> {
    if folders.is_empty() {
        return Err(AppError::BadRequest(
            "Job must include at least one folder".to_string(),
        ));
    }

    let mut seen = HashSet::new();
    for folder in folders {
        let trimmed = folder.path.trim();
        if trimmed.is_empty() {
            return Err(AppError::BadRequest(
                "Folder 'path' must not be empty".to_string(),
            ));
        }
        if !seen.insert(trimmed.to_string()) {
            return Err(AppError::BadRequest(format!(
                "Duplicate folder path in job: '{trimmed}'"
            )));
        }
    }
    Ok(())
}
