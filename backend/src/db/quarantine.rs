use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{unix_timestamp_secs, Database};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuarantineBatchSummary {
    pub id: String,
    pub job_id: Option<String>,
    pub files_count: i64,
    pub total_bytes: i64,
    pub quarantined_count: i64,
    pub restored_count: i64,
    pub purged_count: i64,
    pub created_at: i64,
    pub restored_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuarantineLogItem {
    pub id: i64,
    pub batch_id: String,
    pub file_id: Option<i64>,
    pub original_path: String,
    pub quarantine_path: String,
    pub restored_path: Option<String>,
    pub file_size: i64,
    pub full_hash: String,
    pub reason: String,
    pub status: String,
    pub moved_at: i64,
    pub restored_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuarantineBatchDetail {
    pub batch: QuarantineBatchSummary,
    pub page: u64,
    pub limit: u64,
    pub total: u64,
    pub total_pages: u64,
    pub items: Vec<QuarantineLogItem>,
}

#[derive(Debug, Clone)]
pub struct NewQuarantineEntry {
    pub file_id: Option<i64>,
    pub original_path: String,
    pub quarantine_path: String,
    pub file_size: i64,
    pub full_hash: String,
    pub reason: String,
}

impl Database {
    /// Persists a new quarantine batch, all moved file log records, updates `files.status`
    /// to `'quarantined'`, and marks resolved `duplicate_groups` in one transaction.
    pub fn record_quarantine_batch(
        &self,
        batch_id: &str,
        job_id: Option<&str>,
        entries: &[NewQuarantineEntry],
        resolved_group_ids: &[i64],
    ) -> Result<Vec<QuarantineLogItem>, rusqlite::Error> {
        self.with_conn(|conn| {
            let now = unix_timestamp_secs();
            let files_count = entries.len() as i64;
            let total_bytes: i64 = entries.iter().map(|e| e.file_size).sum();

            let tx = conn.transaction()?;

            tx.execute(
                "INSERT INTO quarantine_batches (id, job_id, files_count, total_bytes, created_at, restored_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
                params![batch_id, job_id, files_count, total_bytes, now],
            )?;

            let mut recorded = Vec::with_capacity(entries.len());

            for entry in entries {
                tx.execute(
                    "INSERT INTO quarantine_log
                     (batch_id, file_id, original_path, quarantine_path, restored_path,
                      file_size, full_hash, reason, status, moved_at, restored_at)
                     VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, 'quarantined', ?8, NULL)",
                    params![
                        batch_id,
                        entry.file_id,
                        &entry.original_path,
                        &entry.quarantine_path,
                        entry.file_size,
                        &entry.full_hash,
                        &entry.reason,
                        now
                    ],
                )?;
                let id = tx.last_insert_rowid();

                if let Some(fid) = entry.file_id {
                    tx.execute(
                        "UPDATE files SET status = 'quarantined' WHERE id = ?1",
                        params![fid],
                    )?;
                }

                recorded.push(QuarantineLogItem {
                    id,
                    batch_id: batch_id.to_string(),
                    file_id: entry.file_id,
                    original_path: entry.original_path.clone(),
                    quarantine_path: entry.quarantine_path.clone(),
                    restored_path: None,
                    file_size: entry.file_size,
                    full_hash: entry.full_hash.clone(),
                    reason: entry.reason.clone(),
                    status: "quarantined".to_string(),
                    moved_at: now,
                    restored_at: None,
                });
            }

            for &group_id in resolved_group_ids {
                tx.execute(
                    "UPDATE duplicate_groups SET status = 'resolved' WHERE id = ?1",
                    params![group_id],
                )?;
            }

            tx.commit()?;
            Ok(recorded)
        })
    }

    pub fn list_quarantine_batches(&self) -> Result<Vec<QuarantineBatchSummary>, rusqlite::Error> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT
                     qb.id,
                     qb.job_id,
                     qb.files_count,
                     qb.total_bytes,
                     COALESCE(SUM(CASE WHEN ql.status = 'quarantined' THEN 1 ELSE 0 END), 0),
                     COALESCE(SUM(CASE WHEN ql.status = 'restored' THEN 1 ELSE 0 END), 0),
                     COALESCE(SUM(CASE WHEN ql.status = 'purged' THEN 1 ELSE 0 END), 0),
                     qb.created_at,
                     qb.restored_at
                 FROM quarantine_batches qb
                 LEFT JOIN quarantine_log ql ON ql.batch_id = qb.id
                 GROUP BY qb.id
                 ORDER BY qb.created_at DESC, qb.id ASC",
            )?;

            let batches = stmt
                .query_map([], map_batch_summary)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(batches)
        })
    }

    pub fn get_quarantine_batch_detail(
        &self,
        batch_id: &str,
        page: u64,
        limit: u64,
        status: Option<&str>,
    ) -> Result<Option<QuarantineBatchDetail>, rusqlite::Error> {
        self.with_conn(|conn| {
            let Some(batch) = load_batch_summary(conn, batch_id)? else {
                return Ok(None);
            };

            let page = page.max(1);
            let limit = limit.clamp(1, 200);
            let offset = (page - 1) * limit;
            let filter_status = match status {
                Some("all") | None => None,
                Some(s) => Some(s),
            };

            let total: u64 = if let Some(st) = filter_status {
                conn.query_row(
                    "SELECT COUNT(*) FROM quarantine_log WHERE batch_id = ?1 AND status = ?2",
                    params![batch_id, st],
                    |row| row.get::<_, i64>(0),
                )? as u64
            } else {
                conn.query_row(
                    "SELECT COUNT(*) FROM quarantine_log WHERE batch_id = ?1",
                    params![batch_id],
                    |row| row.get::<_, i64>(0),
                )? as u64
            };

            let (sql, query_params): (&str, Vec<Value>) = if let Some(st) = filter_status {
                (
                    "SELECT id, batch_id, file_id, original_path, quarantine_path, restored_path,
                            file_size, full_hash, reason, status, moved_at, restored_at
                     FROM quarantine_log
                     WHERE batch_id = ?1 AND status = ?2
                     ORDER BY id ASC
                     LIMIT ?3 OFFSET ?4",
                    vec![
                        Value::from(batch_id.to_string()),
                        Value::from(st.to_string()),
                        Value::from(limit as i64),
                        Value::from(offset as i64),
                    ],
                )
            } else {
                (
                    "SELECT id, batch_id, file_id, original_path, quarantine_path, restored_path,
                            file_size, full_hash, reason, status, moved_at, restored_at
                     FROM quarantine_log
                     WHERE batch_id = ?1
                     ORDER BY id ASC
                     LIMIT ?2 OFFSET ?3",
                    vec![
                        Value::from(batch_id.to_string()),
                        Value::from(limit as i64),
                        Value::from(offset as i64),
                    ],
                )
            };

            let mut stmt = conn.prepare(sql)?;
            let items = stmt
                .query_map(params_from_iter(query_params), map_log_item)?
                .collect::<Result<Vec<_>, _>>()?;

            let total_pages = if total == 0 {
                0
            } else {
                total.div_ceil(limit)
            };

            Ok(Some(QuarantineBatchDetail {
                batch,
                page,
                limit,
                total,
                total_pages,
                items,
            }))
        })
    }

    pub fn list_quarantined_items_in_batch(
        &self,
        batch_id: &str,
    ) -> Result<Option<Vec<QuarantineLogItem>>, rusqlite::Error> {
        self.with_conn(|conn| {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM quarantine_batches WHERE id = ?1)",
                params![batch_id],
                |row| row.get(0),
            )?;
            if !exists {
                return Ok(None);
            }

            let mut stmt = conn.prepare(
                "SELECT id, batch_id, file_id, original_path, quarantine_path, restored_path,
                        file_size, full_hash, reason, status, moved_at, restored_at
                 FROM quarantine_log
                 WHERE batch_id = ?1 AND status = 'quarantined'
                 ORDER BY id ASC",
            )?;
            let items = stmt
                .query_map(params![batch_id], map_log_item)?
                .collect::<Result<Vec<_>, _>>()?;

            Ok(Some(items))
        })
    }

    pub fn get_quarantine_log_item(
        &self,
        log_id: i64,
    ) -> Result<Option<QuarantineLogItem>, rusqlite::Error> {
        self.with_conn(|conn| load_log_item(conn, log_id))
    }

    /// Persists a successful restore of a single `quarantine_log` entry, recording the
    /// actual `restored_path` (which may carry a `_1`/`_2` suffix on collision).
    pub fn mark_quarantine_item_restored(
        &self,
        log_id: i64,
        restored_path: &str,
    ) -> Result<QuarantineLogItem, rusqlite::Error> {
        self.with_conn(|conn| {
            let existing = load_log_item(conn, log_id)?
                .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            let now = unix_timestamp_secs();

            let tx = conn.transaction()?;
            tx.execute(
                "UPDATE quarantine_log
                 SET status = 'restored', restored_path = ?1, restored_at = ?2
                 WHERE id = ?3",
                params![restored_path, now, log_id],
            )?;

            if let Some(fid) = existing.file_id {
                if restored_path == existing.original_path {
                    tx.execute(
                        "UPDATE files SET status = 'ok' WHERE id = ?1",
                        params![fid],
                    )?;
                } else {
                    // A new file now occupies `original_path`; remove the stale quarantined index
                    // row so the next incremental scan indexes both files cleanly.
                    tx.execute(
                        "DELETE FROM files WHERE id = ?1 AND status = 'quarantined'",
                        params![fid],
                    )?;
                }
            }

            let remaining: i64 = tx.query_row(
                "SELECT COUNT(*) FROM quarantine_log
                 WHERE batch_id = ?1 AND status = 'quarantined'",
                params![&existing.batch_id],
                |row| row.get(0),
            )?;

            if remaining == 0 {
                tx.execute(
                    "UPDATE quarantine_batches SET restored_at = ?1 WHERE id = ?2",
                    params![now, &existing.batch_id],
                )?;
            }

            tx.commit()?;

            Ok(load_log_item(conn, log_id)?.expect("restored log item must exist"))
        })
    }
}

fn load_batch_summary(
    conn: &Connection,
    batch_id: &str,
) -> Result<Option<QuarantineBatchSummary>, rusqlite::Error> {
    conn.query_row(
        "SELECT
             qb.id,
             qb.job_id,
             qb.files_count,
             qb.total_bytes,
             COALESCE(SUM(CASE WHEN ql.status = 'quarantined' THEN 1 ELSE 0 END), 0),
             COALESCE(SUM(CASE WHEN ql.status = 'restored' THEN 1 ELSE 0 END), 0),
             COALESCE(SUM(CASE WHEN ql.status = 'purged' THEN 1 ELSE 0 END), 0),
             qb.created_at,
             qb.restored_at
         FROM quarantine_batches qb
         LEFT JOIN quarantine_log ql ON ql.batch_id = qb.id
         WHERE qb.id = ?1
         GROUP BY qb.id",
        params![batch_id],
        map_batch_summary,
    )
    .optional()
}

fn load_log_item(
    conn: &Connection,
    log_id: i64,
) -> Result<Option<QuarantineLogItem>, rusqlite::Error> {
    conn.query_row(
        "SELECT id, batch_id, file_id, original_path, quarantine_path, restored_path,
                file_size, full_hash, reason, status, moved_at, restored_at
         FROM quarantine_log
         WHERE id = ?1",
        params![log_id],
        map_log_item,
    )
    .optional()
}

fn map_batch_summary(row: &rusqlite::Row<'_>) -> Result<QuarantineBatchSummary, rusqlite::Error> {
    Ok(QuarantineBatchSummary {
        id: row.get(0)?,
        job_id: row.get(1)?,
        files_count: row.get(2)?,
        total_bytes: row.get(3)?,
        quarantined_count: row.get(4)?,
        restored_count: row.get(5)?,
        purged_count: row.get(6)?,
        created_at: row.get(7)?,
        restored_at: row.get(8)?,
    })
}

fn map_log_item(row: &rusqlite::Row<'_>) -> Result<QuarantineLogItem, rusqlite::Error> {
    Ok(QuarantineLogItem {
        id: row.get(0)?,
        batch_id: row.get(1)?,
        file_id: row.get(2)?,
        original_path: row.get(3)?,
        quarantine_path: row.get(4)?,
        restored_path: row.get(5)?,
        file_size: row.get(6)?,
        full_hash: row.get(7)?,
        reason: row.get(8)?,
        status: row.get(9)?,
        moved_at: row.get(10)?,
        restored_at: row.get(11)?,
    })
}
