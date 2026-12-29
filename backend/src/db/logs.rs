use rusqlite::{params, params_from_iter, types::Value};
use serde::{Deserialize, Serialize};

use super::{unix_timestamp_secs, Database};

/// Maximum number of `activity_logs` rows retained during automatic pruning.
pub const ACTIVITY_LOG_MAX_ROWS: usize = 10_000;
const SECS_PER_DAY: i64 = 86_400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityLog {
    pub id: i64,
    pub job_id: Option<String>,
    pub level: String,
    pub category: String,
    pub message: String,
    pub details: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaginatedActivityLogs {
    pub page: u64,
    pub limit: u64,
    pub total: u64,
    pub total_pages: u64,
    pub warn_count: u64,
    pub error_count: u64,
    pub logs: Vec<ActivityLog>,
}

impl Database {
    /// Inserts a new user-facing activity log entry into SQLite.
    pub fn insert_activity_log(
        &self,
        job_id: Option<&str>,
        level: &str,
        category: &str,
        message: &str,
        details: Option<&str>,
    ) -> Result<ActivityLog, rusqlite::Error> {
        self.with_conn(|conn| {
            let now = unix_timestamp_secs();
            conn.execute(
                "INSERT INTO activity_logs (job_id, level, category, message, details, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![job_id, level, category, message, details, now],
            )?;
            let id = conn.last_insert_rowid();
            Ok(ActivityLog {
                id,
                job_id: job_id.map(ToOwned::to_owned),
                level: level.to_string(),
                category: category.to_string(),
                message: message.to_string(),
                details: details.map(ToOwned::to_owned),
                created_at: now,
            })
        })
    }

    /// Best-effort helper that records an activity log without failing the caller's workflow.
    pub fn log_activity(
        &self,
        job_id: Option<&str>,
        level: &str,
        category: &str,
        message: &str,
        details: Option<&str>,
    ) {
        if let Err(err) = self.insert_activity_log(job_id, level, category, message, details) {
            tracing::warn!(error = %err, "Failed to persist activity log entry");
        }
    }

    /// Lists activity logs paginated, ordered newest-first (`created_at DESC, id DESC`),
    /// with optional filters by `levels` (one or more), `job_id`, and `category`.
    pub fn list_activity_logs(
        &self,
        page: u64,
        limit: u64,
        levels: &[String],
        job_id: Option<&str>,
        category: Option<&str>,
    ) -> Result<PaginatedActivityLogs, rusqlite::Error> {
        self.with_conn(|conn| {
            let page = page.max(1);
            let limit = limit.clamp(1, 200);
            let offset = (page - 1) * limit;

            let mut where_clauses: Vec<String> = Vec::new();
            let mut filter_params: Vec<Value> = Vec::new();

            if !levels.is_empty() {
                let placeholders: Vec<&str> = levels.iter().map(|_| "?").collect();
                where_clauses.push(format!("level IN ({})", placeholders.join(",")));
                for lvl in levels {
                    filter_params.push(Value::from(lvl.clone()));
                }
            }

            if let Some(jid) = job_id {
                where_clauses.push("job_id = ?".to_string());
                filter_params.push(Value::from(jid.to_string()));
            }

            if let Some(cat) = category {
                where_clauses.push("category = ?".to_string());
                filter_params.push(Value::from(cat.to_string()));
            }

            let where_sql = if where_clauses.is_empty() {
                String::new()
            } else {
                format!("WHERE {}", where_clauses.join(" AND "))
            };

            let count_sql = format!("SELECT COUNT(*) FROM activity_logs {where_sql}");
            let total: u64 = conn.query_row(
                &count_sql,
                params_from_iter(filter_params.iter().cloned()),
                |row| row.get::<_, i64>(0),
            )? as u64;

            let (warn_count, error_count): (u64, u64) = conn.query_row(
                "SELECT
                     COALESCE(SUM(CASE WHEN level = 'warn' THEN 1 ELSE 0 END), 0),
                     COALESCE(SUM(CASE WHEN level = 'error' THEN 1 ELSE 0 END), 0)
                 FROM activity_logs",
                [],
                |row| Ok((row.get::<_, i64>(0)? as u64, row.get::<_, i64>(1)? as u64)),
            )?;

            let mut page_params = filter_params;
            page_params.push(Value::from(limit as i64));
            page_params.push(Value::from(offset as i64));

            let list_sql = format!(
                "SELECT id, job_id, level, category, message, details, created_at
                 FROM activity_logs
                 {where_sql}
                 ORDER BY created_at DESC, id DESC
                 LIMIT ? OFFSET ?"
            );

            let mut stmt = conn.prepare(&list_sql)?;
            let logs = stmt
                .query_map(params_from_iter(page_params), |row| {
                    Ok(ActivityLog {
                        id: row.get(0)?,
                        job_id: row.get(1)?,
                        level: row.get(2)?,
                        category: row.get(3)?,
                        message: row.get(4)?,
                        details: row.get(5)?,
                        created_at: row.get(6)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let total_pages = if total == 0 {
                0
            } else {
                total.div_ceil(limit)
            };

            Ok(PaginatedActivityLogs {
                page,
                limit,
                total,
                total_pages,
                warn_count,
                error_count,
                logs,
            })
        })
    }

    /// Deletes all entries from `activity_logs` (or only for a specific `job_id` if given).
    pub fn clear_activity_logs(&self, job_id: Option<&str>) -> Result<u64, rusqlite::Error> {
        self.with_conn(|conn| {
            let affected = if let Some(jid) = job_id {
                conn.execute("DELETE FROM activity_logs WHERE job_id = ?1", params![jid])?
            } else {
                conn.execute("DELETE FROM activity_logs", [])?
            };
            Ok(affected as u64)
        })
    }

    /// Runs automatic retention pruning exclusively on `activity_logs` using the persisted
    /// `log_retention_days` setting and the 10,000-row ceiling. Never touches `quarantine_log`.
    pub fn prune_activity_logs(&self) -> Result<u64, rusqlite::Error> {
        let retention_days = self.get_settings()?.log_retention_days;
        self.prune_activity_logs_with_limits(retention_days, ACTIVITY_LOG_MAX_ROWS)
    }

    /// Removes `activity_logs` entries older than `retention_days` and trims older rows
    /// beyond `max_rows` (keeping the newest rows by `created_at DESC, id DESC`).
    /// Never modifies `quarantine_log` or `quarantine_batches`.
    pub fn prune_activity_logs_with_limits(
        &self,
        retention_days: u32,
        max_rows: usize,
    ) -> Result<u64, rusqlite::Error> {
        self.with_conn(|conn| {
            let now = unix_timestamp_secs();
            let cutoff = now.saturating_sub(i64::from(retention_days) * SECS_PER_DAY);

            let tx = conn.transaction()?;
            let deleted_old = tx.execute(
                "DELETE FROM activity_logs WHERE created_at < ?1",
                params![cutoff],
            )?;

            let deleted_excess = tx.execute(
                "DELETE FROM activity_logs
                 WHERE id NOT IN (
                     SELECT id FROM activity_logs
                     ORDER BY created_at DESC, id DESC
                     LIMIT ?1
                 )",
                params![max_rows as i64],
            )?;

            tx.commit()?;
            Ok((deleted_old + deleted_excess) as u64)
        })
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::params;

    use super::SECS_PER_DAY;
    use crate::db::quarantine::NewQuarantineEntry;
    use crate::db::{unix_timestamp_secs, Database};

    #[test]
    fn prune_removes_expired_and_excess_activity_logs_without_touching_quarantine_log() {
        let db = Database::open_in_memory().expect("open in-memory db");
        let now = unix_timestamp_secs();

        // Seed a quarantine batch + quarantine_log entry dated 400 days ago.
        db.record_quarantine_batch(
            "batch-old-1",
            None,
            &[NewQuarantineEntry {
                file_id: None,
                original_path: "/archive/photo.jpg".to_string(),
                quarantine_path: "/q/batch-old-1/photo.jpg".to_string(),
                file_size: 4096,
                full_hash: "abc123".to_string(),
                reason: "Duplicate".to_string(),
            }],
            &[],
        )
        .expect("record quarantine batch");

        db.with_conn(|conn| {
            let very_old = now - 400 * SECS_PER_DAY;
            conn.execute(
                "UPDATE quarantine_log SET moved_at = ?1 WHERE batch_id = 'batch-old-1'",
                params![very_old],
            )?;

            // Insert 3 expired activity logs (45 days old) and 6 recent logs (1..6 mins ago).
            for i in 0..3 {
                conn.execute(
                    "INSERT INTO activity_logs (job_id, level, category, message, details, created_at)
                     VALUES (NULL, 'info', 'scan', ?1, NULL, ?2)",
                    params![format!("old-{i}"), now - 45 * SECS_PER_DAY - i],
                )?;
            }
            for i in 0..6 {
                conn.execute(
                    "INSERT INTO activity_logs (job_id, level, category, message, details, created_at)
                     VALUES (NULL, 'info', 'scan', ?1, NULL, ?2)",
                    params![format!("recent-{i}"), now - (60 * (6 - i))],
                )?;
            }
            Ok(())
        })
        .expect("seed old and recent logs");

        // Retain 30 days and at most 4 newest rows.
        let deleted = db
            .prune_activity_logs_with_limits(30, 4)
            .expect("prune activity logs");
        assert_eq!(deleted, 5, "3 expired + 2 excess recent rows should be pruned");

        let remaining = db
            .list_activity_logs(1, 20, &[], None, None)
            .expect("list remaining logs");
        assert_eq!(remaining.total, 4);
        let messages: Vec<&str> = remaining.logs.iter().map(|l| l.message.as_str()).collect();
        assert_eq!(
            messages,
            vec!["recent-5", "recent-4", "recent-3", "recent-2"]
        );

        // Verify quarantine_log was NEVER touched.
        let batch = db
            .get_quarantine_batch_detail("batch-old-1", 1, 10, Some("all"))
            .expect("load quarantine batch")
            .expect("batch must still exist");
        assert_eq!(batch.total, 1);
        assert_eq!(batch.items[0].original_path, "/archive/photo.jpg");
    }
}
