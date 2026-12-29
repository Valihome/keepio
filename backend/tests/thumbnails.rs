use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use image::{ImageBuffer, Rgba, RgbaImage};
use keepio_backend::db::dedup::FileUpsertOutcome;
use keepio_backend::db::jobs::{CreateJobInput, JobFolderInput};
use keepio_backend::db::Database;
use keepio_backend::{build_router, AppState};
use tempfile::tempdir;
use tower::ServiceExt;

fn create_test_folder_id(db: &Database, folder_path: &std::path::Path, q_dir: &std::path::Path) -> i64 {
    let job = db
        .create_job(&CreateJobInput {
            name: "Thumb Test Job".to_string(),
            throttle_profile: Some("silent".to_string()),
            scan_mode: Some("exact".to_string()),
            quarantine_dir: q_dir.to_string_lossy().to_string(),
            folders: vec![JobFolderInput {
                path: folder_path.to_string_lossy().to_string(),
                priority: Some(10),
                is_read_only: Some(false),
            }],
            ..Default::default()
        })
        .expect("create job");

    job.folders[0].id
}

fn insert_indexed_file(db: &Database, folder_id: i64, path: &std::path::Path, mtime: i64) -> i64 {
    let size = std::fs::metadata(path).expect("file metadata").len() as i64;
    match db
        .upsert_indexed_file(folder_id, &path.to_string_lossy(), size, mtime, 1_700_000_000)
        .expect("upsert indexed file")
    {
        FileUpsertOutcome::Inserted { id }
        | FileUpsertOutcome::Updated { id }
        | FileUpsertOutcome::Unchanged { id } => id,
    }
}

#[tokio::test]
async fn thumbnail_generates_valid_jpeg_and_serves_from_disk_cache() {
    let dir = tempdir().expect("create tempdir");
    let data_dir = dir.path().join("data");
    let media_dir = dir.path().join("media");
    let quarantine_dir = dir.path().join("quarantine");
    std::fs::create_dir_all(&media_dir).unwrap();
    std::fs::create_dir_all(&quarantine_dir).unwrap();

    let db_path = data_dir.join("keepio.db");
    let db = Database::open(&db_path).expect("open db");
    let folder_id = create_test_folder_id(&db, &media_dir, &quarantine_dir);

    // Create a valid 800x400 RGBA PNG image with transparency
    let img_path = media_dir.join("sample_photo.png");
    let img: RgbaImage = ImageBuffer::from_fn(800, 400, |x, y| {
        if x < 400 {
            Rgba([30, 144, 255, 255])
        } else {
            Rgba([255, 165, 0, ((y % 256) as u8)])
        }
    });
    img.save(&img_path).expect("save test PNG");

    let file_id = insert_indexed_file(&db, folder_id, &img_path, 1_700_000_123);
    let state = AppState::new(db);
    let expected_cache_dir = data_dir.join("thumbnails");
    assert_eq!(state.thumbnail_cache_dir, expected_cache_dir);

    let app = build_router(state);

    // 1. First request -> generates thumbnail (MISS)
    let resp1 = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/files/{file_id}/thumbnail"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp1.status(), StatusCode::OK);
    assert_eq!(
        resp1.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()),
        Some("image/jpeg")
    );
    assert_eq!(
        resp1.headers().get(CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("public, max-age=86400")
    );
    assert_eq!(
        resp1
            .headers()
            .get("x-keepio-cache")
            .and_then(|v| v.to_str().ok()),
        Some("MISS")
    );

    let bytes1 = resp1.into_body().collect().await.unwrap().to_bytes();
    let decoded = image::load_from_memory(&bytes1).expect("decode generated thumbnail JPEG");
    assert_eq!(decoded.width(), 256);
    assert_eq!(decoded.height(), 128);

    // Verify a deterministic cached JPEG file now exists inside data/thumbnails
    let cached_files: Vec<_> = std::fs::read_dir(&expected_cache_dir)
        .expect("read thumbnails cache dir")
        .filter_map(Result::ok)
        .collect();
    assert_eq!(cached_files.len(), 1);
    assert!(
        cached_files[0]
            .path()
            .extension()
            .and_then(|e| e.to_str())
            == Some("jpg")
    );

    // 2. Remove the original source file and request again -> must serve directly from cache (HIT)
    std::fs::remove_file(&img_path).expect("remove source image to prove cache hit");

    let resp2 = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/files/{file_id}/thumbnail"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp2.status(), StatusCode::OK);
    assert_eq!(
        resp2.headers().get(CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("public, max-age=86400")
    );
    assert_eq!(
        resp2
            .headers()
            .get("x-keepio-cache")
            .and_then(|v| v.to_str().ok()),
        Some("HIT")
    );

    let bytes2 = resp2.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(bytes1, bytes2);
}

#[tokio::test]
async fn thumbnail_preview_size_and_query_validation() {
    let dir = tempdir().expect("create tempdir");
    let media_dir = dir.path().join("media");
    let quarantine_dir = dir.path().join("quarantine");
    std::fs::create_dir_all(&media_dir).unwrap();
    std::fs::create_dir_all(&quarantine_dir).unwrap();

    let db = Database::open(dir.path().join("keepio.db")).expect("open db");
    let folder_id = create_test_folder_id(&db, &media_dir, &quarantine_dir);

    let img_path = media_dir.join("wide.bmp");
    let img = image::RgbImage::from_fn(2000, 1000, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
    });
    img.save(&img_path).expect("save test BMP");

    let file_id = insert_indexed_file(&db, folder_id, &img_path, 1_700_000_555);
    let app = build_router(AppState::new(db));

    // Preview size -> max 1280px longest side
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/files/{file_id}/thumbnail?size=preview"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let decoded = image::load_from_memory(&bytes).expect("decode preview JPEG");
    assert_eq!(decoded.width(), 1280);
    assert_eq!(decoded.height(), 640);

    // Invalid size query -> 400 Bad Request
    let bad_resp = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/files/{file_id}/thumbnail?size=huge"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn thumbnail_returns_404_on_missing_id_and_handles_non_image_and_corrupt_files_cleanly() {
    let dir = tempdir().expect("create tempdir");
    let media_dir = dir.path().join("media");
    let quarantine_dir = dir.path().join("quarantine");
    std::fs::create_dir_all(&media_dir).unwrap();
    std::fs::create_dir_all(&quarantine_dir).unwrap();

    let db = Database::open(dir.path().join("keepio.db")).expect("open db");
    let folder_id = create_test_folder_id(&db, &media_dir, &quarantine_dir);

    let text_path = media_dir.join("notes.txt");
    std::fs::write(&text_path, b"Plain text document, definitely not an image.").unwrap();
    let text_file_id = insert_indexed_file(&db, folder_id, &text_path, 1_700_000_200);

    let corrupt_jpg_path = media_dir.join("corrupt.jpg");
    // Starts with JPEG SOI magic bytes followed by invalid garbage
    std::fs::write(&corrupt_jpg_path, [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x01, 0x42, 0x99]).unwrap();
    let corrupt_file_id = insert_indexed_file(&db, folder_id, &corrupt_jpg_path, 1_700_000_201);

    let app = build_router(AppState::new(db));

    // 1. Non-existent ID -> 404 Not Found
    let missing_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/files/999999/thumbnail")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);

    // 2. Text file (non-image) -> 415 Unsupported Media Type (no 500, no panic)
    let text_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/files/{text_file_id}/thumbnail"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(text_resp.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);

    // 3. Corrupt JPEG -> 415 Unsupported Media Type (no 500, no panic)
    let corrupt_resp = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/files/{corrupt_file_id}/thumbnail"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(corrupt_resp.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
}
