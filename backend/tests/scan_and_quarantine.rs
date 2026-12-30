use std::fs::{self, File};
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use keepio_backend::api::groups::{
    ApplyAutoKeepResponse, DryRunResponse, IgnoreGroupResponse, ResolveGroupResponse,
};
use keepio_backend::api::jobs::{DeleteJobResponse, JobActionResponse, JobListResponse};
use keepio_backend::api::quarantine::{QuarantineBatchListResponse, RestoreBatchResponse};
use keepio_backend::db::dedup::PaginatedDuplicateGroups;
use keepio_backend::db::jobs::Job;
use keepio_backend::db::quarantine::{QuarantineBatchDetail, QuarantineLogItem};
use keepio_backend::db::Database;
use keepio_backend::fs_safe::PARTIAL_HASH_CHUNK_SIZE;
use keepio_backend::{build_router, AppState};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tempfile::tempdir;
use tower::ServiceExt;

fn write_file_with_mtime(path: &Path, content: &[u8], mtime_secs: u64) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write test file");
    let file = File::options()
        .write(true)
        .open(path)
        .expect("open file to set mtime");
    file.set_modified(UNIX_EPOCH + Duration::from_secs(mtime_secs))
        .expect("set mtime");
}

async fn send_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    payload: Option<Value>,
) -> (StatusCode, Vec<u8>) {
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
    let bytes = resp.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, bytes)
}

fn parse_json<T: DeserializeOwned>(bytes: &[u8]) -> T {
    serde_json::from_slice(bytes).unwrap_or_else(|e| {
        panic!(
            "Failed to deserialize JSON ({e}): {}",
            String::from_utf8_lossy(bytes)
        )
    })
}

async fn wait_for_job_terminal_status(app: &axum::Router, job_id: &str) -> Job {
    for _ in 0..200 {
        let (status, body) = send_json(app, Method::GET, &format!("/api/v1/jobs/{job_id}"), None).await;
        assert_eq!(status, StatusCode::OK);
        let job: Job = parse_json(&body);
        if matches!(job.status.as_str(), "completed" | "failed" | "cancelled") {
            return job;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("Timed out waiting for job '{job_id}' to finish");
}

#[tokio::test]
async fn end_to_end_scan_auto_keep_dry_run_quarantine_collision_and_restore() {
    let root = tempdir().expect("create workspace tempdir");
    let db_path = root.path().join("keepio.db");
    let ref_ro = root.path().join("ref_ro");
    let archive = root.path().join("archive");
    let incoming = root.path().join("incoming");
    let quarantine = root.path().join("quarantine");

    fs::create_dir_all(&ref_ro).unwrap();
    fs::create_dir_all(&archive).unwrap();
    fs::create_dir_all(&incoming).unwrap();
    fs::create_dir_all(&quarantine).unwrap();

    // 1. Large duplicate (200 KiB > 128 KiB to exercise partial head+tail + full SHA-256).
    let master_payload = vec![0x42u8; (PARTIAL_HASH_CHUNK_SIZE as usize) * 3 + 123];
    let ref_master = ref_ro.join("master.bin");
    let archive_master = archive.join("master_copy.bin");
    let incoming_master = incoming.join("master_copy.bin");
    write_file_with_mtime(&ref_master, &master_payload, 1_700_005_000);
    write_file_with_mtime(&archive_master, &master_payload, 1_700_000_100);
    write_file_with_mtime(&incoming_master, &master_payload, 1_700_000_200);

    // 2. Two identical files BOTH inside Read-Only folder -> BOTH must stay KEEP!
    let ro_only_payload = b"read-only-precious-archive-content";
    let ro_a = ref_ro.join("ro_a.txt");
    let ro_b = ref_ro.join("ro_b.txt");
    write_file_with_mtime(&ro_a, ro_only_payload, 1_700_000_000);
    write_file_with_mtime(&ro_b, ro_only_payload, 1_700_001_000);

    // 3. Priority rule: archive (priority 5) beats incoming (priority 10), even if incoming is older.
    let doc_payload = b"important-document-bytes-12345";
    let archive_doc = archive.join("doc.txt");
    let incoming_doc = incoming.join("doc.txt");
    write_file_with_mtime(&archive_doc, doc_payload, 1_700_009_000);
    write_file_with_mtime(&incoming_doc, doc_payload, 1_700_000_001);

    // 4. mtime rule: same folder & priority -> older mtime wins KEEP.
    let mtime_payload = b"same-folder-older-wins-content";
    let older_file = archive.join("notes_old.txt");
    let newer_file = archive.join("sub").join("notes_new.txt");
    write_file_with_mtime(&older_file, mtime_payload, 1_700_000_100);
    write_file_with_mtime(&newer_file, mtime_payload, 1_700_050_000);

    // 5. Partial-hash collision trap: identical size + head 64KB + tail 64KB, different middle byte.
    let mut mid_a = vec![0x55u8; (PARTIAL_HASH_CHUNK_SIZE as usize) * 3];
    let mut mid_b = mid_a.clone();
    mid_a[PARTIAL_HASH_CHUNK_SIZE as usize + 50] = 0xAA;
    mid_b[PARTIAL_HASH_CHUNK_SIZE as usize + 50] = 0xBB;
    write_file_with_mtime(&archive.join("mid_a.bin"), &mid_a, 1_700_000_000);
    write_file_with_mtime(&incoming.join("mid_b.bin"), &mid_b, 1_700_000_000);

    // 6. Zero-byte files must be ignored by duplicate grouping.
    write_file_with_mtime(&archive.join("empty_1.txt"), b"", 1_700_000_000);
    write_file_with_mtime(&incoming.join("empty_2.txt"), b"", 1_700_000_000);

    // 7. OS-excluded files/folders containing duplicate content must be skipped completely.
    write_file_with_mtime(
        &incoming.join("@eaDir").join("master_copy.bin"),
        &master_payload,
        1_700_000_000,
    );
    write_file_with_mtime(
        &incoming.join("#recycle").join("doc.txt"),
        doc_payload,
        1_700_000_000,
    );
    write_file_with_mtime(&incoming.join(".DS_Store"), doc_payload, 1_700_000_000);
    write_file_with_mtime(&incoming.join("Thumbs.db"), doc_payload, 1_700_000_000);

    let db = Database::open(&db_path).expect("open db");
    let state = AppState::new(db.clone());
    let app = build_router(state.clone());

    // Create Job via REST API
    let create_payload = json!({
        "name": "MVP Test Scan",
        "throttle_profile": "balanced",
        "scan_mode": "exact",
        "quarantine_dir": quarantine.to_string_lossy(),
        "folders": [
            { "path": ref_ro.to_string_lossy(), "priority": 50, "is_read_only": true },
            { "path": archive.to_string_lossy(), "priority": 5, "is_read_only": false },
            { "path": incoming.to_string_lossy(), "priority": 10, "is_read_only": false }
        ]
    });
    let (status, body) = send_json(&app, Method::POST, "/api/v1/jobs", Some(create_payload)).await;
    assert_eq!(status, StatusCode::CREATED);
    let job: Job = parse_json(&body);
    assert_eq!(job.status, "idle");
    assert_eq!(job.folders.len(), 3);

    // List jobs & verify PATCH
    let (status, body) = send_json(&app, Method::GET, "/api/v1/jobs", None).await;
    assert_eq!(status, StatusCode::OK);
    let list: JobListResponse = parse_json(&body);
    assert_eq!(list.jobs.len(), 1);

    let (status, body) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/v1/jobs/{}", job.id),
        Some(json!({ "throttle_profile": "turbo" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let patched: Job = parse_json(&body);
    assert_eq!(patched.throttle_profile, "turbo");

    // Subscribe to ScanManager events before starting to verify live SSE event generation
    let (_latest, mut rx) = state.scan_manager.subscribe(&job.id);

    // Start scan
    let (status, body) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/jobs/{}/start", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let start_resp: JobActionResponse = parse_json(&body);
    assert_eq!(start_resp.status, "running");

    // Wait for completion
    let finished = wait_for_job_terminal_status(&app, &job.id).await;
    assert_eq!(finished.status, "completed");

    // Verify SSE channel emitted stages ending in completed
    let mut saw_completed = false;
    while let Ok(evt) = rx.try_recv() {
        if evt.stage == "completed" && evt.status == "completed" {
            saw_completed = true;
            assert_eq!(evt.groups_found, 4);
            assert_eq!(evt.errors_skipped, 0);
        }
    }
    assert!(saw_completed, "Expected completed SSE event");

    // Verify SSE HTTP endpoint responds with text/event-stream
    let sse_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/jobs/{}/events", job.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), StatusCode::OK);
    let content_type = sse_resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        content_type.starts_with("text/event-stream"),
        "expected text/event-stream, got {content_type}"
    );

    // Verify incremental second scan skips unchanged files
    let (_latest2, mut rx2) = state.scan_manager.subscribe(&job.id);
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/jobs/{}/start", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let finished2 = wait_for_job_terminal_status(&app, &job.id).await;
    assert_eq!(finished2.status, "completed");

    let mut saw_incremental = false;
    while let Ok(evt) = rx2.try_recv() {
        if evt.stage == "completed" {
            assert_eq!(evt.files_unchanged, evt.files_scanned);
            assert!(evt.files_unchanged >= 11);
            saw_incremental = true;
        }
    }
    assert!(saw_incremental, "Expected incremental rescan completion event");

    // Verify paginated groups endpoint
    let (status, body) = send_json(
        &app,
        Method::GET,
        &format!("/api/v1/jobs/{}/groups?page=1&limit=2&status=pending", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let page1: PaginatedDuplicateGroups = parse_json(&body);
    assert_eq!(page1.total, 4);
    assert_eq!(page1.total_pages, 2);
    assert_eq!(page1.groups.len(), 2);

    // Load all 4 groups to assert exact Auto-Keep recommendations
    let (status, body) = send_json(
        &app,
        Method::GET,
        &format!("/api/v1/jobs/{}/groups?page=1&limit=25&status=pending", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let all_groups: PaginatedDuplicateGroups = parse_json(&body);
    assert_eq!(all_groups.groups.len(), 4);

    // Find the master.bin group (3 items: ref_ro KEEP, archive QUARANTINE, incoming QUARANTINE)
    let master_group = all_groups
        .groups
        .iter()
        .find(|g| g.file_size == master_payload.len() as i64)
        .expect("master duplicate group");
    assert_eq!(master_group.item_count, 3);
    assert_eq!(master_group.reclaimable_bytes, (master_payload.len() * 2) as i64);

    let ref_master_item = master_group
        .items
        .iter()
        .find(|i| i.path == ref_master.to_string_lossy())
        .expect("ref_master item");
    assert_eq!(ref_master_item.recommendation, "KEEP");
    assert!(ref_master_item.is_read_only);

    // Verify resolve refuses to quarantine a Read-Only file!
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/groups/{}/resolve", master_group.id),
        Some(json!({ "quarantine_file_ids": [ref_master_item.file_id] })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(ref_master.exists(), "Read-Only file must never be touched");

    // Verify Read-Only pair group has 0 reclaimable bytes and BOTH KEEP
    let ro_group = all_groups
        .groups
        .iter()
        .find(|g| g.file_size == ro_only_payload.len() as i64)
        .expect("read-only duplicate group");
    assert_eq!(ro_group.reclaimable_bytes, 0);
    assert!(ro_group.items.iter().all(|i| i.recommendation == "KEEP"));

    // Verify Dry-Run simulates exact counts without touching disk
    let (status, body) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/jobs/{}/dry-run", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let dry_run: DryRunResponse = parse_json(&body);
    // Files to quarantine: archive/master_copy.bin, incoming/master_copy.bin, incoming/doc.txt, archive/sub/notes_new.txt = 4 files
    assert_eq!(dry_run.groups_affected, 3);
    assert_eq!(dry_run.files_to_quarantine, 4);
    let expected_reclaimable =
        (master_payload.len() * 2 + doc_payload.len() + mtime_payload.len()) as i64;
    assert_eq!(dry_run.reclaimable_bytes, expected_reclaimable);
    // Confirm Dry-Run did not move anything!
    assert!(archive_master.exists());
    assert!(incoming_master.exists());
    assert!(incoming_doc.exists());
    assert!(newer_file.exists());

    // Apply Auto-Keep -> moves the 4 QUARANTINE files into a single batch
    let (status, body) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/jobs/{}/apply-auto-keep", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let applied: ApplyAutoKeepResponse = parse_json(&body);
    assert!(applied.errors.is_empty());
    assert_eq!(applied.files_moved, 4);
    assert_eq!(applied.groups_resolved, 3);
    assert_eq!(applied.total_bytes, expected_reclaimable);
    let batch_id = applied.batch_id.clone().expect("batch_id must be present");

    // Verify KEPT files (including Read-Only) remain untouched on disk
    assert!(ref_master.exists());
    assert!(ro_a.exists());
    assert!(ro_b.exists());
    assert!(archive_doc.exists());
    assert!(older_file.exists());

    // Verify QUARANTINE files were moved out of their original locations
    assert!(!archive_master.exists());
    assert!(!incoming_master.exists());
    assert!(!incoming_doc.exists());
    assert!(!newer_file.exists());

    // Verify Zero Overwrite `_1` collision inside quarantine for the two `master_copy.bin` files!
    let master_q_paths: Vec<&str> = applied
        .items
        .iter()
        .filter(|i| i.original_path.ends_with("master_copy.bin"))
        .map(|i| i.quarantine_path.as_str())
        .collect();
    assert_eq!(master_q_paths.len(), 2);
    assert!(
        master_q_paths.iter().any(|p| p.ends_with("master_copy.bin")),
        "expected base master_copy.bin in quarantine: {master_q_paths:?}"
    );
    assert!(
        master_q_paths
            .iter()
            .any(|p| p.ends_with("master_copy_1.bin")),
        "expected collided master_copy_1.bin in quarantine: {master_q_paths:?}"
    );
    for p in &master_q_paths {
        assert!(Path::new(p).exists(), "quarantined file must exist at {p}");
    }

    // Verify quarantine batches endpoints
    let (status, body) = send_json(&app, Method::GET, "/api/v1/quarantine/batches", None).await;
    assert_eq!(status, StatusCode::OK);
    let batches: QuarantineBatchListResponse = parse_json(&body);
    assert_eq!(batches.batches.len(), 1);
    assert_eq!(batches.batches[0].id, batch_id);
    assert_eq!(batches.batches[0].quarantined_count, 4);

    let (status, body) = send_json(
        &app,
        Method::GET,
        &format!("/api/v1/quarantine/batches/{batch_id}?page=1&limit=25"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let detail: QuarantineBatchDetail = parse_json(&body);
    assert_eq!(detail.total, 4);
    assert_eq!(detail.items.len(), 4);

    // Create a brand-new file at `incoming/doc.txt` BEFORE Restore to verify `_1` Restore collision!
    let new_user_content = b"brand-new-file-created-after-quarantine";
    fs::write(&incoming_doc, new_user_content).unwrap();

    // 1-Click Batch Restore
    let (status, body) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/quarantine/batches/{batch_id}/restore"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let restored: RestoreBatchResponse = parse_json(&body);
    assert!(restored.errors.is_empty());
    assert_eq!(restored.restored_count, 4);

    // Brand-new file at `incoming/doc.txt` MUST NOT be overwritten!
    assert_eq!(fs::read(&incoming_doc).unwrap(), new_user_content);
    let collided_restore_path = incoming.join("doc_1.txt");
    assert!(
        collided_restore_path.exists(),
        "Restored file must land at doc_1.txt on collision"
    );
    assert_eq!(fs::read(&collided_restore_path).unwrap(), doc_payload);

    // Verify `quarantine_log.restored_path` recorded the exact `_1` path!
    let restored_doc_log = restored
        .items
        .iter()
        .find(|i| i.original_path == incoming_doc.to_string_lossy())
        .expect("restored doc log");
    assert_eq!(restored_doc_log.status, "restored");
    assert_eq!(
        restored_doc_log.restored_path.as_deref(),
        Some(collided_restore_path.to_string_lossy().as_ref())
    );

    // All other files restored cleanly to original locations
    assert!(archive_master.exists());
    assert!(incoming_master.exists());
    assert!(newer_file.exists());
    assert_eq!(fs::read(&archive_master).unwrap(), master_payload);
    assert_eq!(fs::read(&incoming_master).unwrap(), master_payload);
    assert_eq!(fs::read(&newer_file).unwrap(), mtime_payload);

    // Verify batch `restored_at` is now set
    let (status, body) = send_json(
        &app,
        Method::GET,
        &format!("/api/v1/quarantine/batches/{batch_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let detail_after: QuarantineBatchDetail = parse_json(&body);
    assert!(detail_after.batch.restored_at.is_some());
    assert_eq!(detail_after.batch.quarantined_count, 0);
    assert_eq!(detail_after.batch.restored_count, 4);
}

#[tokio::test]
async fn ignore_group_resolve_single_item_restore_and_delete_job_safely() {
    let root = tempdir().expect("create tempdir");
    let db = Database::open_in_memory().expect("in-memory db");
    let app = build_router(AppState::new(db));

    let folder_a = root.path().join("a");
    let folder_b = root.path().join("b");
    let quarantine = root.path().join("quarantine");
    let missing_folder = root.path().join("does_not_exist");

    write_file_with_mtime(&folder_a.join("keep_both.txt"), b"pair-to-ignore", 1_700_000_000);
    write_file_with_mtime(&folder_b.join("keep_both.txt"), b"pair-to-ignore", 1_700_000_100);

    write_file_with_mtime(&folder_a.join("resolve_me.txt"), b"pair-to-resolve", 1_700_000_000);
    write_file_with_mtime(&folder_b.join("resolve_me.txt"), b"pair-to-resolve", 1_700_000_100);

    let (status, body) = send_json(
        &app,
        Method::POST,
        "/api/v1/jobs",
        Some(json!({
            "name": "Ignore & Resolve Test",
            "throttle_profile": "silent",
            "quarantine_dir": quarantine.to_string_lossy(),
            "folders": [
                { "path": folder_a.to_string_lossy(), "priority": 1, "is_read_only": false },
                { "path": folder_b.to_string_lossy(), "priority": 10, "is_read_only": false },
                { "path": missing_folder.to_string_lossy(), "priority": 20, "is_read_only": false }
            ]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let job: Job = parse_json(&body);

    // Start scan — missing folder must be isolated as error without stopping scan!
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/jobs/{}/start", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let finished = wait_for_job_terminal_status(&app, &job.id).await;
    assert_eq!(finished.status, "completed");

    // Fetch groups
    let (status, body) = send_json(
        &app,
        Method::GET,
        &format!("/api/v1/jobs/{}/groups?status=pending", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let groups: PaginatedDuplicateGroups = parse_json(&body);
    assert_eq!(groups.total, 2);

    let ignore_target = groups
        .groups
        .iter()
        .find(|g| g.items.iter().any(|i| i.path.ends_with("keep_both.txt")))
        .expect("keep_both group");
    let resolve_target = groups
        .groups
        .iter()
        .find(|g| g.items.iter().any(|i| i.path.ends_with("resolve_me.txt")))
        .expect("resolve_me group");

    // 1. Ignore first group
    let (status, body) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/groups/{}/ignore", ignore_target.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ignored: IgnoreGroupResponse = parse_json(&body);
    assert_eq!(ignored.status, "ignored");
    assert_eq!(ignored.pairs_added, 1);

    // Re-scan: ignored pair must NOT reappear as pending!
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/jobs/{}/start", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let finished = wait_for_job_terminal_status(&app, &job.id).await;
    assert_eq!(finished.status, "completed");

    let (status, body) = send_json(
        &app,
        Method::GET,
        &format!("/api/v1/jobs/{}/groups?status=pending", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let pending_after_ignore: PaginatedDuplicateGroups = parse_json(&body);
    assert_eq!(pending_after_ignore.total, 1);
    let fresh_resolve_group = &pending_after_ignore.groups[0];
    assert!(fresh_resolve_group
        .items
        .iter()
        .any(|i| i.path.ends_with("resolve_me.txt")));
    let _ = resolve_target; // replaced by fresh pending group after rescan

    // 2. Resolve second group explicitly (move folder_b copy)
    let file_b = fresh_resolve_group
        .items
        .iter()
        .find(|i| i.path == folder_b.join("resolve_me.txt").to_string_lossy())
        .expect("folder_b item");

    let (status, body) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/groups/{}/resolve", fresh_resolve_group.id),
        Some(json!({ "quarantine_file_ids": [file_b.file_id] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let resolved: ResolveGroupResponse = parse_json(&body);
    assert_eq!(resolved.files_moved, 1);
    assert!(!folder_b.join("resolve_me.txt").exists());
    assert!(folder_a.join("resolve_me.txt").exists());

    // 3. Single-item restore via `/api/v1/quarantine/items/{log_id}/restore`
    let log_id = resolved.items[0].id;
    let (status, body) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/quarantine/items/{log_id}/restore"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let restored_item: QuarantineLogItem = parse_json(&body);
    assert_eq!(restored_item.status, "restored");
    assert!(folder_b.join("resolve_me.txt").exists());

    // Restoring the same item again must return 409 Conflict
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/quarantine/items/{log_id}/restore"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // 4. Delete job without touching any user files on disk
    let (status, body) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/v1/jobs/{}", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let deleted: DeleteJobResponse = parse_json(&body);
    assert!(deleted.deleted);
    assert!(folder_a.join("keep_both.txt").exists());
    assert!(folder_b.join("keep_both.txt").exists());
    assert!(folder_a.join("resolve_me.txt").exists());
    assert!(folder_b.join("resolve_me.txt").exists());
}

#[tokio::test]
async fn scan_supports_pause_resume_and_cancel() {
    let root = tempdir().expect("create tempdir");
    let db = Database::open_in_memory().expect("in-memory db");
    let state = AppState::new(db);
    let app = build_router(state.clone());

    let folder = root.path().join("many");
    let quarantine = root.path().join("quarantine");

    // Create 60 files under `silent` profile (5ms pause per file => ~300ms+) so pause/resume/cancel
    // deterministically catch the running scan.
    for i in 0..60 {
        write_file_with_mtime(
            &folder.join(format!("file_{i:03}.txt")),
            format!("content-{i}").as_bytes(),
            1_700_000_000 + i as u64,
        );
    }

    let (status, body) = send_json(
        &app,
        Method::POST,
        "/api/v1/jobs",
        Some(json!({
            "name": "Control Test",
            "throttle_profile": "silent",
            "quarantine_dir": quarantine.to_string_lossy(),
            "folders": [{ "path": folder.to_string_lossy(), "priority": 1, "is_read_only": false }]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let job: Job = parse_json(&body);

    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/jobs/{}/start", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    // Pause
    let (status, body) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/jobs/{}/pause", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let paused: JobActionResponse = parse_json(&body);
    assert_eq!(paused.status, "paused");

    // Resume
    let (status, body) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/jobs/{}/resume", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let resumed: JobActionResponse = parse_json(&body);
    assert_eq!(resumed.status, "running");

    // Cancel returns 200 OK with {"status": "stopping"} immediately without waiting on SQLite
    let (status, body) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/jobs/{}/cancel", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let stopping: JobActionResponse = parse_json(&body);
    assert_eq!(stopping.status, "stopping");

    let final_job = wait_for_job_terminal_status(&app, &job.id).await;
    assert_eq!(final_job.status, "cancelled");

    // Active cancellation entry in AppState must be released cleanly after stop
    assert!(!state.scan_manager.is_job_active(&job.id));
    assert!(
        !state
            .active_scan_cancellations
            .read()
            .unwrap()
            .contains_key(&job.id),
        "Cancellation token must be removed from AppState after scan terminates"
    );

    // Calling cancel again after scan already stopped returns 409 Conflict cleanly
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/jobs/{}/cancel", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn cancel_responds_instantly_while_sqlite_is_busy() {
    let root = tempdir().expect("create tempdir");
    let db = Database::open_in_memory().expect("in-memory db");
    let state = AppState::new(db.clone());
    let app = build_router(state.clone());

    let folder = root.path().join("nas_sim");
    let quarantine = root.path().join("quarantine");
    for i in 0..80 {
        write_file_with_mtime(
            &folder.join(format!("img_{i:03}.bin")),
            &vec![0xAAu8; 4096],
            1_700_000_000 + i as u64,
        );
    }

    let (status, body) = send_json(
        &app,
        Method::POST,
        "/api/v1/jobs",
        Some(json!({
            "name": "Busy SQLite Stop Test",
            "throttle_profile": "silent",
            "quarantine_dir": quarantine.to_string_lossy(),
            "folders": [{ "path": folder.to_string_lossy(), "priority": 1, "is_read_only": false }]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let job: Job = parse_json(&body);

    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/jobs/{}/start", job.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    // Deliberately hold the SQLite connection lock on a blocking thread for 400ms
    // to simulate heavy DB contention on a slow NAS.
    let db_blocker = db.clone();
    let (lock_acquired_tx, lock_acquired_rx) = tokio::sync::oneshot::channel::<()>();
    let blocker_handle = tokio::task::spawn_blocking(move || {
        let _ = db_blocker.with_conn(|_conn| {
            let _ = lock_acquired_tx.send(());
            std::thread::sleep(Duration::from_millis(400));
            Ok(())
        });
    });

    lock_acquired_rx.await.expect("sqlite lock acquired");

    // Stop MUST respond instantly (<150ms) even while SQLite is completely blocked for 400ms!
    let start = std::time::Instant::now();
    let (status, body) = send_json(
        &app,
        Method::POST,
        &format!("/api/v1/jobs/{}/cancel", job.id),
        None,
    )
    .await;
    let elapsed = start.elapsed();

    assert_eq!(status, StatusCode::OK);
    let resp: JobActionResponse = parse_json(&body);
    assert_eq!(resp.status, "stopping");
    assert!(
        elapsed < Duration::from_millis(150),
        "Cancel endpoint waited on SQLite instead of returning instantly: elapsed={elapsed:?}"
    );

    blocker_handle.await.expect("blocker finished");

    let final_job = wait_for_job_terminal_status(&app, &job.id).await;
    assert_eq!(final_job.status, "cancelled");
    assert!(!state.scan_manager.is_job_active(&job.id));
    assert!(!state
        .active_scan_cancellations
        .read()
        .unwrap()
        .contains_key(&job.id));
}
