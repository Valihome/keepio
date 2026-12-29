pub mod dedup;
pub mod jobs;
pub mod logs;
pub mod migrations;
pub mod quarantine;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

pub const DEFAULT_THEME: &str = "system";
pub const DEFAULT_LANGUAGE: &str = "ro";
pub const DEFAULT_THROTTLE_PROFILE: &str = "silent";
pub const DEFAULT_LOG_RETENTION_DAYS: u32 = 30;

fn default_log_retention_days() -> u32 {
    DEFAULT_LOG_RETENTION_DAYS
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub theme: String,
    pub language: String,
    pub throttle_profile: String,
    #[serde(default = "default_log_retention_days")]
    pub log_retention_days: u32,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: DEFAULT_THEME.to_string(),
            language: DEFAULT_LANGUAGE.to_string(),
            throttle_profile: DEFAULT_THROTTLE_PROFILE.to_string(),
            log_retention_days: DEFAULT_LOG_RETENTION_DAYS,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SettingsPatch {
    pub theme: Option<String>,
    pub language: Option<String>,
    pub throttle_profile: Option<String>,
    pub log_retention_days: Option<u32>,
}

/// Thread-safe handle to the Keepio SQLite database configured in WAL mode.
#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
    db_path: Option<PathBuf>,
}

impl Database {
    /// Opens (or creates) a SQLite database file, applies all mandatory PRAGMAs,
    /// and executes initial schema migrations.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, rusqlite::Error> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(err) = std::fs::create_dir_all(parent) {
                    tracing::warn!(
                        dir = %parent.display(),
                        error = %err,
                        "Could not pre-create parent directory for SQLite database"
                    );
                }
            }
        }

        let conn = Connection::open(path)?;
        Self::configure_and_migrate(conn, Some(path.to_path_buf()))
    }

    /// Opens an in-memory SQLite database with the same PRAGMAs and migrations.
    pub fn open_in_memory() -> Result<Self, rusqlite::Error> {
        let conn = Connection::open_in_memory()?;
        Self::configure_and_migrate(conn, None)
    }

    fn configure_and_migrate(
        conn: Connection,
        db_path: Option<PathBuf>,
    ) -> Result<Self, rusqlite::Error> {
        apply_pragmas(&conn)?;
        migrations::run_migrations(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            db_path,
        })
    }

    /// Returns the filesystem path of the SQLite database file, if opened on disk.
    pub fn db_path(&self) -> Option<&Path> {
        self.db_path.as_deref()
    }

    /// Derives the on-disk thumbnail cache directory (`thumbnails/`) next to the SQLite database.
    pub fn thumbnail_cache_dir(&self) -> PathBuf {
        match self.db_path.as_deref() {
            Some(path) => match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent.join("thumbnails"),
                _ => PathBuf::from("thumbnails"),
            },
            None => std::env::temp_dir().join("keepio-thumbnails-memory"),
        }
    }

    /// Runs a closure with exclusive access to the underlying SQLite connection.
    pub fn with_conn<F, T>(&self, f: F) -> Result<T, rusqlite::Error>
    where
        F: FnOnce(&mut Connection) -> Result<T, rusqlite::Error>,
    {
        let mut guard = self
            .conn
            .lock()
            .expect("SQLite connection mutex was poisoned");
        f(&mut guard)
    }

    /// Reads current application settings from SQLite, falling back to defaults if absent.
    pub fn get_settings(&self) -> Result<AppSettings, rusqlite::Error> {
        self.with_conn(read_settings_from_conn)
    }

    /// Updates one or more settings atomically in SQLite and returns the updated settings.
    pub fn update_settings(&self, patch: &SettingsPatch) -> Result<AppSettings, rusqlite::Error> {
        self.with_conn(|conn| {
            let now = unix_timestamp_secs();
            let tx = conn.transaction()?;

            if let Some(ref theme) = patch.theme {
                upsert_setting(&tx, "theme", theme, now)?;
            }
            if let Some(ref language) = patch.language {
                upsert_setting(&tx, "language", language, now)?;
            }
            if let Some(ref throttle_profile) = patch.throttle_profile {
                upsert_setting(&tx, "throttle_profile", throttle_profile, now)?;
            }
            if let Some(log_retention_days) = patch.log_retention_days {
                upsert_setting(
                    &tx,
                    "log_retention_days",
                    &log_retention_days.to_string(),
                    now,
                )?;
            }

            tx.commit()?;
            read_settings_from_conn(conn)
        })
    }
}

/// Applies the mandatory Keepio SQLite PRAGMAs on a connection.
pub fn apply_pragmas(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA foreign_keys = ON;
        PRAGMA busy_timeout = 5000;
        PRAGMA temp_store = MEMORY;
        ",
    )
}

fn upsert_setting(
    conn: &Connection,
    key: &str,
    value: &str,
    updated_at: i64,
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO settings (key, value, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, updated_at],
    )?;
    Ok(())
}

fn read_settings_from_conn(conn: &mut Connection) -> Result<AppSettings, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT key, value FROM settings
         WHERE key IN ('theme', 'language', 'throttle_profile', 'log_retention_days')",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;

    let mut map = HashMap::new();
    for row in rows {
        let (k, v) = row?;
        map.insert(k, v);
    }

    let log_retention_days = map
        .remove("log_retention_days")
        .and_then(|raw| raw.parse::<u32>().ok())
        .filter(|&days| days > 0)
        .unwrap_or(DEFAULT_LOG_RETENTION_DAYS);

    Ok(AppSettings {
        theme: map
            .remove("theme")
            .unwrap_or_else(|| DEFAULT_THEME.to_string()),
        language: map
            .remove("language")
            .unwrap_or_else(|| DEFAULT_LANGUAGE.to_string()),
        throttle_profile: map
            .remove("throttle_profile")
            .unwrap_or_else(|| DEFAULT_THROTTLE_PROFILE.to_string()),
        log_retention_days,
    })
}

pub(crate) fn unix_timestamp_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
