use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, watch, Semaphore};
use tokio::task::JoinSet;
use walkdir::WalkDir;

use crate::db::dedup::{
    canonical_pair, CandidateFile, FileUpsertOutcome, NewDuplicateGroup, NewDuplicateItem,
};
use crate::db::jobs::{parse_normalized_extensions, Job};
use crate::db::{unix_timestamp_secs, Database};
use crate::error::AppError;
use crate::fs_safe::{
    comparable_path, compute_full_sha256, compute_partial_hash, is_excluded_os_name,
    normalize_path_string,
};

#[derive(Debug, Clone)]
pub enum ScanTrigger {
    Manual,
    Scheduler {
        schedule_cron: String,
        schedule_hour: u8,
        scheduled_at_iso: String,
    },
}

/// Per-job file filters evaluated during Stage 1 (Walkdir) before database indexing or hashing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileFilter {
    pub include_extensions: Vec<String>,
    pub exclude_extensions: Vec<String>,
    pub min_file_size_bytes: i64,
}

impl FileFilter {
    pub fn from_job(job: &Job) -> Self {
        Self::new(
            job.include_extensions.as_deref(),
            job.exclude_extensions.as_deref(),
            job.min_file_size_bytes,
        )
    }

    pub fn new(
        include_extensions: Option<&str>,
        exclude_extensions: Option<&str>,
        min_file_size_bytes: i64,
    ) -> Self {
        Self {
            include_extensions: parse_normalized_extensions(include_extensions),
            exclude_extensions: parse_normalized_extensions(exclude_extensions),
            min_file_size_bytes: min_file_size_bytes.max(0),
        }
    }

    /// Returns `true` if `path` passes both `include_extensions` and `exclude_extensions`
    /// (case-insensitive; exclude takes precedence over include).
    pub fn matches_path(&self, path: &Path) -> bool {
        if !self.include_extensions.is_empty()
            && !self
                .include_extensions
                .iter()
                .any(|rule| path_matches_extension_rule(path, rule))
        {
            return false;
        }

        if self
            .exclude_extensions
            .iter()
            .any(|rule| path_matches_extension_rule(path, rule))
        {
            return false;
        }

        true
    }

    /// Returns `true` if `size` meets `min_file_size_bytes`.
    pub fn matches_size(&self, size: i64) -> bool {
        self.min_file_size_bytes <= 0 || size >= self.min_file_size_bytes
    }

    /// Returns `true` if a file with `path` and `size` should be indexed and hashed.
    pub fn matches_file(&self, path: &Path, size: i64) -> bool {
        self.matches_path(path) && self.matches_size(size)
    }
}

fn path_matches_extension_rule(path: &Path, normalized_rule: &str) -> bool {
    if normalized_rule.is_empty() {
        return false;
    }

    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if ext.eq_ignore_ascii_case(normalized_rule) {
            return true;
        }
    }

    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        let name_lower = name.to_ascii_lowercase();
        // Match dotfiles such as `.DS_Store` against `ds_store`.
        if name_lower.starts_with('.') && name_lower.trim_start_matches('.') == normalized_rule {
            return true;
        }
        // Match compound names / extensions such as `thumbs.db` or `tar.gz`.
        if normalized_rule.contains('.')
            && (name_lower == normalized_rule
                || name_lower.ends_with(&format!(".{normalized_rule}")))
        {
            return true;
        }
    }

    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlState {
    Running,
    Paused,
    Cancelled,
}

#[derive(Debug, Clone, Copy)]
pub struct ThrottleConfig {
    pub concurrency: usize,
    pub io_pause: Duration,
}

impl ThrottleConfig {
    /// Maps Keepio throttle profiles to Zero-Freeze worker limits:
    /// - `silent`: 1 worker + short I/O pause
    /// - `balanced`: 2 workers
    /// - `turbo`: available CPU cores
    pub fn from_profile(profile: &str, cpu_cores: usize) -> Self {
        match profile {
            "balanced" => Self {
                concurrency: 2,
                io_pause: Duration::ZERO,
            },
            "turbo" => Self {
                concurrency: cpu_cores.max(1),
                io_pause: Duration::ZERO,
            },
            _ => Self {
                concurrency: 1,
                io_pause: Duration::from_millis(5),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanEvent {
    pub job_id: String,
    pub status: String,
    pub stage: String,
    pub files_scanned: u64,
    pub files_unchanged: u64,
    pub files_processed: u64,
    pub files_total: u64,
    pub errors_skipped: u64,
    pub groups_found: u64,
    pub message: Option<String>,
    pub timestamp: i64,
}

impl ScanEvent {
    pub fn snapshot_from_job(job: &Job) -> Self {
        Self {
            job_id: job.id.clone(),
            status: job.status.clone(),
            stage: job.status.clone(),
            files_scanned: 0,
            files_unchanged: 0,
            files_processed: 0,
            files_total: 0,
            errors_skipped: 0,
            groups_found: 0,
            message: None,
            timestamp: unix_timestamp_secs(),
        }
    }
}

struct JobControl {
    tx: watch::Sender<ControlState>,
}

impl JobControl {
    fn new() -> (Self, watch::Receiver<ControlState>) {
        let (tx, rx) = watch::channel(ControlState::Running);
        (Self { tx }, rx)
    }

    fn current_state(&self) -> ControlState {
        *self.tx.borrow()
    }

    fn set_state(&self, state: ControlState) {
        let _ = self.tx.send(state);
    }
}

async fn wait_if_paused_or_cancelled(rx: &mut watch::Receiver<ControlState>) -> bool {
    loop {
        let current = *rx.borrow();
        match current {
            ControlState::Running => return true,
            ControlState::Cancelled => return false,
            ControlState::Paused => {
                if rx.changed().await.is_err() {
                    return false;
                }
            }
        }
    }
}

/// Manages active asynchronous scan jobs, pause/resume/cancel coordination,
/// and live SSE progress broadcasts per job.
#[derive(Clone, Default)]
pub struct ScanManager {
    inner: Arc<ScanManagerInner>,
}

#[derive(Default)]
struct ScanManagerInner {
    active_jobs: Mutex<HashMap<String, Arc<JobControl>>>,
    channels: Mutex<HashMap<String, broadcast::Sender<ScanEvent>>>,
    latest_events: Mutex<HashMap<String, ScanEvent>>,
}

impl ScanManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_job_active(&self, job_id: &str) -> bool {
        self.inner
            .active_jobs
            .lock()
            .expect("active_jobs mutex poisoned")
            .contains_key(job_id)
    }

    pub fn subscribe(&self, job_id: &str) -> (Option<ScanEvent>, broadcast::Receiver<ScanEvent>) {
        let latest = self
            .inner
            .latest_events
            .lock()
            .expect("latest_events mutex poisoned")
            .get(job_id)
            .cloned();

        let rx = {
            let mut channels = self
                .inner
                .channels
                .lock()
                .expect("channels mutex poisoned");
            let sender = channels
                .entry(job_id.to_string())
                .or_insert_with(|| broadcast::channel(256).0);
            sender.subscribe()
        };

        (latest, rx)
    }

    fn emit(&self, event: ScanEvent) {
        let job_id = event.job_id.clone();
        {
            let mut latest = self
                .inner
                .latest_events
                .lock()
                .expect("latest_events mutex poisoned");
            latest.insert(job_id.clone(), event.clone());
        }

        let sender = {
            let mut channels = self
                .inner
                .channels
                .lock()
                .expect("channels mutex poisoned");
            channels
                .entry(job_id)
                .or_insert_with(|| broadcast::channel(256).0)
                .clone()
        };

        let _ = sender.send(event);
    }

    /// Starts an asynchronous incremental scan for `job` triggered manually by the user.
    pub async fn start_job(
        &self,
        db: Database,
        job: Job,
        cpu_cores: usize,
    ) -> Result<(), AppError> {
        self.start_job_with_trigger(db, job, cpu_cores, ScanTrigger::Manual)
            .await
    }

    /// Starts an asynchronous incremental scan for `job` triggered by the background scheduler.
    pub async fn start_scheduled_job(
        &self,
        db: Database,
        job: Job,
        cpu_cores: usize,
        scheduled_at_iso: String,
    ) -> Result<(), AppError> {
        let schedule_cron = job
            .schedule_cron
            .clone()
            .unwrap_or_else(|| "scheduled".to_string());
        let schedule_hour = job.schedule_hour;
        self.start_job_with_trigger(
            db,
            job,
            cpu_cores,
            ScanTrigger::Scheduler {
                schedule_cron,
                schedule_hour,
                scheduled_at_iso,
            },
        )
        .await
    }

    async fn start_job_with_trigger(
        &self,
        db: Database,
        job: Job,
        cpu_cores: usize,
        trigger: ScanTrigger,
    ) -> Result<(), AppError> {
        let job_id = job.id.clone();
        let (control, control_rx) = JobControl::new();
        let control = Arc::new(control);

        {
            let mut active = self
                .inner
                .active_jobs
                .lock()
                .expect("active_jobs mutex poisoned");
            if active.contains_key(&job_id) {
                return Err(AppError::Conflict(format!(
                    "Job '{job_id}' is already running or paused"
                )));
            }
            active.insert(job_id.clone(), control);
        }

        let db_for_status = db.clone();
        let id_for_status = job_id.clone();
        let scheduled_at_for_db = match &trigger {
            ScanTrigger::Scheduler {
                scheduled_at_iso, ..
            } => Some(scheduled_at_iso.clone()),
            ScanTrigger::Manual => None,
        };
        if let Err(err) = tokio::task::spawn_blocking(move || -> Result<(), rusqlite::Error> {
            db_for_status.set_job_status(&id_for_status, "running", true)?;
            if let Some(ref iso) = scheduled_at_for_db {
                db_for_status.set_job_last_scheduled_run_at(&id_for_status, iso)?;
            }
            Ok(())
        })
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
        {
            self.remove_active(&job_id);
            return Err(AppError::Database(err));
        }

        let manager = self.clone();
        let throttle = ThrottleConfig::from_profile(&job.throttle_profile, cpu_cores);

        {
            let db_log = db.clone();
            let jid = job.id.clone();
            let jname = job.name.clone();
            let profile = job.throttle_profile.clone();
            let folder_count = job.folders.len();
            let trigger_for_log = trigger.clone();
            let _ = tokio::task::spawn_blocking(move || match trigger_for_log {
                ScanTrigger::Manual => {
                    db_log.log_activity(
                        Some(&jid),
                        "info",
                        "scan",
                        &format!(
                            "Scanare pornită pentru „{jname}” (profil: {profile}, {folder_count} foldere)"
                        ),
                        None,
                    );
                }
                ScanTrigger::Scheduler {
                    schedule_cron,
                    schedule_hour,
                    scheduled_at_iso,
                } => {
                    let details = format!(
                        "Sursă: scheduler\nProgramare: {schedule_cron} @ {schedule_hour:02}:00\nMoment pornire: {scheduled_at_iso}\nProfil: {profile} ({folder_count} foldere)"
                    );
                    db_log.log_activity(
                        Some(&jid),
                        "info",
                        "scheduler",
                        &format!(
                            "Scanare programată pornită pentru „{jname}” ({schedule_cron}, {schedule_hour:02}:00)"
                        ),
                        Some(&details),
                    );
                }
            })
            .await;
        }

        tokio::spawn(async move {
            let outcome =
                run_scan_pipeline(db.clone(), job.clone(), throttle, control_rx, manager.clone())
                    .await;

            manager.remove_active(&job.id);

            match outcome {
                Ok(final_event) => {
                    let final_status = final_event.status.clone();
                    let db_status = db.clone();
                    let jid = job.id.clone();
                    let jname = job.name.clone();
                    let scanned = final_event.files_scanned;
                    let unchanged = final_event.files_unchanged;
                    let groups = final_event.groups_found;
                    let skipped = final_event.errors_skipped;
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = db_status.set_job_status(&jid, &final_status, false);
                        if final_status == "completed" {
                            let level = if skipped > 0 { "warn" } else { "success" };
                            let msg = format!(
                                "Scanare finalizată pentru „{jname}”: {scanned} fișiere scanate, {groups} grupuri duplicate, {skipped} sărite"
                            );
                            let details = format!(
                                "Fișiere scanate: {scanned}\nNemodificate (din cache): {unchanged}\nGrupuri duplicate: {groups}\nErori/fișiere sărite: {skipped}"
                            );
                            db_status.log_activity(Some(&jid), level, "scan", &msg, Some(&details));
                        } else if final_status == "cancelled" {
                            let msg = format!(
                                "Scanare oprită pentru „{jname}”: {scanned} fișiere scanate, {skipped} sărite"
                            );
                            db_status.log_activity(Some(&jid), "warn", "scan", &msg, None);
                        }
                        if let Err(err) = db_status.prune_activity_logs() {
                            tracing::warn!(error = %err, "Failed to auto-prune activity_logs after job");
                        }
                    })
                    .await;
                    manager.emit(final_event);
                }
                Err(err) => {
                    tracing::error!(job_id = %job.id, error = %err, "Scan job failed");
                    let err_str = err.to_string();
                    let db_status = db.clone();
                    let jid = job.id.clone();
                    let jname = job.name.clone();
                    let err_for_log = err_str.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = db_status.set_job_status(&jid, "failed", false);
                        db_status.log_activity(
                            Some(&jid),
                            "error",
                            "scan",
                            &format!("Scanarea pentru „{jname}” a eșuat"),
                            Some(&err_for_log),
                        );
                        if let Err(prune_err) = db_status.prune_activity_logs() {
                            tracing::warn!(error = %prune_err, "Failed to auto-prune activity_logs after failed job");
                        }
                    })
                    .await;
                    manager.emit(ScanEvent {
                        job_id: job.id.clone(),
                        status: "failed".to_string(),
                        stage: "failed".to_string(),
                        files_scanned: 0,
                        files_unchanged: 0,
                        files_processed: 0,
                        files_total: 0,
                        errors_skipped: 0,
                        groups_found: 0,
                        message: Some(err_str),
                        timestamp: unix_timestamp_secs(),
                    });
                }
            }
        });

        Ok(())
    }

    pub async fn pause_job(&self, db: &Database, job_id: &str) -> Result<(), AppError> {
        let control = self.get_active(job_id).ok_or_else(|| {
            AppError::Conflict(format!("Job '{job_id}' is not currently running"))
        })?;

        if control.current_state() != ControlState::Running {
            return Err(AppError::Conflict(format!(
                "Job '{job_id}' cannot be paused in its current state"
            )));
        }

        control.set_state(ControlState::Paused);
        let db_clone = db.clone();
        let jid = job_id.to_string();
        tokio::task::spawn_blocking(move || {
            let res = db_clone.set_job_status(&jid, "paused", false);
            db_clone.log_activity(
                Some(&jid),
                "info",
                "scan",
                "Scanare pusă pe pauză de utilizator",
                None,
            );
            res
        })
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;

        let mut evt = self.latest_or_default(job_id);
        evt.status = "paused".to_string();
        evt.stage = "paused".to_string();
        evt.message = Some("Scan paused by user".to_string());
        evt.timestamp = unix_timestamp_secs();
        self.emit(evt);
        Ok(())
    }

    pub async fn resume_job(&self, db: &Database, job_id: &str) -> Result<(), AppError> {
        let control = self.get_active(job_id).ok_or_else(|| {
            AppError::Conflict(format!("Job '{job_id}' is not currently paused"))
        })?;

        if control.current_state() != ControlState::Paused {
            return Err(AppError::Conflict(format!(
                "Job '{job_id}' is not paused"
            )));
        }

        control.set_state(ControlState::Running);
        let db_clone = db.clone();
        let jid = job_id.to_string();
        tokio::task::spawn_blocking(move || {
            let res = db_clone.set_job_status(&jid, "running", false);
            db_clone.log_activity(
                Some(&jid),
                "info",
                "scan",
                "Scanare reluată de utilizator",
                None,
            );
            res
        })
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;

        let mut evt = self.latest_or_default(job_id);
        evt.status = "running".to_string();
        evt.message = Some("Scan resumed by user".to_string());
        evt.timestamp = unix_timestamp_secs();
        self.emit(evt);
        Ok(())
    }

    pub async fn cancel_job(&self, db: &Database, job_id: &str) -> Result<(), AppError> {
        let control = self.get_active(job_id).ok_or_else(|| {
            AppError::Conflict(format!("Job '{job_id}' is not currently active"))
        })?;

        control.set_state(ControlState::Cancelled);
        let db_clone = db.clone();
        let jid = job_id.to_string();
        tokio::task::spawn_blocking(move || db_clone.set_job_status(&jid, "cancelled", false))
            .await
            .map_err(|e| AppError::Internal(e.to_string()))??;

        let mut evt = self.latest_or_default(job_id);
        evt.status = "cancelled".to_string();
        evt.stage = "cancelled".to_string();
        evt.message = Some("Scan cancelled by user".to_string());
        evt.timestamp = unix_timestamp_secs();
        self.emit(evt);
        Ok(())
    }

    fn get_active(&self, job_id: &str) -> Option<Arc<JobControl>> {
        self.inner
            .active_jobs
            .lock()
            .expect("active_jobs mutex poisoned")
            .get(job_id)
            .cloned()
    }

    fn remove_active(&self, job_id: &str) {
        self.inner
            .active_jobs
            .lock()
            .expect("active_jobs mutex poisoned")
            .remove(job_id);
    }

    fn latest_or_default(&self, job_id: &str) -> ScanEvent {
        self.inner
            .latest_events
            .lock()
            .expect("latest_events mutex poisoned")
            .get(job_id)
            .cloned()
            .unwrap_or_else(|| ScanEvent {
                job_id: job_id.to_string(),
                status: "running".to_string(),
                stage: "indexing".to_string(),
                files_scanned: 0,
                files_unchanged: 0,
                files_processed: 0,
                files_total: 0,
                errors_skipped: 0,
                groups_found: 0,
                message: None,
                timestamp: unix_timestamp_secs(),
            })
    }
}

enum WalkMessage {
    File {
        folder_id: i64,
        path: String,
        size: i64,
        mtime: i64,
    },
    Error {
        folder_id: i64,
        path: String,
        error: String,
    },
}

struct ScanProgress {
    job_id: String,
    stage: String,
    files_scanned: u64,
    files_unchanged: u64,
    files_processed: u64,
    files_total: u64,
    errors_skipped: u64,
    groups_found: u64,
}

impl ScanProgress {
    fn new(job_id: String) -> Self {
        Self {
            job_id,
            stage: "indexing".to_string(),
            files_scanned: 0,
            files_unchanged: 0,
            files_processed: 0,
            files_total: 0,
            errors_skipped: 0,
            groups_found: 0,
        }
    }

    fn to_event(&self, status: &str, message: Option<String>) -> ScanEvent {
        ScanEvent {
            job_id: self.job_id.clone(),
            status: status.to_string(),
            stage: self.stage.clone(),
            files_scanned: self.files_scanned,
            files_unchanged: self.files_unchanged,
            files_processed: self.files_processed,
            files_total: self.files_total,
            errors_skipped: self.errors_skipped,
            groups_found: self.groups_found,
            message,
            timestamp: unix_timestamp_secs(),
        }
    }
}

async fn run_scan_pipeline(
    db: Database,
    job: Job,
    throttle: ThrottleConfig,
    mut control_rx: watch::Receiver<ControlState>,
    manager: ScanManager,
) -> Result<ScanEvent, AppError> {
    let mut progress = ScanProgress::new(job.id.clone());
    manager.emit(progress.to_event("running", Some("Starting incremental index".to_string())));

    let folder_ids: Vec<i64> = job.folders.iter().map(|f| f.id).collect();
    let quarantine_cmp = comparable_path(Path::new(&job.quarantine_dir));
    let file_filter = FileFilter::from_job(&job);
    let mut seen_paths: HashSet<String> = HashSet::new();

    // =========================================================================
    // Stage 1: Incremental Indexing & Diff
    // =========================================================================
    for folder in &job.folders {
        if !wait_if_paused_or_cancelled(&mut control_rx).await {
            progress.stage = "cancelled".to_string();
            return Ok(progress.to_event("cancelled", Some("Scan cancelled during indexing".to_string())));
        }

        let folder_id = folder.id;
        let folder_path = PathBuf::from(&folder.path);
        let q_cmp = quarantine_cmp.clone();
        let filter_c = file_filter.clone();
        let (tx, mut rx) = mpsc::channel::<WalkMessage>(128);

        let walker_handle = tokio::task::spawn_blocking(move || {
            walk_folder(folder_id, &folder_path, &q_cmp, &filter_c, tx);
        });

        while let Some(msg) = rx.recv().await {
            if !wait_if_paused_or_cancelled(&mut control_rx).await {
                drop(rx);
                let _ = walker_handle.await;
                progress.stage = "cancelled".to_string();
                return Ok(
                    progress.to_event("cancelled", Some("Scan cancelled during indexing".to_string()))
                );
            }

            let now = unix_timestamp_secs();
            match msg {
                WalkMessage::File {
                    folder_id,
                    path,
                    size,
                    mtime,
                } => {
                    seen_paths.insert(path.clone());
                    let db_c = db.clone();
                    let p_c = path.clone();
                    let outcome = tokio::task::spawn_blocking(move || {
                        db_c.upsert_indexed_file(folder_id, &p_c, size, mtime, now)
                    })
                    .await
                    .map_err(|e| AppError::Internal(e.to_string()))??;

                    progress.files_scanned += 1;
                    if matches!(outcome, FileUpsertOutcome::Unchanged { .. }) {
                        progress.files_unchanged += 1;
                    }
                }
                WalkMessage::Error {
                    folder_id,
                    path,
                    error,
                } => {
                    seen_paths.insert(path.clone());
                    let db_c = db.clone();
                    let jid = job.id.clone();
                    let p_c = path.clone();
                    let err_c = error.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = db_c.record_file_error(folder_id, &p_c, &err_c, now);
                        let details = format!("Cale: {p_c}\nEroare: {err_c}");
                        db_c.log_activity(
                            Some(&jid),
                            "warn",
                            "scan",
                            "Fișier sau folder sărit la indexare (permisiuni / I/O)",
                            Some(&details),
                        );
                    })
                    .await;
                    progress.errors_skipped += 1;
                }
            }

            if progress.files_scanned <= 50 || progress.files_scanned.is_multiple_of(25) {
                manager.emit(progress.to_event("running", None));
            }

            if !throttle.io_pause.is_zero() {
                tokio::time::sleep(throttle.io_pause).await;
            }
        }

        let _ = walker_handle.await;
    }

    // Prune files that no longer exist on disk within this job's folders.
    {
        let db_c = db.clone();
        let fids = folder_ids.clone();
        let seen = seen_paths;
        tokio::task::spawn_blocking(move || db_c.prune_missing_files_for_folders(&fids, &seen))
            .await
            .map_err(|e| AppError::Internal(e.to_string()))??;
    }

    // =========================================================================
    // Stage 2a: Size Grouping -> Partial Hash (blake3: first 64KB + last 64KB)
    // =========================================================================
    if !wait_if_paused_or_cancelled(&mut control_rx).await {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event("cancelled", Some("Scan cancelled before partial hashing".to_string())));
    }

    let partial_targets = {
        let db_c = db.clone();
        let fids = folder_ids.clone();
        tokio::task::spawn_blocking(move || db_c.list_files_needing_partial_hash(&fids))
            .await
            .map_err(|e| AppError::Internal(e.to_string()))??
    };

    progress.stage = "partial_hashing".to_string();
    progress.files_processed = 0;
    progress.files_total = partial_targets.len() as u64;
    manager.emit(progress.to_event("running", Some("Computing partial blake3 hashes".to_string())));

    if !hash_candidates(
        &db,
        partial_targets,
        HashKind::Partial,
        throttle,
        &mut control_rx,
        &mut progress,
        &manager,
    )
    .await?
    {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event("cancelled", Some("Scan cancelled during partial hashing".to_string())));
    }

    // =========================================================================
    // Stage 2b: Partial Hash Candidates -> Full SHA-256
    // =========================================================================
    if !wait_if_paused_or_cancelled(&mut control_rx).await {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event("cancelled", Some("Scan cancelled before full hashing".to_string())));
    }

    let full_targets = {
        let db_c = db.clone();
        let fids = folder_ids.clone();
        tokio::task::spawn_blocking(move || db_c.list_files_needing_full_hash(&fids))
            .await
            .map_err(|e| AppError::Internal(e.to_string()))??
    };

    progress.stage = "full_hashing".to_string();
    progress.files_processed = 0;
    progress.files_total = full_targets.len() as u64;
    manager.emit(progress.to_event("running", Some("Computing full SHA-256 hashes".to_string())));

    if !hash_candidates(
        &db,
        full_targets,
        HashKind::FullSha256,
        throttle,
        &mut control_rx,
        &mut progress,
        &manager,
    )
    .await?
    {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event("cancelled", Some("Scan cancelled during full hashing".to_string())));
    }

    // =========================================================================
    // Stage 3: Auto-Keep Engine
    // =========================================================================
    if !wait_if_paused_or_cancelled(&mut control_rx).await {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event("cancelled", Some("Scan cancelled before Auto-Keep".to_string())));
    }

    progress.stage = "auto_keep".to_string();
    manager.emit(progress.to_event("running", Some("Evaluating Auto-Keep rules".to_string())));

    let groups_count = {
        let db_c = db.clone();
        let fids = folder_ids.clone();
        let job_id = job.id.clone();
        tokio::task::spawn_blocking(move || -> Result<usize, rusqlite::Error> {
            let candidates = db_c.list_exact_duplicate_candidates(&fids)?;
            let ignored = db_c.load_ignored_pairs()?;
            let groups = build_auto_keep_groups(candidates, &ignored);
            db_c.replace_pending_duplicate_groups(&job_id, &groups)
        })
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??
    };

    progress.groups_found = groups_count as u64;
    progress.stage = "completed".to_string();
    Ok(progress.to_event(
        "completed",
        Some(format!("Scan completed: {groups_count} duplicate group(s) found")),
    ))
}

#[derive(Clone, Copy)]
enum HashKind {
    Partial,
    FullSha256,
}

async fn hash_candidates(
    db: &Database,
    targets: Vec<(i64, String)>,
    kind: HashKind,
    throttle: ThrottleConfig,
    control_rx: &mut watch::Receiver<ControlState>,
    progress: &mut ScanProgress,
    manager: &ScanManager,
) -> Result<bool, AppError> {
    if targets.is_empty() {
        return Ok(true);
    }

    let semaphore = Arc::new(Semaphore::new(throttle.concurrency.max(1)));
    let mut join_set: JoinSet<(i64, String, Result<String, String>)> = JoinSet::new();

    for (file_id, path) in targets {
        if !wait_if_paused_or_cancelled(control_rx).await {
            join_set.abort_all();
            return Ok(false);
        }

        // Drain any already-completed tasks first to keep memory flat and events live.
        while let Some(res) = join_set.try_join_next() {
            handle_hash_result(db, kind, res, progress).await?;
            manager.emit(progress.to_event("running", None));
        }

        let permit = semaphore
            .clone()
            .acquire_owned()
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;

        let pause = throttle.io_pause;
        join_set.spawn(async move {
            let _permit = permit;
            let path_for_hash = path.clone();
            let hash_res = tokio::task::spawn_blocking(move || match kind {
                HashKind::Partial => compute_partial_hash(Path::new(&path_for_hash)),
                HashKind::FullSha256 => compute_full_sha256(Path::new(&path_for_hash)),
            })
            .await;

            if !pause.is_zero() {
                tokio::time::sleep(pause).await;
            }

            let mapped = match hash_res {
                Ok(Ok(h)) => Ok(h),
                Ok(Err(io_err)) => Err(io_err.to_string()),
                Err(join_err) => Err(join_err.to_string()),
            };
            (file_id, path, mapped)
        });
    }

    while let Some(res) = join_set.join_next().await {
        if !wait_if_paused_or_cancelled(control_rx).await {
            join_set.abort_all();
            return Ok(false);
        }
        handle_hash_result(db, kind, res, progress).await?;
        manager.emit(progress.to_event("running", None));
    }

    Ok(true)
}

async fn handle_hash_result(
    db: &Database,
    kind: HashKind,
    join_result: Result<(i64, String, Result<String, String>), tokio::task::JoinError>,
    progress: &mut ScanProgress,
) -> Result<(), AppError> {
    let (file_id, path, outcome) = match join_result {
        Ok(triple) => triple,
        Err(err) => {
            tracing::warn!(error = %err, "Hashing task join failed");
            progress.errors_skipped += 1;
            return Ok(());
        }
    };

    let db_c = db.clone();
    match outcome {
        Ok(hash) => {
            tokio::task::spawn_blocking(move || match kind {
                HashKind::Partial => db_c.set_file_partial_hash(file_id, &hash),
                HashKind::FullSha256 => db_c.set_file_full_hash(file_id, &hash),
            })
            .await
            .map_err(|e| AppError::Internal(e.to_string()))??;
            progress.files_processed += 1;
        }
        Err(err_msg) => {
            tracing::warn!(file_id, path = %path, error = %err_msg, "File hashing error isolated");
            let jid = progress.job_id.clone();
            tokio::task::spawn_blocking(move || {
                let res = db_c.mark_file_error_by_id(file_id, &err_msg);
                let details = format!("Cale: {path}\nEroare: {err_msg}");
                db_c.log_activity(
                    Some(&jid),
                    "error",
                    "scan",
                    "Fișier sărit la hashing (inaccesibil sau corupt)",
                    Some(&details),
                );
                res
            })
            .await
            .map_err(|e| AppError::Internal(e.to_string()))??;
            progress.errors_skipped += 1;
        }
    }

    Ok(())
}

/// Deterministic Auto-Keep Engine:
/// 1. Groups candidates by `(size, full_hash)`.
/// 2. Sorts each group by hierarchy: `is_read_only = 1` > lower `priority` > older `mtime` > lexical `path`.
/// 3. Respects `ignored_pairs` (skips any candidate whose pair with the primary kept file is ignored).
/// 4. Marks the winning file and ALL files inside `is_read_only = 1` folders as `KEEP`;
///    remaining writable copies receive `QUARANTINE`.
pub fn build_auto_keep_groups(
    candidates: Vec<CandidateFile>,
    ignored_pairs: &HashSet<(String, String)>,
) -> Vec<NewDuplicateGroup> {
    let mut by_hash: BTreeMap<(i64, String), Vec<CandidateFile>> = BTreeMap::new();
    for file in candidates {
        by_hash
            .entry((file.size, file.full_hash.clone()))
            .or_default()
            .push(file);
    }

    let mut groups = Vec::new();

    for ((file_size, full_hash), mut files) in by_hash {
        if files.len() < 2 {
            continue;
        }

        files.sort_by(|a, b| {
            b.is_read_only
                .cmp(&a.is_read_only)
                .then_with(|| a.priority.cmp(&b.priority))
                .then_with(|| a.mtime.cmp(&b.mtime))
                .then_with(|| a.path.cmp(&b.path))
        });

        let primary = &files[0];
        let mut active: Vec<&CandidateFile> = vec![primary];
        for candidate in &files[1..] {
            let (a, b) = canonical_pair(&primary.path, &candidate.path);
            if !ignored_pairs.contains(&(a.to_string(), b.to_string())) {
                active.push(candidate);
            }
        }

        if active.len() < 2 {
            continue;
        }

        let mut items = Vec::with_capacity(active.len());
        let mut quarantine_count: i64 = 0;

        for (idx, file) in active.iter().enumerate() {
            if file.is_read_only {
                items.push(NewDuplicateItem {
                    file_id: file.id,
                    recommendation: "KEEP".to_string(),
                    reason: "Folder Read-Only (Sursă de Adevăr)".to_string(),
                });
            } else if idx == 0 {
                let next = active[1];
                let reason = if file.priority < next.priority {
                    format!("Folder cu prioritate mai mare (priority={})", file.priority)
                } else if file.mtime < next.mtime {
                    format!("Fișier original mai vechi (mtime={})", file.mtime)
                } else {
                    "Original selectat determinist (ordine cale)".to_string()
                };
                items.push(NewDuplicateItem {
                    file_id: file.id,
                    recommendation: "KEEP".to_string(),
                    reason,
                });
            } else {
                quarantine_count += 1;
                items.push(NewDuplicateItem {
                    file_id: file.id,
                    recommendation: "QUARANTINE".to_string(),
                    reason: format!("Duplicat exact SHA-256 al {}", active[0].path),
                });
            }
        }

        groups.push(NewDuplicateGroup {
            match_type: "exact".to_string(),
            hash_signature: full_hash,
            file_size,
            reclaimable_bytes: quarantine_count * file_size,
            items,
        });
    }

    groups
}

fn walk_folder(
    folder_id: i64,
    folder_path: &Path,
    quarantine_cmp: &Path,
    filter: &FileFilter,
    tx: mpsc::Sender<WalkMessage>,
) {
    if !folder_path.exists() {
        let _ = tx.blocking_send(WalkMessage::Error {
            folder_id,
            path: normalize_path_string(folder_path),
            error: format!("Scan folder does not exist: {}", folder_path.display()),
        });
        return;
    }

    let walker = WalkDir::new(folder_path)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            if let Some(name) = entry.file_name().to_str() {
                if is_excluded_os_name(name) {
                    return false;
                }
            }
            let entry_cmp = comparable_path(entry.path());
            if entry_cmp.starts_with(quarantine_cmp) {
                return false;
            }
            true
        });

    for entry_res in walker {
        match entry_res {
            Ok(entry) => {
                if entry.file_type().is_symlink() || !entry.file_type().is_file() {
                    continue;
                }

                // Stage 1 extension filtering before metadata lookup or hashing.
                if !filter.matches_path(entry.path()) {
                    continue;
                }

                let path_str = normalize_path_string(entry.path());
                match entry.metadata() {
                    Ok(meta) => {
                        let size = meta.len() as i64;
                        if !filter.matches_size(size) {
                            continue;
                        }
                        let mtime = metadata_mtime_secs(&meta);
                        if tx
                            .blocking_send(WalkMessage::File {
                                folder_id,
                                path: path_str,
                                size,
                                mtime,
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                    Err(err) => {
                        if tx
                            .blocking_send(WalkMessage::Error {
                                folder_id,
                                path: path_str,
                                error: err.to_string(),
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                }
            }
            Err(err) => {
                let err_path = err
                    .path()
                    .map(normalize_path_string)
                    .unwrap_or_else(|| normalize_path_string(folder_path));
                if tx
                    .blocking_send(WalkMessage::Error {
                        folder_id,
                        path: err_path,
                        error: err.to_string(),
                    })
                    .is_err()
                {
                    return;
                }
            }
        }
    }
}

fn metadata_mtime_secs(meta: &std::fs::Metadata) -> i64 {
    match meta.modified() {
        Ok(time) => system_time_to_unix_secs(time),
        Err(_) => 0,
    }
}

fn system_time_to_unix_secs(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(err) => -(err.duration().as_secs() as i64),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::Path;

    use crate::db::dedup::CandidateFile;

    use super::{build_auto_keep_groups, FileFilter};

    #[test]
    fn file_filter_matches_include_and_exclude_case_insensitively() {
        let filter = FileFilter::new(Some(".JPG, png , .MP4"), Some(".tmp, ds_store, Thumbs.db"), 0);

        assert!(filter.matches_path(Path::new("/photos/VACATION.JPG")));
        assert!(filter.matches_path(Path::new("/photos/shot.png")));
        assert!(filter.matches_path(Path::new("/videos/clip.Mp4")));
        assert!(!filter.matches_path(Path::new("/docs/report.pdf")));
        assert!(!filter.matches_path(Path::new("/photos/temp.TMP")));
        assert!(!filter.matches_path(Path::new("/photos/.DS_Store")));
        assert!(!filter.matches_path(Path::new("/photos/Thumbs.db")));
        assert!(!filter.matches_path(Path::new("/photos/no_extension_jpg")));

        // Exclude takes precedence over include.
        let overlap = FileFilter::new(Some("jpg,png"), Some("PNG"), 0);
        assert!(overlap.matches_path(Path::new("/a/photo.jpg")));
        assert!(!overlap.matches_path(Path::new("/a/photo.PNG")));

        // Empty include allows all extensions except excluded ones.
        let exclude_only = FileFilter::new(None, Some("tmp,thumbs.db,tar.gz"), 0);
        assert!(exclude_only.matches_path(Path::new("/a/readme.txt")));
        assert!(exclude_only.matches_path(Path::new("/a/notes.db")));
        assert!(!exclude_only.matches_path(Path::new("/a/cache.tmp")));
        assert!(!exclude_only.matches_path(Path::new("/a/Thumbs.db")));
        assert!(!exclude_only.matches_path(Path::new("/a/backup.TAR.GZ")));
    }

    #[test]
    fn file_filter_enforces_min_file_size_bytes() {
        let filter = FileFilter::new(Some("jpg"), None, 1024);

        assert!(!filter.matches_file(Path::new("/a/tiny.jpg"), 0));
        assert!(!filter.matches_file(Path::new("/a/small.jpg"), 1023));
        assert!(filter.matches_file(Path::new("/a/exact.jpg"), 1024));
        assert!(filter.matches_file(Path::new("/a/large.jpg"), 5_000_000));
        assert!(!filter.matches_file(Path::new("/a/large.png"), 5_000_000));

        // Zero threshold allows all sizes.
        let zero_filter = FileFilter::new(None, None, 0);
        assert!(zero_filter.matches_size(0));
        assert!(zero_filter.matches_size(1));
    }

    fn candidate(
        id: i64,
        path: &str,
        priority: i64,
        is_read_only: bool,
        mtime: i64,
    ) -> CandidateFile {
        CandidateFile {
            id,
            path: path.to_string(),
            folder_id: id,
            folder_path: "/root".to_string(),
            priority,
            is_read_only,
            size: 1000,
            mtime,
            full_hash: "abc123".to_string(),
        }
    }

    #[test]
    fn auto_keep_respects_read_only_then_priority_then_mtime() {
        let candidates = vec![
            candidate(1, "/incoming/copy.jpg", 10, false, 100),
            candidate(2, "/archive/orig.jpg", 5, false, 200),
            candidate(3, "/ref/truth.jpg", 99, true, 999),
            candidate(4, "/ref2/truth2.jpg", 50, true, 500),
        ];

        let groups = build_auto_keep_groups(candidates, &HashSet::new());
        assert_eq!(groups.len(), 1);
        let group = &groups[0];
        assert_eq!(group.reclaimable_bytes, 2000);

        let rec_by_id: std::collections::HashMap<i64, &str> = group
            .items
            .iter()
            .map(|i| (i.file_id, i.recommendation.as_str()))
            .collect();

        // Both Read-Only items must ALWAYS receive KEEP.
        assert_eq!(rec_by_id[&3], "KEEP");
        assert_eq!(rec_by_id[&4], "KEEP");
        assert_eq!(rec_by_id[&1], "QUARANTINE");
        assert_eq!(rec_by_id[&2], "QUARANTINE");
    }

    #[test]
    fn auto_keep_prefers_lower_priority_then_older_mtime() {
        let candidates = vec![
            candidate(1, "/b/newer.jpg", 5, false, 500),
            candidate(2, "/a/older.jpg", 5, false, 100),
            candidate(3, "/c/low_prio.jpg", 20, false, 10),
        ];

        let groups = build_auto_keep_groups(candidates, &HashSet::new());
        assert_eq!(groups.len(), 1);
        let rec_by_id: std::collections::HashMap<i64, &str> = groups[0]
            .items
            .iter()
            .map(|i| (i.file_id, i.recommendation.as_str()))
            .collect();

        // Priority 5 beats Priority 20; among Priority 5, older mtime=100 beats mtime=500.
        assert_eq!(rec_by_id[&2], "KEEP");
        assert_eq!(rec_by_id[&1], "QUARANTINE");
        assert_eq!(rec_by_id[&3], "QUARANTINE");
    }

    #[test]
    fn auto_keep_skips_ignored_pairs() {
        let candidates = vec![
            candidate(1, "/a/one.jpg", 1, false, 100),
            candidate(2, "/b/two.jpg", 10, false, 200),
        ];
        let mut ignored = HashSet::new();
        ignored.insert(("/a/one.jpg".to_string(), "/b/two.jpg".to_string()));

        let groups = build_auto_keep_groups(candidates, &ignored);
        assert!(groups.is_empty());
    }
}
