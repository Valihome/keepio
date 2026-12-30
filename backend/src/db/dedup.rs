use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{unix_timestamp_secs, Database};

#[derive(Debug, Clone)]
pub struct IndexedFileInput {
    pub folder_id: i64,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
}

#[derive(Debug, Clone)]
pub struct IndexedErrorInput {
    pub folder_id: i64,
    pub path: String,
    pub error: String,
}

#[derive(Debug, Clone)]
pub struct HashBatchResult {
    pub file_id: i64,
    pub path: String,
    pub outcome: Result<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileUpsertOutcome {
    Unchanged { id: i64 },
    Updated { id: i64 },
    Inserted { id: i64 },
}

#[derive(Debug, Clone)]
pub struct FileLookupRecord {
    pub id: i64,
    pub path: String,
    pub mtime: i64,
    pub full_hash: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone)]
pub struct CandidateFile {
    pub id: i64,
    pub path: String,
    pub folder_id: i64,
    pub folder_path: String,
    pub priority: i64,
    pub is_read_only: bool,
    pub size: i64,
    pub mtime: i64,
    pub full_hash: String,
}

#[derive(Debug, Clone)]
pub struct NewDuplicateItem {
    pub file_id: i64,
    pub recommendation: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct NewDuplicateGroup {
    pub match_type: String,
    pub hash_signature: String,
    pub file_size: i64,
    pub reclaimable_bytes: i64,
    pub items: Vec<NewDuplicateItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateItemView {
    pub id: i64,
    pub file_id: i64,
    pub path: String,
    pub folder_id: Option<i64>,
    pub folder_path: Option<String>,
    pub is_read_only: bool,
    pub priority: i64,
    pub size: i64,
    pub mtime: i64,
    pub full_hash: Option<String>,
    pub file_status: String,
    pub recommendation: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateGroupView {
    pub id: i64,
    pub job_id: String,
    pub match_type: String,
    pub hash_signature: String,
    pub file_size: i64,
    pub item_count: i64,
    pub reclaimable_bytes: i64,
    pub status: String,
    pub items: Vec<DuplicateItemView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaginatedDuplicateGroups {
    pub job_id: String,
    pub page: u64,
    pub limit: u64,
    pub total: u64,
    pub total_pages: u64,
    pub groups: Vec<DuplicateGroupView>,
}

impl Database {
    /// Looks up a single indexed file strictly by its numeric SQLite `id`.
    /// Used by thumbnail generation to prevent path traversal from untrusted query inputs.
    pub fn get_file_by_id(&self, file_id: i64) -> Result<Option<FileLookupRecord>, rusqlite::Error> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, path, mtime, full_hash, status FROM files WHERE id = ?1",
                params![file_id],
                |row| {
                    Ok(FileLookupRecord {
                        id: row.get(0)?,
                        path: row.get(1)?,
                        mtime: row.get(2)?,
                        full_hash: row.get(3)?,
                        status: row.get(4)?,
                    })
                },
            )
            .optional()
        })
    }

    /// Incremental index diff: compares `(path, size, mtime)` with `files`.
    /// Unchanged `ok` rows preserve existing `partial_hash` and `full_hash`.
    pub fn upsert_indexed_file(
        &self,
        folder_id: i64,
        path: &str,
        size: i64,
        mtime: i64,
        now: i64,
    ) -> Result<FileUpsertOutcome, rusqlite::Error> {
        self.with_conn(|conn| {
            let existing: Option<(i64, i64, i64, String)> = conn
                .query_row(
                    "SELECT id, size, mtime, status FROM files WHERE path = ?1",
                    params![path],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()?;

            match existing {
                Some((id, old_size, old_mtime, old_status))
                    if old_size == size && old_mtime == mtime && old_status == "ok" =>
                {
                    conn.execute(
                        "UPDATE files SET folder_id = ?1, last_seen_at = ?2 WHERE id = ?3",
                        params![folder_id, now, id],
                    )?;
                    Ok(FileUpsertOutcome::Unchanged { id })
                }
                Some((id, _, _, _)) => {
                    conn.execute(
                        "UPDATE files
                         SET folder_id = ?1, size = ?2, mtime = ?3,
                             partial_hash = NULL, full_hash = NULL,
                             status = 'ok', error_message = NULL, last_seen_at = ?4
                         WHERE id = ?5",
                        params![folder_id, size, mtime, now, id],
                    )?;
                    Ok(FileUpsertOutcome::Updated { id })
                }
                None => {
                    conn.execute(
                        "INSERT INTO files (path, folder_id, size, mtime, status, last_seen_at)
                         VALUES (?1, ?2, ?3, ?4, 'ok', ?5)",
                        params![path, folder_id, size, mtime, now],
                    )?;
                    Ok(FileUpsertOutcome::Inserted {
                        id: conn.last_insert_rowid(),
                    })
                }
            }
        })
    }

    /// Isolates a per-file I/O or permission error by persisting `status = 'error'`.
    pub fn record_file_error(
        &self,
        folder_id: i64,
        path: &str,
        error_message: &str,
        now: i64,
    ) -> Result<i64, rusqlite::Error> {
        self.with_conn(|conn| {
            let existing: Option<i64> = conn
                .query_row(
                    "SELECT id FROM files WHERE path = ?1",
                    params![path],
                    |row| row.get(0),
                )
                .optional()?;

            if let Some(id) = existing {
                conn.execute(
                    "UPDATE files
                     SET folder_id = ?1, partial_hash = NULL, full_hash = NULL,
                         status = 'error', error_message = ?2, last_seen_at = ?3
                     WHERE id = ?4",
                    params![folder_id, error_message, now, id],
                )?;
                Ok(id)
            } else {
                conn.execute(
                    "INSERT INTO files (path, folder_id, size, mtime, status, error_message, last_seen_at)
                     VALUES (?1, ?2, 0, 0, 'error', ?3, ?4)",
                    params![path, folder_id, error_message, now],
                )?;
                Ok(conn.last_insert_rowid())
            }
        })
    }

    pub fn mark_file_error_by_id(
        &self,
        file_id: i64,
        error_message: &str,
    ) -> Result<(), rusqlite::Error> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE files
                 SET status = 'error', error_message = ?1, partial_hash = NULL, full_hash = NULL
                 WHERE id = ?2",
                params![error_message, file_id],
            )?;
            Ok(())
        })
    }

    /// Batched incremental index diff: upserts a short batch of indexed files inside
    /// one short SQLite transaction to avoid per-file lock contention on large/NAS scans.
    /// Returns `(total_scanned, unchanged_count)`.
    pub fn upsert_indexed_files_batch(
        &self,
        items: &[IndexedFileInput],
        now: i64,
    ) -> Result<(u64, u64), rusqlite::Error> {
        if items.is_empty() {
            return Ok((0, 0));
        }

        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut select_stmt =
                tx.prepare_cached("SELECT id, size, mtime, status FROM files WHERE path = ?1")?;
            let mut touch_stmt = tx.prepare_cached(
                "UPDATE files SET folder_id = ?1, last_seen_at = ?2 WHERE id = ?3",
            )?;
            let mut update_stmt = tx.prepare_cached(
                "UPDATE files
                 SET folder_id = ?1, size = ?2, mtime = ?3,
                     partial_hash = NULL, full_hash = NULL,
                     status = 'ok', error_message = NULL, last_seen_at = ?4
                 WHERE id = ?5",
            )?;
            let mut insert_stmt = tx.prepare_cached(
                "INSERT INTO files (path, folder_id, size, mtime, status, last_seen_at)
                 VALUES (?1, ?2, ?3, ?4, 'ok', ?5)",
            )?;

            let mut scanned = 0u64;
            let mut unchanged = 0u64;

            for item in items {
                let existing: Option<(i64, i64, i64, String)> = select_stmt
                    .query_row(params![&item.path], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                    })
                    .optional()?;

                match existing {
                    Some((id, old_size, old_mtime, old_status))
                        if old_size == item.size
                            && old_mtime == item.mtime
                            && old_status == "ok" =>
                    {
                        touch_stmt.execute(params![item.folder_id, now, id])?;
                        unchanged += 1;
                    }
                    Some((id, _, _, _)) => {
                        update_stmt.execute(params![
                            item.folder_id,
                            item.size,
                            item.mtime,
                            now,
                            id
                        ])?;
                    }
                    None => {
                        insert_stmt.execute(params![
                            &item.path,
                            item.folder_id,
                            item.size,
                            item.mtime,
                            now
                        ])?;
                    }
                }
                scanned += 1;
            }

            drop(select_stmt);
            drop(touch_stmt);
            drop(update_stmt);
            drop(insert_stmt);
            tx.commit()?;
            Ok((scanned, unchanged))
        })
    }

    /// Batched per-file I/O error persistence for Stage 1 indexing.
    /// Persists all error rows in `files` in a single short transaction and writes up to
    /// `log_limit` detailed `activity_logs` rows (plus a summary line if more occurred) so
    /// thousands of NAS permission errors never stall SQLite.
    pub fn record_file_errors_batch(
        &self,
        job_id: &str,
        errors: &[IndexedErrorInput],
        now: i64,
        log_limit: usize,
    ) -> Result<u64, rusqlite::Error> {
        if errors.is_empty() {
            return Ok(0);
        }

        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut select_stmt = tx.prepare_cached("SELECT id FROM files WHERE path = ?1")?;
            let mut update_stmt = tx.prepare_cached(
                "UPDATE files
                 SET folder_id = ?1, partial_hash = NULL, full_hash = NULL,
                     status = 'error', error_message = ?2, last_seen_at = ?3
                 WHERE id = ?4",
            )?;
            let mut insert_stmt = tx.prepare_cached(
                "INSERT INTO files (path, folder_id, size, mtime, status, error_message, last_seen_at)
                 VALUES (?1, ?2, 0, 0, 'error', ?3, ?4)",
            )?;
            let mut log_stmt = tx.prepare_cached(
                "INSERT INTO activity_logs (job_id, level, category, message, details, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;

            for (idx, item) in errors.iter().enumerate() {
                let existing: Option<i64> = select_stmt
                    .query_row(params![&item.path], |row| row.get(0))
                    .optional()?;

                if let Some(id) = existing {
                    update_stmt.execute(params![item.folder_id, &item.error, now, id])?;
                } else {
                    insert_stmt.execute(params![&item.path, item.folder_id, &item.error, now])?;
                }

                if idx < log_limit {
                    let details = format!("Cale: {}\nEroare: {}", item.path, item.error);
                    let _ = log_stmt.execute(params![
                        job_id,
                        "warn",
                        "scan",
                        "Fișier sau folder sărit la indexare (permisiuni / I/O)",
                        details,
                        now
                    ]);
                }
            }

            if errors.len() > log_limit {
                let suppressed = errors.len() - log_limit;
                let msg = format!(
                    "Alte {suppressed} erori I/O/permisiuni la indexare au fost izolate în acest lot"
                );
                let _ = log_stmt.execute(params![
                    job_id,
                    "warn",
                    "scan",
                    msg,
                    Option::<String>::None,
                    now
                ]);
            }

            drop(select_stmt);
            drop(update_stmt);
            drop(insert_stmt);
            drop(log_stmt);
            tx.commit()?;
            Ok(errors.len() as u64)
        })
    }

    /// Persists a short batch of partial or full hash outcomes (and any isolated hashing
    /// errors) inside a single SQLite transaction. Returns `(processed_ok, errors_skipped)`.
    pub fn apply_hash_results_batch(
        &self,
        job_id: &str,
        is_full_hash: bool,
        results: &[HashBatchResult],
        log_limit: usize,
    ) -> Result<(u64, u64), rusqlite::Error> {
        if results.is_empty() {
            return Ok((0, 0));
        }

        self.with_conn(|conn| {
            let now = unix_timestamp_secs();
            let tx = conn.transaction()?;
            let update_hash_sql = if is_full_hash {
                "UPDATE files SET full_hash = ?1 WHERE id = ?2"
            } else {
                "UPDATE files SET partial_hash = ?1 WHERE id = ?2"
            };
            let mut hash_stmt = tx.prepare_cached(update_hash_sql)?;
            let mut err_stmt = tx.prepare_cached(
                "UPDATE files
                 SET status = 'error', error_message = ?1, partial_hash = NULL, full_hash = NULL
                 WHERE id = ?2",
            )?;
            let mut log_stmt = tx.prepare_cached(
                "INSERT INTO activity_logs (job_id, level, category, message, details, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;

            let mut processed_ok = 0u64;
            let mut errors_skipped = 0u64;
            let mut logged_errors = 0usize;

            for item in results {
                match &item.outcome {
                    Ok(hash) => {
                        hash_stmt.execute(params![hash, item.file_id])?;
                        processed_ok += 1;
                    }
                    Err(err_msg) => {
                        err_stmt.execute(params![err_msg, item.file_id])?;
                        errors_skipped += 1;
                        if logged_errors < log_limit {
                            let details = format!("Cale: {}\nEroare: {}", item.path, err_msg);
                            let _ = log_stmt.execute(params![
                                job_id,
                                "error",
                                "scan",
                                "Fișier sărit la hashing (inaccesibil sau corupt)",
                                details,
                                now
                            ]);
                            logged_errors += 1;
                        }
                    }
                }
            }

            if (errors_skipped as usize) > log_limit {
                let suppressed = (errors_skipped as usize) - log_limit;
                let msg = format!(
                    "Alte {suppressed} erori la hashing au fost izolate în acest lot"
                );
                let _ = log_stmt.execute(params![
                    job_id,
                    "error",
                    "scan",
                    msg,
                    Option::<String>::None,
                    now
                ]);
            }

            drop(hash_stmt);
            drop(err_stmt);
            drop(log_stmt);
            tx.commit()?;
            Ok((processed_ok, errors_skipped))
        })
    }

    /// Removes stale index records belonging to `folder_ids` that are no longer on disk
    /// (excluding quarantined files).
    pub fn prune_missing_files_for_folders(
        &self,
        folder_ids: &[i64],
        seen_paths: &HashSet<String>,
    ) -> Result<usize, rusqlite::Error> {
        let never_cancelled = AtomicBool::new(false);
        Ok(self
            .prune_missing_files_for_folders_cancellable(folder_ids, seen_paths, &never_cancelled)?
            .unwrap_or(0))
    }

    /// Cancellable variant of `prune_missing_files_for_folders` that deletes stale rows in
    /// short batches and aborts promptly if `cancel` is set.
    pub fn prune_missing_files_for_folders_cancellable(
        &self,
        folder_ids: &[i64],
        seen_paths: &HashSet<String>,
        cancel: &AtomicBool,
    ) -> Result<Option<usize>, rusqlite::Error> {
        if folder_ids.is_empty() {
            return Ok(Some(0));
        }
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }

        let rows: Vec<(i64, String)> = self.with_conn(|conn| {
            let placeholders = build_placeholders(folder_ids.len());
            let sql = format!(
                "SELECT id, path FROM files WHERE folder_id IN ({placeholders}) AND status != 'quarantined'"
            );
            let mut stmt = conn.prepare(&sql)?;
            let collected = stmt
                .query_map(params_from_iter(folder_ids.iter().copied()), |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(collected)
        })?;

        let mut to_delete = Vec::new();
        for (id, path) in rows {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if !seen_paths.contains(&path) {
                to_delete.push(id);
            }
        }

        let mut removed = 0usize;
        for chunk in to_delete.chunks(200) {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            removed += self.with_conn(|conn| {
                let tx = conn.transaction()?;
                let mut del_stmt = tx.prepare_cached("DELETE FROM files WHERE id = ?1")?;
                for &id in chunk {
                    del_stmt.execute(params![id])?;
                }
                drop(del_stmt);
                tx.commit()?;
                Ok(chunk.len())
            })?;
        }

        Ok(Some(removed))
    }

    /// Stage 2a: finds `ok` files (`size > 0`) in `folder_ids` that share their exact `size`
    /// with at least one other file in this job and do not yet have a `partial_hash`.
    pub fn list_files_needing_partial_hash(
        &self,
        folder_ids: &[i64],
    ) -> Result<Vec<(i64, String)>, rusqlite::Error> {
        if folder_ids.is_empty() {
            return Ok(Vec::new());
        }

        self.with_conn(|conn| {
            let placeholders = build_placeholders(folder_ids.len());
            let sql = format!(
                "SELECT f.id, f.path
                 FROM files f
                 WHERE f.folder_id IN ({placeholders})
                   AND f.status = 'ok'
                   AND f.size > 0
                   AND f.partial_hash IS NULL
                   AND f.size IN (
                       SELECT size FROM files
                       WHERE folder_id IN ({placeholders})
                         AND status = 'ok'
                         AND size > 0
                       GROUP BY size
                       HAVING COUNT(*) > 1
                   )
                 ORDER BY f.size DESC, f.id ASC"
            );

            let mut all_params: Vec<i64> = Vec::with_capacity(folder_ids.len() * 2);
            all_params.extend_from_slice(folder_ids);
            all_params.extend_from_slice(folder_ids);

            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt
                .query_map(params_from_iter(all_params), |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;

            Ok(rows)
        })
    }

    pub fn set_file_partial_hash(
        &self,
        file_id: i64,
        partial_hash: &str,
    ) -> Result<(), rusqlite::Error> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE files SET partial_hash = ?1 WHERE id = ?2",
                params![partial_hash, file_id],
            )?;
            Ok(())
        })
    }

    /// Stage 2b: finds `ok` files (`size > 0`) in `folder_ids` that share `(size, partial_hash)`
    /// with at least one other file in this job and do not yet have a `full_hash`.
    pub fn list_files_needing_full_hash(
        &self,
        folder_ids: &[i64],
    ) -> Result<Vec<(i64, String)>, rusqlite::Error> {
        if folder_ids.is_empty() {
            return Ok(Vec::new());
        }

        self.with_conn(|conn| {
            let placeholders = build_placeholders(folder_ids.len());
            let sql = format!(
                "SELECT f.id, f.path
                 FROM files f
                 INNER JOIN (
                     SELECT size, partial_hash
                     FROM files
                     WHERE folder_id IN ({placeholders})
                       AND status = 'ok'
                       AND size > 0
                       AND partial_hash IS NOT NULL
                     GROUP BY size, partial_hash
                     HAVING COUNT(*) > 1
                 ) dup
                   ON dup.size = f.size AND dup.partial_hash = f.partial_hash
                 WHERE f.folder_id IN ({placeholders})
                   AND f.status = 'ok'
                   AND f.full_hash IS NULL
                 ORDER BY f.size DESC, f.id ASC"
            );

            let mut all_params: Vec<i64> = Vec::with_capacity(folder_ids.len() * 2);
            all_params.extend_from_slice(folder_ids);
            all_params.extend_from_slice(folder_ids);

            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt
                .query_map(params_from_iter(all_params), |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;

            Ok(rows)
        })
    }

    pub fn set_file_full_hash(
        &self,
        file_id: i64,
        full_hash: &str,
    ) -> Result<(), rusqlite::Error> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE files SET full_hash = ?1 WHERE id = ?2",
                params![full_hash, file_id],
            )?;
            Ok(())
        })
    }

    /// Stage 3 input: returns all `ok` files in `folder_ids` sharing an exact `(size, full_hash)`.
    pub fn list_exact_duplicate_candidates(
        &self,
        folder_ids: &[i64],
    ) -> Result<Vec<CandidateFile>, rusqlite::Error> {
        if folder_ids.is_empty() {
            return Ok(Vec::new());
        }

        self.with_conn(|conn| {
            let placeholders = build_placeholders(folder_ids.len());
            let sql = format!(
                "SELECT f.id, f.path, jf.id, jf.path, jf.priority, jf.is_read_only,
                        f.size, f.mtime, f.full_hash
                 FROM files f
                 INNER JOIN job_folders jf ON jf.id = f.folder_id
                 INNER JOIN (
                     SELECT size, full_hash
                     FROM files
                     WHERE folder_id IN ({placeholders})
                       AND status = 'ok'
                       AND size > 0
                       AND full_hash IS NOT NULL
                     GROUP BY size, full_hash
                     HAVING COUNT(*) > 1
                 ) dup
                   ON dup.size = f.size AND dup.full_hash = f.full_hash
                 WHERE f.folder_id IN ({placeholders})
                   AND f.status = 'ok'
                 ORDER BY f.full_hash ASC, jf.is_read_only DESC, jf.priority ASC, f.mtime ASC, f.path ASC"
            );

            let mut all_params: Vec<i64> = Vec::with_capacity(folder_ids.len() * 2);
            all_params.extend_from_slice(folder_ids);
            all_params.extend_from_slice(folder_ids);

            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt
                .query_map(params_from_iter(all_params), |row| {
                    let ro: i64 = row.get(5)?;
                    Ok(CandidateFile {
                        id: row.get(0)?,
                        path: row.get(1)?,
                        folder_id: row.get(2)?,
                        folder_path: row.get(3)?,
                        priority: row.get(4)?,
                        is_read_only: ro != 0,
                        size: row.get(6)?,
                        mtime: row.get(7)?,
                        full_hash: row.get(8)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;

            Ok(rows)
        })
    }

    pub fn load_ignored_pairs(&self) -> Result<HashSet<(String, String)>, rusqlite::Error> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT file_path_a, file_path_b FROM ignored_pairs")?;
            let pairs = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<HashSet<_>, _>>()?;
            Ok(pairs)
        })
    }

    /// Replaces all `pending` duplicate groups for `job_id` atomically with newly computed groups.
    pub fn replace_pending_duplicate_groups(
        &self,
        job_id: &str,
        groups: &[NewDuplicateGroup],
    ) -> Result<usize, rusqlite::Error> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "DELETE FROM duplicate_groups WHERE job_id = ?1 AND status = 'pending'",
                params![job_id],
            )?;

            for group in groups {
                tx.execute(
                    "INSERT INTO duplicate_groups
                     (job_id, match_type, hash_signature, file_size, item_count, reclaimable_bytes, status)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending')",
                    params![
                        job_id,
                        &group.match_type,
                        &group.hash_signature,
                        group.file_size,
                        group.items.len() as i64,
                        group.reclaimable_bytes
                    ],
                )?;
                let group_id = tx.last_insert_rowid();

                for item in &group.items {
                    tx.execute(
                        "INSERT INTO duplicate_items (group_id, file_id, recommendation, reason)
                         VALUES (?1, ?2, ?3, ?4)",
                        params![group_id, item.file_id, &item.recommendation, &item.reason],
                    )?;
                }
            }

            tx.commit()?;
            Ok(groups.len())
        })
    }

    pub fn list_duplicate_groups_paginated(
        &self,
        job_id: &str,
        page: u64,
        limit: u64,
        status: Option<&str>,
        sort: Option<&str>,
    ) -> Result<PaginatedDuplicateGroups, rusqlite::Error> {
        self.with_conn(|conn| {
            let page = page.max(1);
            let limit = limit.clamp(1, 200);
            let offset = (page - 1) * limit;

            let filter_status = match status {
                Some("all") | None => None,
                Some(s) => Some(s),
            };

            let order_clause = match sort {
                Some("size_asc") => "reclaimable_bytes ASC, file_size ASC, id ASC",
                Some("count_desc") => "item_count DESC, reclaimable_bytes DESC, id ASC",
                _ => "reclaimable_bytes DESC, file_size DESC, id ASC",
            };

            let total: u64 = if let Some(st) = filter_status {
                conn.query_row(
                    "SELECT COUNT(*) FROM duplicate_groups WHERE job_id = ?1 AND status = ?2",
                    params![job_id, st],
                    |row| row.get::<_, i64>(0),
                )? as u64
            } else {
                conn.query_row(
                    "SELECT COUNT(*) FROM duplicate_groups WHERE job_id = ?1",
                    params![job_id],
                    |row| row.get::<_, i64>(0),
                )? as u64
            };

            let (sql, query_params): (String, Vec<Value>) = if let Some(st) = filter_status {
                (
                    format!(
                        "SELECT id, job_id, match_type, hash_signature, file_size, item_count, reclaimable_bytes, status
                         FROM duplicate_groups
                         WHERE job_id = ?1 AND status = ?2
                         ORDER BY {order_clause}
                         LIMIT ?3 OFFSET ?4"
                    ),
                    vec![
                        Value::from(job_id.to_string()),
                        Value::from(st.to_string()),
                        Value::from(limit as i64),
                        Value::from(offset as i64),
                    ],
                )
            } else {
                (
                    format!(
                        "SELECT id, job_id, match_type, hash_signature, file_size, item_count, reclaimable_bytes, status
                         FROM duplicate_groups
                         WHERE job_id = ?1
                         ORDER BY {order_clause}
                         LIMIT ?2 OFFSET ?3"
                    ),
                    vec![
                        Value::from(job_id.to_string()),
                        Value::from(limit as i64),
                        Value::from(offset as i64),
                    ],
                )
            };

            let mut stmt = conn.prepare(&sql)?;
            let mut groups: Vec<DuplicateGroupView> = stmt
                .query_map(params_from_iter(query_params), |row| {
                    Ok(DuplicateGroupView {
                        id: row.get(0)?,
                        job_id: row.get(1)?,
                        match_type: row.get(2)?,
                        hash_signature: row.get(3)?,
                        file_size: row.get(4)?,
                        item_count: row.get(5)?,
                        reclaimable_bytes: row.get(6)?,
                        status: row.get(7)?,
                        items: Vec::new(),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;

            for group in &mut groups {
                group.items = load_duplicate_items(conn, group.id)?;
            }

            let total_pages = if total == 0 {
                0
            } else {
                total.div_ceil(limit)
            };

            Ok(PaginatedDuplicateGroups {
                job_id: job_id.to_string(),
                page,
                limit,
                total,
                total_pages,
                groups,
            })
        })
    }

    pub fn list_pending_duplicate_groups(
        &self,
        job_id: &str,
    ) -> Result<Vec<DuplicateGroupView>, rusqlite::Error> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, job_id, match_type, hash_signature, file_size, item_count, reclaimable_bytes, status
                 FROM duplicate_groups
                 WHERE job_id = ?1 AND status = 'pending'
                 ORDER BY reclaimable_bytes DESC, id ASC",
            )?;

            let mut groups: Vec<DuplicateGroupView> = stmt
                .query_map(params![job_id], |row| {
                    Ok(DuplicateGroupView {
                        id: row.get(0)?,
                        job_id: row.get(1)?,
                        match_type: row.get(2)?,
                        hash_signature: row.get(3)?,
                        file_size: row.get(4)?,
                        item_count: row.get(5)?,
                        reclaimable_bytes: row.get(6)?,
                        status: row.get(7)?,
                        items: Vec::new(),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;

            for group in &mut groups {
                group.items = load_duplicate_items(conn, group.id)?;
            }

            Ok(groups)
        })
    }

    pub fn get_duplicate_group(
        &self,
        group_id: i64,
    ) -> Result<Option<DuplicateGroupView>, rusqlite::Error> {
        self.with_conn(|conn| {
            let group = conn
                .query_row(
                    "SELECT id, job_id, match_type, hash_signature, file_size, item_count, reclaimable_bytes, status
                     FROM duplicate_groups WHERE id = ?1",
                    params![group_id],
                    |row| {
                        Ok(DuplicateGroupView {
                            id: row.get(0)?,
                            job_id: row.get(1)?,
                            match_type: row.get(2)?,
                            hash_signature: row.get(3)?,
                            file_size: row.get(4)?,
                            item_count: row.get(5)?,
                            reclaimable_bytes: row.get(6)?,
                            status: row.get(7)?,
                            items: Vec::new(),
                        })
                    },
                )
                .optional()?;

            match group {
                Some(mut group) => {
                    group.items = load_duplicate_items(conn, group.id)?;
                    Ok(Some(group))
                }
                None => Ok(None),
            }
        })
    }

    /// Marks `group_id` as `ignored` and records all unordered pairs `(path_a < path_b)`
    /// in `ignored_pairs`.
    pub fn ignore_duplicate_group(&self, group_id: i64) -> Result<Option<usize>, rusqlite::Error> {
        self.with_conn(|conn| {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM duplicate_groups WHERE id = ?1)",
                params![group_id],
                |row| row.get(0),
            )?;
            if !exists {
                return Ok(None);
            }

            let items = load_duplicate_items(conn, group_id)?;
            let now = unix_timestamp_secs();

            let tx = conn.transaction()?;
            let mut pairs_added = 0usize;

            for i in 0..items.len() {
                for j in (i + 1)..items.len() {
                    let (a, b) = canonical_pair(&items[i].path, &items[j].path);
                    let changed = tx.execute(
                        "INSERT OR IGNORE INTO ignored_pairs (file_path_a, file_path_b, created_at)
                         VALUES (?1, ?2, ?3)",
                        params![a, b, now],
                    )?;
                    pairs_added += changed;
                }
            }

            tx.execute(
                "UPDATE duplicate_groups SET status = 'ignored' WHERE id = ?1",
                params![group_id],
            )?;

            tx.commit()?;
            Ok(Some(pairs_added))
        })
    }
}

pub fn canonical_pair<'a>(path_1: &'a str, path_2: &'a str) -> (&'a str, &'a str) {
    if path_1 <= path_2 {
        (path_1, path_2)
    } else {
        (path_2, path_1)
    }
}

fn load_duplicate_items(
    conn: &Connection,
    group_id: i64,
) -> Result<Vec<DuplicateItemView>, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT di.id, di.file_id, f.path, f.folder_id, jf.path,
                COALESCE(jf.is_read_only, 0), COALESCE(jf.priority, 10),
                f.size, f.mtime, f.full_hash, f.status, di.recommendation, di.reason
         FROM duplicate_items di
         INNER JOIN files f ON f.id = di.file_id
         LEFT JOIN job_folders jf ON jf.id = f.folder_id
         WHERE di.group_id = ?1
         ORDER BY
             CASE WHEN di.recommendation = 'KEEP' THEN 0 ELSE 1 END,
             COALESCE(jf.is_read_only, 0) DESC,
             COALESCE(jf.priority, 10) ASC,
             f.mtime ASC,
             f.path ASC",
    )?;

    let items = stmt
        .query_map(params![group_id], |row| {
            let ro: i64 = row.get(5)?;
            Ok(DuplicateItemView {
                id: row.get(0)?,
                file_id: row.get(1)?,
                path: row.get(2)?,
                folder_id: row.get(3)?,
                folder_path: row.get(4)?,
                is_read_only: ro != 0,
                priority: row.get(6)?,
                size: row.get(7)?,
                mtime: row.get(8)?,
                full_hash: row.get(9)?,
                file_status: row.get(10)?,
                recommendation: row.get(11)?,
                reason: row.get(12)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(items)
}

fn build_placeholders(count: usize) -> String {
    vec!["?"; count].join(",")
}
