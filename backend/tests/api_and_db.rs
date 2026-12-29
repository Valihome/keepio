use std::collections::HashSet;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use keepio_backend::api::fs_browse::BrowseResponse;
use keepio_backend::api::health::HealthResponse;
use keepio_backend::api::logs::ClearLogsResponse;
use keepio_backend::db::logs::PaginatedActivityLogs;
use keepio_backend::db::{AppSettings, Database};
use keepio_backend::{build_router, build_router_with_static, AppState};
use serde_json::json;
use tempfile::tempdir;
use tower::ServiceExt;

#[test]
fn sqlite_enforces_mandatory_pragmas_and_creates_all_tables() {
    let dir = tempdir().expect("create tempdir");
    let db_path = dir.path().join("keepio_test.db");

    let db = Database::open(&db_path).expect("open keepio db");

    db.with_conn(|conn| {
        let journal_mode: String =
            conn.query_row("PRAGMA journal_mode;", [], |row| row.get(0))?;
        let synchronous: i64 = conn.query_row("PRAGMA synchronous;", [], |row| row.get(0))?;
        let foreign_keys: i64 = conn.query_row("PRAGMA foreign_keys;", [], |row| row.get(0))?;
        let busy_timeout: i64 = conn.query_row("PRAGMA busy_timeout;", [], |row| row.get(0))?;

        assert_eq!(journal_mode.to_ascii_lowercase(), "wal");
        assert_eq!(synchronous, 1, "PRAGMA synchronous should be NORMAL (1)");
        assert_eq!(foreign_keys, 1, "PRAGMA foreign_keys should be ON (1)");
        assert_eq!(busy_timeout, 5000, "PRAGMA busy_timeout should be 5000 ms");

        let mut stmt =
            conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
        let tables: HashSet<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<_, _>>()?;

        for expected in [
            "settings",
            "jobs",
            "job_folders",
            "files",
            "duplicate_groups",
            "duplicate_items",
            "ignored_pairs",
            "quarantine_batches",
            "quarantine_log",
            "activity_logs",
        ] {
            assert!(
                tables.contains(expected),
                "Missing expected table '{expected}'"
            );
        }

        // Foreign keys must actively block orphan inserts.
        let orphan_insert = conn.execute(
            "INSERT INTO job_folders (job_id, path) VALUES ('nonexistent-job', '/photos')",
            [],
        );
        assert!(
            orphan_insert.is_err(),
            "Foreign key constraint should reject nonexistent job_id"
        );

        Ok(())
    })
    .expect("verify pragmas and tables");

    // Re-opening the same DB must be idempotent.
    let reopened = Database::open(&db_path).expect("reopen keepio db");
    let settings = reopened.get_settings().expect("read default settings");
    assert_eq!(
        settings,
        AppSettings {
            theme: "system".to_string(),
            language: "ro".to_string(),
            throttle_profile: "silent".to_string(),
            log_retention_days: 30,
        }
    );
}

#[tokio::test]
async fn health_endpoint_returns_expected_metadata() {
    let db = Database::open_in_memory().expect("open in-memory db");
    let app = build_router(AppState::new(db));

    let response = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let health: HealthResponse = serde_json::from_slice(&body).unwrap();

    assert_eq!(health.status, "ok");
    assert_eq!(health.version, "0.2.0");
    assert!(health.cpu_cores >= 1);
    assert!(matches!(health.runtime_mode.as_str(), "desktop" | "docker"));
}

#[tokio::test]
async fn settings_get_and_patch_persist_in_sqlite() {
    let dir = tempdir().expect("create tempdir");
    let db_path = dir.path().join("settings.db");

    let db = Database::open(&db_path).expect("open db");
    let app = build_router(AppState::new(db));

    // 1. GET defaults
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/settings")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let initial: AppSettings = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        initial,
        AppSettings {
            theme: "system".to_string(),
            language: "ro".to_string(),
            throttle_profile: "silent".to_string(),
            log_retention_days: 30,
        }
    );

    // 2. PATCH partial settings
    let patch_payload = json!({
        "theme": "dark",
        "throttle_profile": "balanced",
        "log_retention_days": 90
    });
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PATCH)
                .uri("/api/v1/settings")
                .header("content-type", "application/json")
                .body(Body::from(patch_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let updated: AppSettings = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        updated,
        AppSettings {
            theme: "dark".to_string(),
            language: "ro".to_string(),
            throttle_profile: "balanced".to_string(),
            log_retention_days: 90,
        }
    );

    // 3. Invalid PATCH returns 400 and does not mutate persisted values
    let invalid_payload = json!({
        "throttle_profile": "invalid_mode"
    });
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PATCH)
                .uri("/api/v1/settings")
                .header("content-type", "application/json")
                .body(Body::from(invalid_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    let invalid_retention = json!({
        "log_retention_days": 0
    });
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PATCH)
                .uri("/api/v1/settings")
                .header("content-type", "application/json")
                .body(Body::from(invalid_retention.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // 4. Re-open SQLite file and verify persistence
    let reopened = Database::open(&db_path).expect("reopen db");
    let persisted = reopened.get_settings().expect("read persisted settings");
    assert_eq!(persisted, updated);
}

#[tokio::test]
async fn fs_browse_endpoint_lists_directories_and_validates_errors() {
    let dir = tempdir().expect("create tempdir");
    std::fs::create_dir(dir.path().join("Beta")).unwrap();
    std::fs::create_dir(dir.path().join("alpha")).unwrap();
    std::fs::write(dir.path().join("secret.txt"), b"not-a-dir").unwrap();

    let db = Database::open_in_memory().expect("open in-memory db");
    let app = build_router(AppState::new(db));

    // 1. Default root listing (drives on Windows, / or KEEPIO_BROWSE_ROOT on Unix)
    let root_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/fs/browse")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(root_resp.status(), StatusCode::OK);
    let root_body = root_resp.into_body().collect().await.unwrap().to_bytes();
    let root_data: BrowseResponse = serde_json::from_slice(&root_body).unwrap();
    assert!(!root_data.entries.is_empty());

    // 2. Specific directory returns only sorted subdirectories
    let encoded_dir = url_encode(&dir.path().to_string_lossy());
    let dir_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/fs/browse?path={encoded_dir}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dir_resp.status(), StatusCode::OK);
    let dir_body = dir_resp.into_body().collect().await.unwrap().to_bytes();
    let dir_data: BrowseResponse = serde_json::from_slice(&dir_body).unwrap();
    let names: Vec<&str> = dir_data.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, vec!["alpha", "Beta"]);

    // 3. Regular file returns 400 Bad Request
    let encoded_file = url_encode(&dir.path().join("secret.txt").to_string_lossy());
    let file_resp = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/fs/browse?path={encoded_file}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(file_resp.status(), StatusCode::BAD_REQUEST);
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

#[tokio::test]
async fn activity_logs_api_supports_pagination_filtering_and_clearing() {
    let db = Database::open_in_memory().expect("open in-memory db");
    let job = db
        .create_job(&keepio_backend::db::jobs::CreateJobInput {
            name: "Test Job".to_string(),
            throttle_profile: Some("silent".to_string()),
            scan_mode: Some("exact".to_string()),
            quarantine_dir: "/tmp/q".to_string(),
            folders: vec![keepio_backend::db::jobs::JobFolderInput {
                path: "/tmp/src".to_string(),
                priority: Some(10),
                is_read_only: Some(false),
            }],
            ..Default::default()
        })
        .expect("create job");

    db.insert_activity_log(Some(&job.id), "info", "scan", "Scan started", None)
        .unwrap();
    db.insert_activity_log(
        Some(&job.id),
        "warn",
        "scan",
        "Skipped unreadable file",
        Some("Cale: /tmp/src/locked.bin\nEroare: Permission denied"),
    )
    .unwrap();
    db.insert_activity_log(
        None,
        "error",
        "system",
        "Disk read error",
        Some("I/O timeout"),
    )
    .unwrap();
    db.insert_activity_log(Some(&job.id), "success", "quarantine", "Moved 3 files", None)
        .unwrap();

    let app = build_router(AppState::new(db));

    // 1. Paginated list (limit=2, newest first)
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/logs?page=1&limit=2")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let page1: PaginatedActivityLogs = serde_json::from_slice(&body).unwrap();
    assert_eq!(page1.total, 4);
    assert_eq!(page1.total_pages, 2);
    assert_eq!(page1.warn_count, 1);
    assert_eq!(page1.error_count, 1);
    assert_eq!(page1.logs.len(), 2);
    assert_eq!(page1.logs[0].message, "Moved 3 files");

    // 2. Filter by comma-separated levels (warn,error) and job_id
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/logs?level=warn,error&job_id={}", job.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let filtered: PaginatedActivityLogs = serde_json::from_slice(&body).unwrap();
    assert_eq!(filtered.total, 1);
    assert_eq!(filtered.logs[0].level, "warn");
    assert!(filtered.logs[0]
        .details
        .as_deref()
        .unwrap_or("")
        .contains("locked.bin"));

    // 3. Invalid level returns 400
    let bad_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/logs?level=bogus")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);

    // 4. DELETE /api/v1/logs clears history
    let del_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/api/v1/logs")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::OK);
    let del_body = del_resp.into_body().collect().await.unwrap().to_bytes();
    let cleared: ClearLogsResponse = serde_json::from_slice(&del_body).unwrap();
    assert_eq!(cleared.deleted, 4);

    let after_resp = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/logs")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let after_body = after_resp.into_body().collect().await.unwrap().to_bytes();
    let after: PaginatedActivityLogs = serde_json::from_slice(&after_body).unwrap();
    assert_eq!(after.total, 0);
}

#[tokio::test]
async fn static_dir_serves_spa_assets_and_index_fallback_without_shadowing_api() {
    let dir = tempdir().expect("create static tempdir");
    let assets_dir = dir.path().join("assets");
    std::fs::create_dir(&assets_dir).unwrap();
    std::fs::write(
        dir.path().join("index.html"),
        "<!doctype html><html><body>Keepio SPA</body></html>",
    )
    .unwrap();
    std::fs::write(assets_dir.join("app.js"), "console.log('keepio');").unwrap();

    let db = Database::open_in_memory().expect("open in-memory db");
    let app = build_router_with_static(AppState::new(db), Some(dir.path()));

    // 1. Root serves index.html
    let root_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(root_resp.status(), StatusCode::OK);
    let root_body = root_resp.into_body().collect().await.unwrap().to_bytes();
    assert!(std::str::from_utf8(&root_body).unwrap().contains("Keepio SPA"));

    // 2. Existing static asset serves exact file
    let asset_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/assets/app.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(asset_resp.status(), StatusCode::OK);
    let asset_body = asset_resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(
        std::str::from_utf8(&asset_body).unwrap(),
        "console.log('keepio');"
    );

    // 3. Unknown client route falls back to index.html (SPA routing)
    let spa_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/review/job-123")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(spa_resp.status(), StatusCode::OK);
    let spa_body = spa_resp.into_body().collect().await.unwrap().to_bytes();
    assert!(std::str::from_utf8(&spa_body).unwrap().contains("Keepio SPA"));

    // 4. API routes remain mounted and unknown API routes return 404 JSON (not index.html)
    let health_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health_resp.status(), StatusCode::OK);

    let missing_api_resp = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/does-not-exist")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_api_resp.status(), StatusCode::NOT_FOUND);
}
