use std::fs;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use keepio_backend::db::dedup::PaginatedDuplicateGroups;
use keepio_backend::db::jobs::Job;
use keepio_backend::db::Database;
use keepio_backend::scheduler::{run_scheduler_tick, LocalDateTime};
use keepio_backend::{build_router, AppState};
use serde_json::json;
use tempfile::tempdir;
use tower::ServiceExt;

async fn send_json<T: serde::de::DeserializeOwned>(
    app: &axum::Router,
    method: Method,
    uri: &str,
    payload: Option<serde_json::Value>,
) -> (StatusCode, T) {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = match payload {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let resp = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let parsed: T = serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        panic!(
            "Failed to deserialize response ({status}): {e}; body={}",
            String::from_utf8_lossy(&bytes)
        )
    });
    (status, parsed)
}

async fn wait_for_job_completion(app: &axum::Router, job_id: &str) -> Job {
    for _ in 0..200 {
        let (status, job): (StatusCode, Job) =
            send_json(app, Method::GET, &format!("/api/v1/jobs/{job_id}"), None).await;
        assert_eq!(status, StatusCode::OK);
        if matches!(job.status.as_str(), "completed" | "failed" | "cancelled") {
            return job;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("Timed out waiting for job '{job_id}' to finish");
}

#[tokio::test]
async fn jobs_api_normalizes_extensions_validates_schedule_and_supports_put_clearing() {
    let db = Database::open_in_memory().expect("open in-memory db");
    let app = build_router(AppState::new(db));

    // 1. POST creates job with normalized extensions, min size, and schedule
    let (status, created): (StatusCode, Job) = send_json(
        &app,
        Method::POST,
        "/api/v1/jobs",
        Some(json!({
            "name": "Media Nightly",
            "quarantine_dir": "/tmp/q",
            "folders": [{ "path": "/tmp/photos", "priority": 10, "is_read_only": false }],
            "include_extensions": " .JPG, .jpeg , PNG, jpg, .MP4 ",
            "exclude_extensions": " .TMP , .DS_Store , Thumbs.db ",
            "min_file_size_bytes": 1048576,
            "schedule_cron": "DAILY",
            "schedule_hour": 4
        })),
    )
    .await;

    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        created.include_extensions.as_deref(),
        Some("jpg,jpeg,png,mp4")
    );
    assert_eq!(
        created.exclude_extensions.as_deref(),
        Some("tmp,ds_store,thumbs.db")
    );
    assert_eq!(created.min_file_size_bytes, 1_048_576);
    assert_eq!(created.schedule_cron.as_deref(), Some("daily"));
    assert_eq!(created.schedule_hour, 4);
    assert_eq!(created.last_scheduled_run_at, None);

    // 2. PUT updates and explicitly clears nullable fields with null
    let (put_status, updated): (StatusCode, Job) = send_json(
        &app,
        Method::PUT,
        &format!("/api/v1/jobs/{}", created.id),
        Some(json!({
            "include_extensions": null,
            "exclude_extensions": "",
            "min_file_size_bytes": 0,
            "schedule_cron": null,
            "schedule_hour": 3
        })),
    )
    .await;

    assert_eq!(put_status, StatusCode::OK);
    assert_eq!(updated.include_extensions, None);
    assert_eq!(updated.exclude_extensions, None);
    assert_eq!(updated.min_file_size_bytes, 0);
    assert_eq!(updated.schedule_cron, None);
    assert_eq!(updated.schedule_hour, 3);

    // 3. Invalid schedule_cron, schedule_hour, min_file_size_bytes, and extensions return 400
    for bad_payload in [
        json!({ "schedule_cron": "hourly" }),
        json!({ "schedule_hour": 24 }),
        json!({ "schedule_hour": -1 }),
        json!({ "min_file_size_bytes": -10 }),
        json!({ "include_extensions": "jpg,../bad" }),
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri(format!("/api/v1/jobs/{}", created.id))
                    .header("content-type", "application/json")
                    .body(Body::from(bad_payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::BAD_REQUEST,
            "Expected 400 for payload {bad_payload}"
        );
    }
}

#[tokio::test]
async fn stage1_walkdir_filters_by_extensions_and_min_file_size() {
    let dir = tempdir().expect("create tempdir");
    let src_a = dir.path().join("src_a");
    let src_b = dir.path().join("src_b");
    let quarantine = dir.path().join("quarantine");
    fs::create_dir_all(&src_a).unwrap();
    fs::create_dir_all(&src_b).unwrap();
    fs::create_dir_all(&quarantine).unwrap();

    // Matching large JPG duplicate (2048 bytes, mixed case extension) -> SHOULD be found.
    let large_jpg = vec![0xABu8; 2048];
    fs::write(src_a.join("photo.JPG"), &large_jpg).unwrap();
    fs::write(src_b.join("photo_copy.jpg"), &large_jpg).unwrap();

    // Tiny JPG duplicate (512 bytes < min 1024) -> SHOULD be skipped by min_file_size_bytes.
    let tiny_jpg = vec![0xCDu8; 512];
    fs::write(src_a.join("tiny.jpg"), &tiny_jpg).unwrap();
    fs::write(src_b.join("tiny_copy.jpg"), &tiny_jpg).unwrap();

    // Large PNG duplicate (2048 bytes, excluded by exclude_extensions) -> SHOULD be skipped.
    let large_png = vec![0xEFu8; 2048];
    fs::write(src_a.join("banner.PNG"), &large_png).unwrap();
    fs::write(src_b.join("banner_copy.png"), &large_png).unwrap();

    // Large TXT duplicate (2048 bytes, not in include_extensions) -> SHOULD be skipped.
    let large_txt = vec![0x42u8; 2048];
    fs::write(src_a.join("notes.txt"), &large_txt).unwrap();
    fs::write(src_b.join("notes_copy.txt"), &large_txt).unwrap();

    let db = Database::open_in_memory().expect("open in-memory db");
    let state = AppState::new(db.clone());
    let app = build_router(state);

    let (status, job): (StatusCode, Job) = send_json(
        &app,
        Method::POST,
        "/api/v1/jobs",
        Some(json!({
            "name": "Filtered Photo Scan",
            "throttle_profile": "turbo",
            "quarantine_dir": quarantine.to_string_lossy(),
            "include_extensions": ".jpg,.png",
            "exclude_extensions": "PNG",
            "min_file_size_bytes": 1024,
            "folders": [
                { "path": src_a.to_string_lossy(), "priority": 10, "is_read_only": false },
                { "path": src_b.to_string_lossy(), "priority": 20, "is_read_only": false }
            ]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/v1/jobs/{}/start", job.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::ACCEPTED);

    let finished = wait_for_job_completion(&app, &job.id).await;
    assert_eq!(finished.status, "completed");

    let (g_status, groups): (StatusCode, PaginatedDuplicateGroups) = send_json(
        &app,
        Method::GET,
        &format!("/api/v1/jobs/{}/groups?status=pending", job.id),
        None,
    )
    .await;
    assert_eq!(g_status, StatusCode::OK);
    assert_eq!(
        groups.total, 1,
        "Only the large JPG pair should pass Stage 1 filters"
    );
    assert_eq!(groups.groups[0].file_size, 2048);

    // Confirm non-matching files were never even inserted into `files`.
    let indexed_count: i64 = db
        .with_conn(|conn| conn.query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0)))
        .unwrap();
    assert_eq!(
        indexed_count, 2,
        "Filtered-out files must be skipped in Stage 1 before indexing/hashing"
    );
}

#[tokio::test]
async fn scheduler_tick_triggers_once_per_window_logs_scheduler_source_and_updates_timestamp() {
    let dir = tempdir().expect("create tempdir");
    let src = dir.path().join("src");
    let quarantine = dir.path().join("q");
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&quarantine).unwrap();
    fs::write(src.join("a.jpg"), b"hello-scheduler").unwrap();

    let db = Database::open_in_memory().expect("open in-memory db");
    let state = AppState::new(db.clone());
    let app = build_router(state.clone());

    let (_, scheduled_job): (StatusCode, Job) = send_json(
        &app,
        Method::POST,
        "/api/v1/jobs",
        Some(json!({
            "name": "Daily 03:00 Scan",
            "throttle_profile": "turbo",
            "quarantine_dir": quarantine.to_string_lossy(),
            "schedule_cron": "daily",
            "schedule_hour": 3,
            "folders": [{ "path": src.to_string_lossy(), "priority": 10, "is_read_only": false }]
        })),
    )
    .await;

    let (_, manual_job): (StatusCode, Job) = send_json(
        &app,
        Method::POST,
        "/api/v1/jobs",
        Some(json!({
            "name": "Manual Only",
            "throttle_profile": "turbo",
            "quarantine_dir": quarantine.to_string_lossy(),
            "schedule_cron": null,
            "schedule_hour": 3,
            "folders": [{ "path": src.to_string_lossy(), "priority": 10, "is_read_only": false }]
        })),
    )
    .await;

    // 1. Wrong hour (02:59) -> starts nothing.
    let wrong_hour = LocalDateTime::new(2026, 12, 29, 2, 59, 0, 7200);
    let started = run_scheduler_tick(&state, wrong_hour).await.unwrap();
    assert!(started.is_empty());

    // 2. Target hour (03:00) -> starts ONLY scheduled_job, never manual_job.
    let day1_0300 = LocalDateTime::new(2026, 12, 29, 3, 0, 15, 7200);
    let started = run_scheduler_tick(&state, day1_0300).await.unwrap();
    assert_eq!(started, vec![scheduled_job.id.clone()]);

    let finished = wait_for_job_completion(&app, &scheduled_job.id).await;
    assert_eq!(finished.status, "completed");
    assert_eq!(
        finished.last_scheduled_run_at.as_deref(),
        Some("2026-12-29T03:00:15+02:00")
    );

    // Verify manual job was never touched.
    let manual_after = db.get_job(&manual_job.id).unwrap().unwrap();
    assert_eq!(manual_after.last_scheduled_run_at, None);
    assert_eq!(manual_after.last_run_at, None);

    // Verify activity_logs contains an entry with category = "scheduler".
    let logs = db
        .list_activity_logs(1, 20, &[], Some(&scheduled_job.id), Some("scheduler"))
        .unwrap();
    assert_eq!(logs.total, 1);
    assert_eq!(logs.logs[0].category, "scheduler");
    assert!(logs.logs[0]
        .details
        .as_deref()
        .unwrap_or("")
        .contains("scheduler"));

    // 3. Another tick 30 minutes later on the SAME day -> MUST NOT double-run.
    let day1_0330 = LocalDateTime::new(2026, 12, 29, 3, 30, 0, 7200);
    let started_again = run_scheduler_tick(&state, day1_0330).await.unwrap();
    assert!(
        started_again.is_empty(),
        "Scheduler must not re-run a daily job within the same day"
    );

    // 4. Next day at 03:01 -> triggers cleanly again and updates last_scheduled_run_at.
    let day2_0301 = LocalDateTime::new(2026, 12, 30, 3, 1, 0, 7200);
    let started_day2 = run_scheduler_tick(&state, day2_0301).await.unwrap();
    assert_eq!(started_day2, vec![scheduled_job.id.clone()]);

    let finished_day2 = wait_for_job_completion(&app, &scheduled_job.id).await;
    assert_eq!(
        finished_day2.last_scheduled_run_at.as_deref(),
        Some("2026-12-30T03:01:00+02:00")
    );
}
