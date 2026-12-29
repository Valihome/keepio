use rusqlite::{params, Connection};

use super::{
    unix_timestamp_secs, DEFAULT_LANGUAGE, DEFAULT_LOG_RETENTION_DAYS, DEFAULT_THEME,
    DEFAULT_THROTTLE_PROFILE,
};

struct Migration {
    version: i64,
    name: &'static str,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "initial_schema",
    sql: r#"
CREATE TABLE IF NOT EXISTS settings (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS jobs (
    id                 TEXT PRIMARY KEY,
    name               TEXT NOT NULL,
    throttle_profile   TEXT NOT NULL DEFAULT 'silent',
    scan_mode          TEXT NOT NULL DEFAULT 'exact',
    quarantine_dir     TEXT NOT NULL,
    status             TEXT NOT NULL DEFAULT 'idle',
    last_run_at        INTEGER,
    created_at         INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS job_folders (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id             TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    path               TEXT NOT NULL,
    priority           INTEGER NOT NULL DEFAULT 10,
    is_read_only       INTEGER NOT NULL DEFAULT 0,
    UNIQUE(job_id, path)
);

CREATE TABLE IF NOT EXISTS files (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    path               TEXT NOT NULL UNIQUE,
    folder_id          INTEGER REFERENCES job_folders(id) ON DELETE SET NULL,
    size               INTEGER NOT NULL,
    mtime              INTEGER NOT NULL,
    partial_hash       TEXT,
    full_hash          TEXT,
    status             TEXT NOT NULL DEFAULT 'ok',
    error_message      TEXT,
    last_seen_at       INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_files_size
    ON files(size) WHERE status = 'ok';
CREATE INDEX IF NOT EXISTS idx_files_partial_hash
    ON files(partial_hash) WHERE partial_hash IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_files_full_hash
    ON files(full_hash) WHERE full_hash IS NOT NULL;

CREATE TABLE IF NOT EXISTS duplicate_groups (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id             TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    match_type         TEXT NOT NULL DEFAULT 'exact',
    hash_signature     TEXT NOT NULL,
    file_size          INTEGER NOT NULL,
    item_count         INTEGER NOT NULL,
    reclaimable_bytes  INTEGER NOT NULL,
    status             TEXT NOT NULL DEFAULT 'pending'
);

CREATE TABLE IF NOT EXISTS duplicate_items (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    group_id           INTEGER NOT NULL REFERENCES duplicate_groups(id) ON DELETE CASCADE,
    file_id            INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    recommendation     TEXT NOT NULL,
    reason             TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_dup_groups_job_status
    ON duplicate_groups(job_id, status);

CREATE TABLE IF NOT EXISTS ignored_pairs (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    file_path_a        TEXT NOT NULL,
    file_path_b        TEXT NOT NULL,
    created_at         INTEGER NOT NULL,
    UNIQUE(file_path_a, file_path_b)
);

CREATE TABLE IF NOT EXISTS quarantine_batches (
    id                 TEXT PRIMARY KEY,
    job_id             TEXT REFERENCES jobs(id) ON DELETE SET NULL,
    files_count        INTEGER NOT NULL,
    total_bytes        INTEGER NOT NULL,
    created_at         INTEGER NOT NULL,
    restored_at        INTEGER
);

CREATE TABLE IF NOT EXISTS quarantine_log (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_id           TEXT NOT NULL REFERENCES quarantine_batches(id) ON DELETE CASCADE,
    file_id            INTEGER REFERENCES files(id) ON DELETE SET NULL,
    original_path      TEXT NOT NULL,
    quarantine_path    TEXT NOT NULL,
    restored_path      TEXT,
    file_size          INTEGER NOT NULL,
    full_hash          TEXT NOT NULL,
    reason             TEXT NOT NULL,
    status             TEXT NOT NULL DEFAULT 'quarantined',
    moved_at           INTEGER NOT NULL,
    restored_at        INTEGER
);

CREATE INDEX IF NOT EXISTS idx_quarantine_batch
    ON quarantine_log(batch_id, status);
"#,
}, Migration {
    version: 2,
    name: "add_activity_logs",
    sql: r#"
CREATE TABLE IF NOT EXISTS activity_logs (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id     TEXT REFERENCES jobs(id) ON DELETE SET NULL,
    level      TEXT NOT NULL,
    category   TEXT NOT NULL,
    message    TEXT NOT NULL,
    details    TEXT,
    created_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_activity_logs_created_at
    ON activity_logs(created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_activity_logs_level
    ON activity_logs(level, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_activity_logs_job_id
    ON activity_logs(job_id, created_at DESC);
"#,
}, Migration {
    version: 3,
    name: "add_job_filters_and_schedule",
    sql: r#"
ALTER TABLE jobs ADD COLUMN include_extensions TEXT;
ALTER TABLE jobs ADD COLUMN exclude_extensions TEXT;
ALTER TABLE jobs ADD COLUMN min_file_size_bytes INTEGER NOT NULL DEFAULT 0;
ALTER TABLE jobs ADD COLUMN schedule_cron TEXT;
ALTER TABLE jobs ADD COLUMN schedule_hour INTEGER NOT NULL DEFAULT 3;
ALTER TABLE jobs ADD COLUMN last_scheduled_run_at TEXT;
"#,
}];

/// Runs all pending schema migrations and seeds default settings if missing.
pub fn run_migrations(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS schema_migrations (
            version    INTEGER PRIMARY KEY,
            name       TEXT NOT NULL,
            applied_at INTEGER NOT NULL
        );
        ",
    )?;

    for migration in MIGRATIONS {
        let already_applied: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE version = ?1)",
            params![migration.version],
            |row| row.get(0),
        )?;

        if !already_applied {
            tracing::info!(
                version = migration.version,
                name = migration.name,
                "Applying SQLite migration"
            );
            conn.execute_batch(migration.sql)?;
            conn.execute(
                "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
                params![migration.version, migration.name, unix_timestamp_secs()],
            )?;
        }
    }

    seed_default_settings(conn)?;
    Ok(())
}

fn seed_default_settings(conn: &Connection) -> Result<(), rusqlite::Error> {
    let now = unix_timestamp_secs();
    let default_retention = DEFAULT_LOG_RETENTION_DAYS.to_string();
    let defaults = [
        ("theme", DEFAULT_THEME),
        ("language", DEFAULT_LANGUAGE),
        ("throttle_profile", DEFAULT_THROTTLE_PROFILE),
        ("log_retention_days", default_retention.as_str()),
    ];

    for (key, value) in defaults {
        conn.execute(
            "INSERT OR IGNORE INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)",
            params![key, value, now],
        )?;
    }

    Ok(())
}
