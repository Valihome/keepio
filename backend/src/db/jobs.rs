use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{unix_timestamp_secs, Database};

/// Default local hour (0..=23) used for scheduled scans.
pub const DEFAULT_SCHEDULE_HOUR: u8 = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobFolder {
    pub id: i64,
    pub job_id: String,
    pub path: String,
    pub priority: i64,
    pub is_read_only: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct JobFolderInput {
    pub path: String,
    #[serde(default)]
    pub priority: Option<i64>,
    #[serde(default)]
    pub is_read_only: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub name: String,
    pub throttle_profile: String,
    pub scan_mode: String,
    pub quarantine_dir: String,
    pub status: String,
    pub last_run_at: Option<i64>,
    pub created_at: i64,
    pub include_extensions: Option<String>,
    pub exclude_extensions: Option<String>,
    pub min_file_size_bytes: i64,
    pub schedule_cron: Option<String>,
    pub schedule_hour: u8,
    pub last_scheduled_run_at: Option<String>,
    pub folders: Vec<JobFolder>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CreateJobInput {
    pub name: String,
    #[serde(default)]
    pub throttle_profile: Option<String>,
    #[serde(default)]
    pub scan_mode: Option<String>,
    pub quarantine_dir: String,
    pub folders: Vec<JobFolderInput>,
    #[serde(default)]
    pub include_extensions: Option<String>,
    #[serde(default)]
    pub exclude_extensions: Option<String>,
    #[serde(default)]
    pub min_file_size_bytes: Option<i64>,
    #[serde(default)]
    pub schedule_cron: Option<String>,
    #[serde(default)]
    pub schedule_hour: Option<i64>,
}

fn deserialize_double_option<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateJobInput {
    pub name: Option<String>,
    pub throttle_profile: Option<String>,
    pub scan_mode: Option<String>,
    pub quarantine_dir: Option<String>,
    pub folders: Option<Vec<JobFolderInput>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub include_extensions: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub exclude_extensions: Option<Option<String>>,
    #[serde(default)]
    pub min_file_size_bytes: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub schedule_cron: Option<Option<String>>,
    #[serde(default)]
    pub schedule_hour: Option<i64>,
}

/// Normalizes a comma-separated list of file extensions:
/// - splits by `,`
/// - trims whitespace and strips any leading `.`
/// - converts to ASCII lowercase
/// - deduplicates while preserving order
/// - validates against path separators / invalid tokens
///
/// Returns `Ok(None)` when the input is absent or contains no non-empty extensions.
pub fn normalize_extension_list(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };

    let mut seen = HashSet::new();
    let mut normalized = Vec::new();

    for part in raw.split(',') {
        let token = part.trim().trim_start_matches('.').to_ascii_lowercase();
        if token.is_empty() {
            continue;
        }
        if token.ends_with('.')
            || token.contains("..")
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            return Err(format!(
                "Invalid extension entry '{part}': use comma-separated extensions such as 'jpg,png,mp4'"
            ));
        }
        if seen.insert(token.clone()) {
            normalized.push(token);
        }
    }

    if normalized.is_empty() {
        Ok(None)
    } else {
        Ok(Some(normalized.join(",")))
    }
}

/// Normalizes and validates `schedule_cron` (`daily`, `weekly`, `monthly`, or `None` for manual).
pub fn normalize_schedule_cron(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };

    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Ok(None);
    }

    match trimmed.as_str() {
        "daily" | "weekly" | "monthly" => Ok(Some(trimmed)),
        _ => Err(
            "Invalid 'schedule_cron': supported values are 'daily', 'weekly', 'monthly', or null"
                .to_string(),
        ),
    }
}

/// Parses a persisted comma-separated extension string into a normalized list of tokens.
pub fn parse_normalized_extensions(raw: Option<&str>) -> Vec<String> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    raw.split(',')
        .map(|part| part.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|token| !token.is_empty())
        .collect()
}

impl Database {
    pub fn list_jobs(&self) -> Result<Vec<Job>, rusqlite::Error> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, throttle_profile, scan_mode, quarantine_dir, status, last_run_at, created_at,
                        include_extensions, exclude_extensions, min_file_size_bytes,
                        schedule_cron, schedule_hour, last_scheduled_run_at
                 FROM jobs
                 ORDER BY created_at DESC, id ASC",
            )?;

            let mut jobs: Vec<Job> = stmt
                .query_map([], map_job_row)?
                .collect::<Result<Vec<_>, _>>()?;

            for job in &mut jobs {
                job.folders = load_job_folders(conn, &job.id)?;
            }

            Ok(jobs)
        })
    }

    pub fn get_job(&self, id: &str) -> Result<Option<Job>, rusqlite::Error> {
        self.with_conn(|conn| get_job_from_conn(conn, id))
    }

    pub fn create_job(&self, input: &CreateJobInput) -> Result<Job, rusqlite::Error> {
        self.with_conn(|conn| {
            let id = Uuid::new_v4().to_string();
            let now = unix_timestamp_secs();
            let throttle_profile = input
                .throttle_profile
                .as_deref()
                .unwrap_or("silent");
            let scan_mode = input.scan_mode.as_deref().unwrap_or("exact");
            let include_extensions = normalize_extension_list(input.include_extensions.as_deref())
                .unwrap_or(None);
            let exclude_extensions = normalize_extension_list(input.exclude_extensions.as_deref())
                .unwrap_or(None);
            let min_file_size_bytes = input.min_file_size_bytes.unwrap_or(0).max(0);
            let schedule_cron =
                normalize_schedule_cron(input.schedule_cron.as_deref()).unwrap_or(None);
            let schedule_hour = input
                .schedule_hour
                .map(|h| h.clamp(0, 23))
                .unwrap_or(i64::from(DEFAULT_SCHEDULE_HOUR));

            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO jobs (
                     id, name, throttle_profile, scan_mode, quarantine_dir, status, last_run_at, created_at,
                     include_extensions, exclude_extensions, min_file_size_bytes,
                     schedule_cron, schedule_hour, last_scheduled_run_at
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, 'idle', NULL, ?6, ?7, ?8, ?9, ?10, ?11, NULL)",
                params![
                    &id,
                    input.name.trim(),
                    throttle_profile,
                    scan_mode,
                    input.quarantine_dir.trim(),
                    now,
                    include_extensions,
                    exclude_extensions,
                    min_file_size_bytes,
                    schedule_cron,
                    schedule_hour,
                ],
            )?;

            for folder in &input.folders {
                let priority = folder.priority.unwrap_or(10);
                let is_read_only = if folder.is_read_only.unwrap_or(false) { 1 } else { 0 };
                tx.execute(
                    "INSERT INTO job_folders (job_id, path, priority, is_read_only)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![&id, folder.path.trim(), priority, is_read_only],
                )?;
            }

            tx.commit()?;
            Ok(get_job_from_conn(conn, &id)?.expect("newly created job must exist"))
        })
    }

    pub fn update_job(&self, id: &str, input: &UpdateJobInput) -> Result<Option<Job>, rusqlite::Error> {
        self.with_conn(|conn| {
            let Some(existing) = get_job_from_conn(conn, id)? else {
                return Ok(None);
            };

            let name = input
                .name
                .as_deref()
                .map(str::trim)
                .unwrap_or(&existing.name);
            let throttle_profile = input
                .throttle_profile
                .as_deref()
                .unwrap_or(&existing.throttle_profile);
            let scan_mode = input
                .scan_mode
                .as_deref()
                .unwrap_or(&existing.scan_mode);
            let quarantine_dir = input
                .quarantine_dir
                .as_deref()
                .map(str::trim)
                .unwrap_or(&existing.quarantine_dir);

            let include_extensions = match &input.include_extensions {
                Some(raw) => normalize_extension_list(raw.as_deref()).unwrap_or(None),
                None => existing.include_extensions.clone(),
            };
            let exclude_extensions = match &input.exclude_extensions {
                Some(raw) => normalize_extension_list(raw.as_deref()).unwrap_or(None),
                None => existing.exclude_extensions.clone(),
            };
            let min_file_size_bytes = input
                .min_file_size_bytes
                .map(|v| v.max(0))
                .unwrap_or(existing.min_file_size_bytes);
            let schedule_cron = match &input.schedule_cron {
                Some(raw) => normalize_schedule_cron(raw.as_deref()).unwrap_or(None),
                None => existing.schedule_cron.clone(),
            };
            let schedule_hour = input
                .schedule_hour
                .map(|h| h.clamp(0, 23))
                .unwrap_or(i64::from(existing.schedule_hour));

            let tx = conn.transaction()?;
            tx.execute(
                "UPDATE jobs
                 SET name = ?1,
                     throttle_profile = ?2,
                     scan_mode = ?3,
                     quarantine_dir = ?4,
                     include_extensions = ?5,
                     exclude_extensions = ?6,
                     min_file_size_bytes = ?7,
                     schedule_cron = ?8,
                     schedule_hour = ?9
                 WHERE id = ?10",
                params![
                    name,
                    throttle_profile,
                    scan_mode,
                    quarantine_dir,
                    include_extensions,
                    exclude_extensions,
                    min_file_size_bytes,
                    schedule_cron,
                    schedule_hour,
                    id
                ],
            )?;

            if let Some(ref new_folders) = input.folders {
                let mut existing_by_path: HashMap<String, i64> = existing
                    .folders
                    .iter()
                    .map(|f| (f.path.clone(), f.id))
                    .collect();

                for folder in new_folders {
                    let trimmed_path = folder.path.trim();
                    let priority = folder.priority.unwrap_or(10);
                    let is_read_only = if folder.is_read_only.unwrap_or(false) { 1 } else { 0 };

                    if let Some(existing_id) = existing_by_path.remove(trimmed_path) {
                        tx.execute(
                            "UPDATE job_folders SET priority = ?1, is_read_only = ?2 WHERE id = ?3",
                            params![priority, is_read_only, existing_id],
                        )?;
                    } else {
                        tx.execute(
                            "INSERT INTO job_folders (job_id, path, priority, is_read_only)
                             VALUES (?1, ?2, ?3, ?4)",
                            params![id, trimmed_path, priority, is_read_only],
                        )?;
                    }
                }

                for removed_id in existing_by_path.into_values() {
                    tx.execute("DELETE FROM job_folders WHERE id = ?1", params![removed_id])?;
                }
            }

            tx.commit()?;
            get_job_from_conn(conn, id)
        })
    }

    pub fn delete_job(&self, id: &str) -> Result<bool, rusqlite::Error> {
        self.with_conn(|conn| {
            let affected = conn.execute("DELETE FROM jobs WHERE id = ?1", params![id])?;
            Ok(affected > 0)
        })
    }

    pub fn set_job_status(
        &self,
        id: &str,
        status: &str,
        update_last_run: bool,
    ) -> Result<bool, rusqlite::Error> {
        self.with_conn(|conn| {
            let affected = if update_last_run {
                let now = unix_timestamp_secs();
                conn.execute(
                    "UPDATE jobs SET status = ?1, last_run_at = ?2 WHERE id = ?3",
                    params![status, now, id],
                )?
            } else {
                conn.execute(
                    "UPDATE jobs SET status = ?1 WHERE id = ?2",
                    params![status, id],
                )?
            };
            Ok(affected > 0)
        })
    }

    pub fn set_job_last_scheduled_run_at(
        &self,
        id: &str,
        iso_timestamp: &str,
    ) -> Result<bool, rusqlite::Error> {
        self.with_conn(|conn| {
            let affected = conn.execute(
                "UPDATE jobs SET last_scheduled_run_at = ?1 WHERE id = ?2",
                params![iso_timestamp, id],
            )?;
            Ok(affected > 0)
        })
    }
}

fn map_job_row(row: &rusqlite::Row<'_>) -> Result<Job, rusqlite::Error> {
    let raw_hour: i64 = row.get(12)?;
    let schedule_hour = raw_hour.clamp(0, 23) as u8;
    Ok(Job {
        id: row.get(0)?,
        name: row.get(1)?,
        throttle_profile: row.get(2)?,
        scan_mode: row.get(3)?,
        quarantine_dir: row.get(4)?,
        status: row.get(5)?,
        last_run_at: row.get(6)?,
        created_at: row.get(7)?,
        include_extensions: row.get(8)?,
        exclude_extensions: row.get(9)?,
        min_file_size_bytes: row.get(10)?,
        schedule_cron: row.get(11)?,
        schedule_hour,
        last_scheduled_run_at: row.get(13)?,
        folders: Vec::new(),
    })
}

fn get_job_from_conn(conn: &Connection, id: &str) -> Result<Option<Job>, rusqlite::Error> {
    let job = conn
        .query_row(
            "SELECT id, name, throttle_profile, scan_mode, quarantine_dir, status, last_run_at, created_at,
                    include_extensions, exclude_extensions, min_file_size_bytes,
                    schedule_cron, schedule_hour, last_scheduled_run_at
             FROM jobs WHERE id = ?1",
            params![id],
            map_job_row,
        )
        .optional()?;

    match job {
        Some(mut job) => {
            job.folders = load_job_folders(conn, &job.id)?;
            Ok(Some(job))
        }
        None => Ok(None),
    }
}

fn load_job_folders(conn: &Connection, job_id: &str) -> Result<Vec<JobFolder>, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT id, job_id, path, priority, is_read_only
         FROM job_folders
         WHERE job_id = ?1
         ORDER BY is_read_only DESC, priority ASC, id ASC",
    )?;

    let folders = stmt
        .query_map(params![job_id], |row| {
            let ro: i64 = row.get(4)?;
            Ok(JobFolder {
                id: row.get(0)?,
                job_id: row.get(1)?,
                path: row.get(2)?,
                priority: row.get(3)?,
                is_read_only: ro != 0,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(folders)
}
