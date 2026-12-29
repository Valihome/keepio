use std::collections::HashMap;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{unix_timestamp_secs, Database};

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
    pub folders: Vec<JobFolder>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateJobInput {
    pub name: String,
    pub throttle_profile: Option<String>,
    pub scan_mode: Option<String>,
    pub quarantine_dir: String,
    pub folders: Vec<JobFolderInput>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateJobInput {
    pub name: Option<String>,
    pub throttle_profile: Option<String>,
    pub scan_mode: Option<String>,
    pub quarantine_dir: Option<String>,
    pub folders: Option<Vec<JobFolderInput>>,
}

impl Database {
    pub fn list_jobs(&self) -> Result<Vec<Job>, rusqlite::Error> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, throttle_profile, scan_mode, quarantine_dir, status, last_run_at, created_at
                 FROM jobs
                 ORDER BY created_at DESC, id ASC",
            )?;

            let mut jobs: Vec<Job> = stmt
                .query_map([], |row| {
                    Ok(Job {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        throttle_profile: row.get(2)?,
                        scan_mode: row.get(3)?,
                        quarantine_dir: row.get(4)?,
                        status: row.get(5)?,
                        last_run_at: row.get(6)?,
                        created_at: row.get(7)?,
                        folders: Vec::new(),
                    })
                })?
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

            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO jobs (id, name, throttle_profile, scan_mode, quarantine_dir, status, last_run_at, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'idle', NULL, ?6)",
                params![
                    &id,
                    input.name.trim(),
                    throttle_profile,
                    scan_mode,
                    input.quarantine_dir.trim(),
                    now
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

            let tx = conn.transaction()?;
            tx.execute(
                "UPDATE jobs
                 SET name = ?1, throttle_profile = ?2, scan_mode = ?3, quarantine_dir = ?4
                 WHERE id = ?5",
                params![name, throttle_profile, scan_mode, quarantine_dir, id],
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
}

fn get_job_from_conn(conn: &Connection, id: &str) -> Result<Option<Job>, rusqlite::Error> {
    let job = conn
        .query_row(
            "SELECT id, name, throttle_profile, scan_mode, quarantine_dir, status, last_run_at, created_at
             FROM jobs WHERE id = ?1",
            params![id],
            |row| {
                Ok(Job {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    throttle_profile: row.get(2)?,
                    scan_mode: row.get(3)?,
                    quarantine_dir: row.get(4)?,
                    status: row.get(5)?,
                    last_run_at: row.get(6)?,
                    created_at: row.get(7)?,
                    folders: Vec::new(),
                })
            },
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
