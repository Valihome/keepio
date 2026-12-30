use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, watch, Semaphore};
use tokio::task::JoinSet;
use walkdir::WalkDir;

use crate::db::dedup::{
    canonical_pair, CandidateFile, HashBatchResult, IndexedErrorInput, IndexedFileInput,
    NewDuplicateGroup, NewDuplicateItem,
};
use crate::db::jobs::{parse_normalized_extensions, Job};
use crate::db::{unix_timestamp_secs, Database};
use crate::error::AppError;
use crate::fs_safe::{
    comparable_path, compute_full_sha256_cancellable, compute_partial_hash_cancellable,
    is_excluded_os_name, normalize_path_string,
};
use crate::ScanCancellationMap;

const INDEX_BATCH_SIZE: usize = 64;
const INDEX_ERROR_LOG_LIMIT_PER_BATCH: usize = 10;
const HASH_BATCH_SIZE: usize = 32;
const HASH_ERROR_LOG_LIMIT_PER_BATCH: usize = 10;
const BATCH_FLUSH_INTERVAL: Duration = Duration::from_millis(200);
const SSE_EMIT_INTERVAL: Duration = Duration::from_millis(150);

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
    cancelled: Arc<AtomicBool>,
}

impl JobControl {
    fn new() -> (Self, watch::Receiver<ControlState>, Arc<AtomicBool>) {
        let (tx, rx) = watch::channel(ControlState::Running);
        let cancelled = Arc::new(AtomicBool::new(false));
        (
            Self {
                tx,
                cancelled: cancelled.clone(),
            },
            rx,
            cancelled,
        )
    }

    fn current_state(&self) -> ControlState {
        if self.cancelled.load(Ordering::Acquire) {
            return ControlState::Cancelled;
        }
        *self.tx.borrow()
    }

    fn set_state(&self, state: ControlState) {
        if state == ControlState::Cancelled {
            self.cancelled.store(true, Ordering::SeqCst);
        }
        let _ = self.tx.send(state);
    }

    fn cancel_immediately(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let _ = self.tx.send(ControlState::Cancelled);
    }
}

#[inline]
fn is_cancelled(cancel: &AtomicBool, rx: &watch::Receiver<ControlState>) -> bool {
    cancel.load(Ordering::Relaxed) || *rx.borrow() == ControlState::Cancelled
}

async fn wait_if_paused_or_cancelled(
    cancel: &AtomicBool,
    rx: &mut watch::Receiver<ControlState>,
) -> bool {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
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

async fn wait_for_cancel(cancel: &AtomicBool, rx: &mut watch::Receiver<ControlState>) {
    loop {
        if is_cancelled(cancel, rx) {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

async fn sleep_cancellable(
    duration: Duration,
    cancel: &AtomicBool,
    rx: &mut watch::Receiver<ControlState>,
) -> bool {
    if duration.is_zero() {
        return !is_cancelled(cancel, rx);
    }
    let mut cancel_watch = rx.clone();
    tokio::select! {
        biased;
        _ = wait_for_cancel(cancel, &mut cancel_watch) => false,
        _ = tokio::time::sleep(duration) => !is_cancelled(cancel, rx),
    }
}

/// Manages active asynchronous scan jobs, lock-free pause/resume/cancel coordination,
/// and live SSE progress broadcasts per job.
#[derive(Clone)]
pub struct ScanManager {
    inner: Arc<ScanManagerInner>,
}

impl Default for ScanManager {
    fn default() -> Self {
        Self::new()
    }
}

struct ScanManagerInner {
    cancel_flags: ScanCancellationMap,
    active_jobs: RwLock<HashMap<String, Arc<JobControl>>>,
    channels: RwLock<HashMap<String, broadcast::Sender<ScanEvent>>>,
    latest_events: RwLock<HashMap<String, ScanEvent>>,
}

struct ActiveJobGuard {
    manager: ScanManager,
    job_id: String,
}

impl Drop for ActiveJobGuard {
    fn drop(&mut self) {
        self.manager.remove_active(&self.job_id);
    }
}

impl ScanManager {
    pub fn new() -> Self {
        Self::with_cancellation_map(Arc::new(RwLock::new(HashMap::new())))
    }

    pub fn with_cancellation_map(cancel_flags: ScanCancellationMap) -> Self {
        Self {
            inner: Arc::new(ScanManagerInner {
                cancel_flags,
                active_jobs: RwLock::new(HashMap::new()),
                channels: RwLock::new(HashMap::new()),
                latest_events: RwLock::new(HashMap::new()),
            }),
        }
    }

    pub fn is_job_active(&self, job_id: &str) -> bool {
        self.inner
            .active_jobs
            .read()
            .expect("active_jobs rwlock poisoned")
            .contains_key(job_id)
    }

    pub fn subscribe(&self, job_id: &str) -> (Option<ScanEvent>, broadcast::Receiver<ScanEvent>) {
        let latest = self
            .inner
            .latest_events
            .read()
            .expect("latest_events rwlock poisoned")
            .get(job_id)
            .cloned();

        if let Some(sender) = self
            .inner
            .channels
            .read()
            .expect("channels rwlock poisoned")
            .get(job_id)
        {
            return (latest, sender.subscribe());
        }

        let rx = {
            let mut channels = self
                .inner
                .channels
                .write()
                .expect("channels rwlock poisoned");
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
                .write()
                .expect("latest_events rwlock poisoned");
            latest.insert(job_id.clone(), event.clone());
        }

        let sender = {
            let existing = self
                .inner
                .channels
                .read()
                .expect("channels rwlock poisoned")
                .get(&job_id)
                .cloned();
            match existing {
                Some(s) => s,
                None => {
                    let mut channels = self
                        .inner
                        .channels
                        .write()
                        .expect("channels rwlock poisoned");
                    channels
                        .entry(job_id)
                        .or_insert_with(|| broadcast::channel(256).0)
                        .clone()
                }
            }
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
        let (control, control_rx, cancel_flag) = JobControl::new();
        let control = Arc::new(control);

        {
            let mut active = self
                .inner
                .active_jobs
                .write()
                .expect("active_jobs rwlock poisoned");
            if active.contains_key(&job_id) {
                return Err(AppError::Conflict(format!(
                    "Job '{job_id}' is already running or paused"
                )));
            }
            active.insert(job_id.clone(), control);
            self.inner
                .cancel_flags
                .write()
                .expect("cancel_flags rwlock poisoned")
                .insert(job_id.clone(), cancel_flag.clone());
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
            let guard = ActiveJobGuard {
                manager: manager.clone(),
                job_id: job.id.clone(),
            };

            let outcome = run_scan_pipeline(
                db.clone(),
                job.clone(),
                throttle,
                cancel_flag,
                control_rx,
                manager.clone(),
            )
            .await;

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
                    drop(guard);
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
                    drop(guard);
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

    /// Lock-free, instant cancellation signal for an active scan.
    ///
    /// Sets the scan's `AtomicBool` cancellation flag and notifies its watch channel
    /// immediately without touching SQLite or waiting on active I/O. Returns `true` if
    /// the job was active and cancellation was signalled, or `false` if not active.
    pub fn request_cancel(&self, job_id: &str) -> bool {
        let Some(control) = self.get_active(job_id) else {
            // Also check the shared cancellation map in case a flag exists independently.
            if let Some(flag) = self
                .inner
                .cancel_flags
                .read()
                .expect("cancel_flags rwlock poisoned")
                .get(job_id)
                .cloned()
            {
                flag.store(true, Ordering::SeqCst);
                return true;
            }
            return false;
        };

        control.cancel_immediately();

        let mut evt = self.latest_or_default(job_id);
        evt.status = "stopping".to_string();
        evt.stage = "stopping".to_string();
        evt.message = Some("Stopping scan...".to_string());
        evt.timestamp = unix_timestamp_secs();
        self.emit(evt);
        true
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

    fn get_active(&self, job_id: &str) -> Option<Arc<JobControl>> {
        self.inner
            .active_jobs
            .read()
            .expect("active_jobs rwlock poisoned")
            .get(job_id)
            .cloned()
    }

    fn remove_active(&self, job_id: &str) {
        self.inner
            .active_jobs
            .write()
            .expect("active_jobs rwlock poisoned")
            .remove(job_id);
        self.inner
            .cancel_flags
            .write()
            .expect("cancel_flags rwlock poisoned")
            .remove(job_id);
    }

    fn latest_or_default(&self, job_id: &str) -> ScanEvent {
        self.inner
            .latest_events
            .read()
            .expect("latest_events rwlock poisoned")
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

async fn flush_stage1_batches(
    db: &Database,
    job_id: &str,
    pending_files: &mut Vec<IndexedFileInput>,
    pending_errors: &mut Vec<IndexedErrorInput>,
    progress: &mut ScanProgress,
) -> Result<(), AppError> {
    if !pending_files.is_empty() {
        let batch = std::mem::take(pending_files);
        let db_c = db.clone();
        let now = unix_timestamp_secs();
        let (scanned, unchanged) = tokio::task::spawn_blocking(move || {
            db_c.upsert_indexed_files_batch(&batch, now)
        })
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;

        progress.files_scanned += scanned;
        progress.files_unchanged += unchanged;
    }

    if !pending_errors.is_empty() {
        let batch = std::mem::take(pending_errors);
        let db_c = db.clone();
        let jid = job_id.to_string();
        let now = unix_timestamp_secs();
        let skipped = tokio::task::spawn_blocking(move || {
            db_c.record_file_errors_batch(&jid, &batch, now, INDEX_ERROR_LOG_LIMIT_PER_BATCH)
        })
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;

        progress.errors_skipped += skipped;
    }

    Ok(())
}

async fn run_scan_pipeline(
    db: Database,
    job: Job,
    throttle: ThrottleConfig,
    cancel_flag: Arc<AtomicBool>,
    mut control_rx: watch::Receiver<ControlState>,
    manager: ScanManager,
) -> Result<ScanEvent, AppError> {
    let mut progress = ScanProgress::new(job.id.clone());
    if is_cancelled(&cancel_flag, &control_rx) {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event(
            "cancelled",
            Some("Scan cancelled before indexing".to_string()),
        ));
    }
    manager.emit(progress.to_event("running", Some("Starting incremental index".to_string())));

    let folder_ids: Vec<i64> = job.folders.iter().map(|f| f.id).collect();
    let quarantine_path = PathBuf::from(&job.quarantine_dir);
    let quarantine_cmp = tokio::task::spawn_blocking(move || comparable_path(&quarantine_path))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let file_filter = FileFilter::from_job(&job);
    let mut seen_paths: HashSet<String> = HashSet::new();

    // =========================================================================
    // Stage 1: Incremental Indexing & Diff
    // =========================================================================
    let mut pending_files: Vec<IndexedFileInput> = Vec::with_capacity(INDEX_BATCH_SIZE);
    let mut pending_errors: Vec<IndexedErrorInput> = Vec::with_capacity(INDEX_BATCH_SIZE);
    let mut last_flush = Instant::now();
    let mut last_emit = Instant::now();

    for folder in &job.folders {
        if !wait_if_paused_or_cancelled(&cancel_flag, &mut control_rx).await {
            progress.stage = "cancelled".to_string();
            return Ok(progress.to_event(
                "cancelled",
                Some("Scan cancelled during indexing".to_string()),
            ));
        }

        let folder_id = folder.id;
        let folder_path = PathBuf::from(&folder.path);
        let q_cmp = quarantine_cmp.clone();
        let filter_c = file_filter.clone();
        let cancel_for_walker = cancel_flag.clone();
        let (tx, mut rx) = mpsc::channel::<WalkMessage>(256);

        let walker_handle = tokio::task::spawn_blocking(move || {
            walk_folder(folder_id, &folder_path, &q_cmp, &filter_c, cancel_for_walker, tx);
        });

        loop {
            if !wait_if_paused_or_cancelled(&cancel_flag, &mut control_rx).await {
                drop(rx);
                progress.stage = "cancelled".to_string();
                return Ok(progress.to_event(
                    "cancelled",
                    Some("Scan cancelled during indexing".to_string()),
                ));
            }

            let mut cancel_watch = control_rx.clone();
            let maybe_msg = tokio::select! {
                biased;
                _ = wait_for_cancel(&cancel_flag, &mut cancel_watch) => {
                    // Drop rx immediately so walk_folder exits on its next send/check
                    // without blocking cancellation on slow NAS syscalls.
                    drop(rx);
                    progress.stage = "cancelled".to_string();
                    return Ok(progress.to_event(
                        "cancelled",
                        Some("Scan cancelled during indexing".to_string()),
                    ));
                }
                msg = rx.recv() => msg,
            };

            let Some(msg) = maybe_msg else {
                break;
            };

            if !wait_if_paused_or_cancelled(&cancel_flag, &mut control_rx).await {
                drop(rx);
                progress.stage = "cancelled".to_string();
                return Ok(progress.to_event(
                    "cancelled",
                    Some("Scan cancelled during indexing".to_string()),
                ));
            }

            match msg {
                WalkMessage::File {
                    folder_id,
                    path,
                    size,
                    mtime,
                } => {
                    seen_paths.insert(path.clone());
                    pending_files.push(IndexedFileInput {
                        folder_id,
                        path,
                        size,
                        mtime,
                    });
                }
                WalkMessage::Error {
                    folder_id,
                    path,
                    error,
                } => {
                    seen_paths.insert(path.clone());
                    pending_errors.push(IndexedErrorInput {
                        folder_id,
                        path,
                        error,
                    });
                }
            }

            let should_flush = pending_files.len() >= INDEX_BATCH_SIZE
                || pending_errors.len() >= INDEX_BATCH_SIZE
                || last_flush.elapsed() >= BATCH_FLUSH_INTERVAL;

            if should_flush {
                flush_stage1_batches(
                    &db,
                    &job.id,
                    &mut pending_files,
                    &mut pending_errors,
                    &mut progress,
                )
                .await?;
                last_flush = Instant::now();

                if last_emit.elapsed() >= SSE_EMIT_INTERVAL {
                    manager.emit(progress.to_event("running", None));
                    last_emit = Instant::now();
                }
            }

            if !sleep_cancellable(throttle.io_pause, &cancel_flag, &mut control_rx).await {
                drop(rx);
                progress.stage = "cancelled".to_string();
                return Ok(progress.to_event(
                    "cancelled",
                    Some("Scan cancelled during indexing".to_string()),
                ));
            }
        }

        // Flush remaining buffered items from this folder before awaiting walker completion.
        if is_cancelled(&cancel_flag, &control_rx) {
            progress.stage = "cancelled".to_string();
            return Ok(progress.to_event(
                "cancelled",
                Some("Scan cancelled during indexing".to_string()),
            ));
        }

        flush_stage1_batches(
            &db,
            &job.id,
            &mut pending_files,
            &mut pending_errors,
            &mut progress,
        )
        .await?;
        last_flush = Instant::now();
        manager.emit(progress.to_event("running", None));
        last_emit = Instant::now();

        let _ = walker_handle.await;
    }

    // Prune files that no longer exist on disk within this job's folders.
    if !wait_if_paused_or_cancelled(&cancel_flag, &mut control_rx).await {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event(
            "cancelled",
            Some("Scan cancelled before pruning stale entries".to_string()),
        ));
    }

    {
        let db_c = db.clone();
        let fids = folder_ids.clone();
        let seen = seen_paths;
        let cancel_c = cancel_flag.clone();
        let pruned = tokio::task::spawn_blocking(move || {
            db_c.prune_missing_files_for_folders_cancellable(&fids, &seen, &cancel_c)
        })
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;

        if pruned.is_none() || is_cancelled(&cancel_flag, &control_rx) {
            progress.stage = "cancelled".to_string();
            return Ok(progress.to_event(
                "cancelled",
                Some("Scan cancelled during indexing cleanup".to_string()),
            ));
        }
    }

    // =========================================================================
    // Stage 2a: Size Grouping -> Partial Hash (blake3: first 64KB + last 64KB)
    // =========================================================================
    if !wait_if_paused_or_cancelled(&cancel_flag, &mut control_rx).await {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event(
            "cancelled",
            Some("Scan cancelled before partial hashing".to_string()),
        ));
    }

    let partial_targets = {
        let db_c = db.clone();
        let fids = folder_ids.clone();
        tokio::task::spawn_blocking(move || db_c.list_files_needing_partial_hash(&fids))
            .await
            .map_err(|e| AppError::Internal(e.to_string()))??
    };

    if is_cancelled(&cancel_flag, &control_rx) {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event(
            "cancelled",
            Some("Scan cancelled before partial hashing".to_string()),
        ));
    }

    progress.stage = "partial_hashing".to_string();
    progress.files_processed = 0;
    progress.files_total = partial_targets.len() as u64;
    manager.emit(progress.to_event("running", Some("Computing partial blake3 hashes".to_string())));

    if !hash_candidates(
        &db,
        partial_targets,
        HashKind::Partial,
        throttle,
        &cancel_flag,
        &mut control_rx,
        &mut progress,
        &manager,
    )
    .await?
    {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event(
            "cancelled",
            Some("Scan cancelled during partial hashing".to_string()),
        ));
    }

    // =========================================================================
    // Stage 2b: Partial Hash Candidates -> Full SHA-256
    // =========================================================================
    if !wait_if_paused_or_cancelled(&cancel_flag, &mut control_rx).await {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event(
            "cancelled",
            Some("Scan cancelled before full hashing".to_string()),
        ));
    }

    let full_targets = {
        let db_c = db.clone();
        let fids = folder_ids.clone();
        tokio::task::spawn_blocking(move || db_c.list_files_needing_full_hash(&fids))
            .await
            .map_err(|e| AppError::Internal(e.to_string()))??
    };

    if is_cancelled(&cancel_flag, &control_rx) {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event(
            "cancelled",
            Some("Scan cancelled before full hashing".to_string()),
        ));
    }

    progress.stage = "full_hashing".to_string();
    progress.files_processed = 0;
    progress.files_total = full_targets.len() as u64;
    manager.emit(progress.to_event("running", Some("Computing full SHA-256 hashes".to_string())));

    if !hash_candidates(
        &db,
        full_targets,
        HashKind::FullSha256,
        throttle,
        &cancel_flag,
        &mut control_rx,
        &mut progress,
        &manager,
    )
    .await?
    {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event(
            "cancelled",
            Some("Scan cancelled during full hashing".to_string()),
        ));
    }

    // =========================================================================
    // Stage 3: Auto-Keep Engine
    // =========================================================================
    if !wait_if_paused_or_cancelled(&cancel_flag, &mut control_rx).await {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event(
            "cancelled",
            Some("Scan cancelled before Auto-Keep".to_string()),
        ));
    }

    progress.stage = "auto_keep".to_string();
    manager.emit(progress.to_event("running", Some("Evaluating Auto-Keep rules".to_string())));

    let groups_count_opt = {
        let db_c = db.clone();
        let fids = folder_ids.clone();
        let job_id = job.id.clone();
        let cancel_c = cancel_flag.clone();
        tokio::task::spawn_blocking(move || -> Result<Option<usize>, rusqlite::Error> {
            if cancel_c.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let candidates = db_c.list_exact_duplicate_candidates(&fids)?;
            if cancel_c.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let ignored = db_c.load_ignored_pairs()?;
            let Some(groups) =
                build_auto_keep_groups_cancellable(candidates, &ignored, &cancel_c)
            else {
                return Ok(None);
            };
            if cancel_c.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let count = db_c.replace_pending_duplicate_groups(&job_id, &groups)?;
            Ok(Some(count))
        })
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??
    };

    let Some(groups_count) = groups_count_opt else {
        progress.stage = "cancelled".to_string();
        return Ok(progress.to_event(
            "cancelled",
            Some("Scan cancelled during Auto-Keep grouping".to_string()),
        ));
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

enum HashWorkerOutcome {
    Computed(String),
    Failed(String),
    Cancelled,
}

async fn flush_hash_batch(
    db: &Database,
    kind: HashKind,
    pending: &mut Vec<HashBatchResult>,
    progress: &mut ScanProgress,
) -> Result<(), AppError> {
    if pending.is_empty() {
        return Ok(());
    }

    let batch = std::mem::take(pending);
    let db_c = db.clone();
    let jid = progress.job_id.clone();
    let is_full = matches!(kind, HashKind::FullSha256);

    let (processed, errors) = tokio::task::spawn_blocking(move || {
        db_c.apply_hash_results_batch(&jid, is_full, &batch, HASH_ERROR_LOG_LIMIT_PER_BATCH)
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??;

    progress.files_processed += processed;
    progress.errors_skipped += errors;
    Ok(())
}

fn push_hash_join_result(
    join_result: Result<(i64, String, HashWorkerOutcome), tokio::task::JoinError>,
    pending: &mut Vec<HashBatchResult>,
    progress: &mut ScanProgress,
) {
    match join_result {
        Ok((file_id, path, HashWorkerOutcome::Computed(hash))) => {
            pending.push(HashBatchResult {
                file_id,
                path,
                outcome: Ok(hash),
            });
        }
        Ok((file_id, path, HashWorkerOutcome::Failed(err_msg))) => {
            tracing::warn!(file_id, path = %path, error = %err_msg, "File hashing error isolated");
            pending.push(HashBatchResult {
                file_id,
                path,
                outcome: Err(err_msg),
            });
        }
        Ok((_, _, HashWorkerOutcome::Cancelled)) => {}
        Err(err) if err.is_cancelled() => {}
        Err(err) => {
            tracing::warn!(error = %err, "Hashing task join failed");
            progress.errors_skipped += 1;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn hash_candidates(
    db: &Database,
    targets: Vec<(i64, String)>,
    kind: HashKind,
    throttle: ThrottleConfig,
    cancel_flag: &Arc<AtomicBool>,
    control_rx: &mut watch::Receiver<ControlState>,
    progress: &mut ScanProgress,
    manager: &ScanManager,
) -> Result<bool, AppError> {
    if targets.is_empty() {
        return Ok(true);
    }

    let semaphore = Arc::new(Semaphore::new(throttle.concurrency.max(1)));
    let mut join_set: JoinSet<(i64, String, HashWorkerOutcome)> = JoinSet::new();
    let mut pending_results: Vec<HashBatchResult> = Vec::with_capacity(HASH_BATCH_SIZE);
    let mut last_flush = Instant::now();
    let mut last_emit = Instant::now();

    for (file_id, path) in targets {
        if !wait_if_paused_or_cancelled(cancel_flag, control_rx).await {
            join_set.abort_all();
            return Ok(false);
        }

        // Drain any already-completed tasks first to keep memory flat and events live.
        while let Some(res) = join_set.try_join_next() {
            push_hash_join_result(res, &mut pending_results, progress);
        }

        if pending_results.len() >= HASH_BATCH_SIZE || last_flush.elapsed() >= BATCH_FLUSH_INTERVAL {
            flush_hash_batch(db, kind, &mut pending_results, progress).await?;
            last_flush = Instant::now();
            if last_emit.elapsed() >= SSE_EMIT_INTERVAL {
                manager.emit(progress.to_event("running", None));
                last_emit = Instant::now();
            }
        }

        let mut cancel_watch = control_rx.clone();
        let permit = tokio::select! {
            biased;
            _ = wait_for_cancel(cancel_flag, &mut cancel_watch) => {
                join_set.abort_all();
                return Ok(false);
            }
            acquired = semaphore.clone().acquire_owned() => {
                acquired.map_err(|e| AppError::Internal(e.to_string()))?
            }
        };

        let pause = throttle.io_pause;
        let cancel_for_worker = cancel_flag.clone();
        let mut cancel_watch_task = control_rx.clone();
        join_set.spawn(async move {
            let _permit = permit;
            let path_for_hash = path.clone();
            let cancel_blocking = cancel_for_worker.clone();
            let hash_res = tokio::task::spawn_blocking(move || match kind {
                HashKind::Partial => {
                    compute_partial_hash_cancellable(Path::new(&path_for_hash), &cancel_blocking)
                }
                HashKind::FullSha256 => {
                    compute_full_sha256_cancellable(Path::new(&path_for_hash), &cancel_blocking)
                }
            })
            .await;

            if !pause.is_zero() && !cancel_for_worker.load(Ordering::Relaxed) {
                let _ = sleep_cancellable(pause, &cancel_for_worker, &mut cancel_watch_task).await;
            }

            let mapped = match hash_res {
                Ok(Ok(Some(h))) => HashWorkerOutcome::Computed(h),
                Ok(Ok(None)) => HashWorkerOutcome::Cancelled,
                Ok(Err(io_err)) => HashWorkerOutcome::Failed(io_err.to_string()),
                Err(join_err) => HashWorkerOutcome::Failed(join_err.to_string()),
            };
            (file_id, path, mapped)
        });
    }

    loop {
        if !wait_if_paused_or_cancelled(cancel_flag, control_rx).await {
            join_set.abort_all();
            return Ok(false);
        }

        let mut cancel_watch = control_rx.clone();
        let next_res = tokio::select! {
            biased;
            _ = wait_for_cancel(cancel_flag, &mut cancel_watch) => {
                join_set.abort_all();
                return Ok(false);
            }
            res = join_set.join_next() => res,
        };

        let Some(res) = next_res else {
            break;
        };

        push_hash_join_result(res, &mut pending_results, progress);

        if pending_results.len() >= HASH_BATCH_SIZE || last_flush.elapsed() >= BATCH_FLUSH_INTERVAL {
            flush_hash_batch(db, kind, &mut pending_results, progress).await?;
            last_flush = Instant::now();
            if last_emit.elapsed() >= SSE_EMIT_INTERVAL {
                manager.emit(progress.to_event("running", None));
                last_emit = Instant::now();
            }
        }
    }

    if is_cancelled(cancel_flag, control_rx) {
        return Ok(false);
    }

    flush_hash_batch(db, kind, &mut pending_results, progress).await?;
    manager.emit(progress.to_event("running", None));

    Ok(true)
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
    let never_cancelled = AtomicBool::new(false);
    build_auto_keep_groups_cancellable(candidates, ignored_pairs, &never_cancelled)
        .unwrap_or_default()
}

/// Cancellable variant of `build_auto_keep_groups` that checks `cancel` on every
/// candidate and group iteration, returning `None` immediately when cancelled.
pub fn build_auto_keep_groups_cancellable(
    candidates: Vec<CandidateFile>,
    ignored_pairs: &HashSet<(String, String)>,
    cancel: &AtomicBool,
) -> Option<Vec<NewDuplicateGroup>> {
    let mut by_hash: BTreeMap<(i64, String), Vec<CandidateFile>> = BTreeMap::new();
    for file in candidates {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        by_hash
            .entry((file.size, file.full_hash.clone()))
            .or_default()
            .push(file);
    }

    let mut groups = Vec::new();

    for ((file_size, full_hash), mut files) in by_hash {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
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

    Some(groups)
}

fn walk_folder(
    folder_id: i64,
    folder_path: &Path,
    quarantine_cmp: &Path,
    filter: &FileFilter,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<WalkMessage>,
) {
    if cancel.load(Ordering::Relaxed) {
        return;
    }

    if !folder_path.exists() {
        let _ = tx.blocking_send(WalkMessage::Error {
            folder_id,
            path: normalize_path_string(folder_path),
            error: format!("Scan folder does not exist: {}", folder_path.display()),
        });
        return;
    }

    let cancel_filter = cancel.clone();
    let walker = WalkDir::new(folder_path)
        .follow_links(false)
        .into_iter()
        .filter_entry(move |entry| {
            if cancel_filter.load(Ordering::Relaxed) {
                return false;
            }
            if entry.depth() == 0 {
                return true;
            }
            if let Some(name) = entry.file_name().to_str() {
                if is_excluded_os_name(name) {
                    return false;
                }
            }
            if entry.file_type().is_dir() {
                let entry_cmp = comparable_path(entry.path());
                if entry_cmp.starts_with(quarantine_cmp) {
                    return false;
                }
            }
            true
        });

    for entry_res in walker {
        if cancel.load(Ordering::Relaxed) {
            return;
        }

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
