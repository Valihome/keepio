use axum::body::Body;
use axum::http::header::{COOKIE, RETRY_AFTER, SET_COOKIE};
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use image::{ImageBuffer, Rgba, RgbaImage};
use keepio_backend::api::auth::AuthStatusResponse;
use keepio_backend::db::dedup::FileUpsertOutcome;
use keepio_backend::db::jobs::{CreateJobInput, JobFolderInput};
use keepio_backend::db::Database;
use keepio_backend::{build_router, AppState};
use serde_json::json;
use tempfile::tempdir;
use tower::ServiceExt;

fn extract_cookie_pair(set_cookie_header: &str) -> String {
    set_cookie_header
        .split(';')
        .next()
        .expect("Set-Cookie must start with name=value")
        .trim()
        .to_string()
}

#[tokio::test]
async fn auth_disabled_when_password_unset_or_empty_allows_direct_access() {
    for password in [None, Some(String::new()), Some("   ".to_string())] {
        let db = Database::open_in_memory().expect("open in-memory db");
        let app = build_router(AppState::new(db).with_password(password));

        let status_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/v1/auth/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(status_resp.status(), StatusCode::OK);
        let status_bytes = status_resp.into_body().collect().await.unwrap().to_bytes();
        let status: AuthStatusResponse = serde_json::from_slice(&status_bytes).unwrap();
        assert_eq!(
            status,
            AuthStatusResponse {
                auth_enabled: false,
                authenticated: true,
            }
        );

        let jobs_resp = app
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/v1/jobs")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(jobs_resp.status(), StatusCode::OK);
    }
}

#[tokio::test]
async fn auth_enabled_blocks_unauthenticated_requests_and_allows_public_routes() {
    let db = Database::open_in_memory().expect("open in-memory db");
    let app = build_router(AppState::new(db).with_password(Some("top-secret-42".to_string())));

    // 1. /api/v1/health stays accessible without auth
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

    // 2. /api/v1/auth/status reports auth_enabled=true, authenticated=false
    let status_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/auth/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(status_resp.status(), StatusCode::OK);
    let body = status_resp.into_body().collect().await.unwrap().to_bytes();
    let status: AuthStatusResponse = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        status,
        AuthStatusResponse {
            auth_enabled: true,
            authenticated: false,
        }
    );

    // 3. Protected routes return 401 without cookie
    for uri in ["/api/v1/jobs", "/api/v1/settings", "/api/v1/files/1/thumbnail"] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::UNAUTHORIZED,
            "Expected 401 for unauthenticated GET {uri}"
        );
    }
}

#[tokio::test]
async fn login_wrong_password_returns_401_and_triggers_429_rate_limit_per_ip() {
    let db = Database::open_in_memory().expect("open in-memory db");
    let app = build_router(AppState::new(db).with_password(Some("correct-horse".to_string())));

    // First 5 failed attempts from IP A -> 401 Unauthorized
    for attempt in 1..=5 {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/auth/login")
                    .header("content-type", "application/json")
                    .header("x-forwarded-for", "198.51.100.10")
                    .body(Body::from(json!({ "password": "wrong-password" }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::UNAUTHORIZED,
            "Attempt {attempt} should return 401"
        );
        assert!(resp.headers().get(SET_COOKIE).is_none());
    }

    // 6th attempt from IP A (even with right password) -> 429 Too Many Requests + Retry-After
    let limited_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/login")
                .header("content-type", "application/json")
                .header("x-forwarded-for", "198.51.100.10")
                .body(Body::from(json!({ "password": "correct-horse" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(limited_resp.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(limited_resp.headers().get(RETRY_AFTER).is_some());

    // Different IP B is not blocked and can log in cleanly
    let other_ip_resp = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/login")
                .header("content-type", "application/json")
                .header("x-forwarded-for", "198.51.100.99")
                .body(Body::from(json!({ "password": "correct-horse" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(other_ip_resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn login_sets_httponly_cookie_allows_jobs_and_thumbnails_and_logout_invalidates_session() {
    let dir = tempdir().expect("create tempdir");
    let media_dir = dir.path().join("media");
    let quarantine_dir = dir.path().join("quarantine");
    let cache_dir = dir.path().join("thumbs");
    std::fs::create_dir_all(&media_dir).unwrap();
    std::fs::create_dir_all(&quarantine_dir).unwrap();

    // Create a valid PNG image so thumbnail generation returns 200 image/jpeg
    let img_path = media_dir.join("sample.png");
    let img: RgbaImage = ImageBuffer::from_pixel(64, 64, Rgba([30, 120, 220, 255]));
    img.save(&img_path).expect("save sample png");

    let db = Database::open_in_memory().expect("open in-memory db");
    let job = db
        .create_job(&CreateJobInput {
            name: "Auth Thumb Job".to_string(),
            throttle_profile: Some("silent".to_string()),
            scan_mode: Some("exact".to_string()),
            quarantine_dir: quarantine_dir.to_string_lossy().to_string(),
            folders: vec![JobFolderInput {
                path: media_dir.to_string_lossy().to_string(),
                priority: Some(10),
                is_read_only: Some(false),
            }],
            ..Default::default()
        })
        .expect("create job");
    let size = std::fs::metadata(&img_path).unwrap().len() as i64;
    let file_id = match db
        .upsert_indexed_file(
            job.folders[0].id,
            &img_path.to_string_lossy(),
            size,
            1_700_000_000,
            1_700_000_000,
        )
        .unwrap()
    {
        FileUpsertOutcome::Inserted { id }
        | FileUpsertOutcome::Updated { id }
        | FileUpsertOutcome::Unchanged { id } => id,
    };

    let state = AppState::new(db)
        .with_thumbnail_cache_dir(&cache_dir)
        .with_password(Some("my-nas-password".to_string()));
    let app = build_router(state);

    // 1. Login over HTTP -> HttpOnly, SameSite=Lax, Path=/, NO Secure flag
    let login_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(json!({ "password": "my-nas-password" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login_resp.status(), StatusCode::OK);
    let set_cookie = login_resp
        .headers()
        .get(SET_COOKIE)
        .expect("login must return Set-Cookie")
        .to_str()
        .unwrap()
        .to_string();
    assert!(set_cookie.starts_with("keepio_session="));
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Lax"));
    assert!(set_cookie.contains("Path=/"));
    assert!(!set_cookie.contains("Secure"));

    let cookie_pair = extract_cookie_pair(&set_cookie);

    // 2. Login behind HTTPS reverse proxy -> includes Secure flag
    let https_login_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/login")
                .header("content-type", "application/json")
                .header("x-forwarded-proto", "https")
                .body(Body::from(json!({ "password": "my-nas-password" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(https_login_resp.status(), StatusCode::OK);
    let https_cookie = https_login_resp
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(https_cookie.contains("; Secure"));

    // 3. Authenticated GET /api/v1/auth/status -> authenticated=true
    let status_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/auth/status")
                .header(COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status_bytes = status_resp.into_body().collect().await.unwrap().to_bytes();
    let status: AuthStatusResponse = serde_json::from_slice(&status_bytes).unwrap();
    assert_eq!(
        status,
        AuthStatusResponse {
            auth_enabled: true,
            authenticated: true,
        }
    );

    // 4. Authenticated GET /api/v1/jobs -> 200 OK
    let jobs_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/jobs")
                .header(COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(jobs_resp.status(), StatusCode::OK);

    // 5. Authenticated GET /api/v1/files/{id}/thumbnail -> 200 OK (same cookie works for <img>)
    let thumb_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/files/{file_id}/thumbnail"))
                .header(COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(thumb_resp.status(), StatusCode::OK);

    // 6. POST /api/v1/auth/logout -> clears cookie and invalidates session
    let logout_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/logout")
                .header(COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(logout_resp.status(), StatusCode::OK);
    let clear_cookie = logout_resp
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(clear_cookie.contains("Max-Age=0"));

    // 7. Reusing the logged-out cookie must now return 401 Unauthorized
    let after_logout_resp = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/jobs")
                .header(COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_logout_resp.status(), StatusCode::UNAUTHORIZED);
}
