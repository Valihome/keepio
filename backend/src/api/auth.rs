use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{RETRY_AFTER, SET_COOKIE};
use axum::http::{Extensions, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::auth::{
    build_clear_cookie, build_session_cookie, extract_client_ip, extract_session_cookie,
    is_https_request,
};
use crate::error::AppError;
use crate::AppState;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthStatusResponse {
    pub auth_enabled: bool,
    pub authenticated: bool,
}

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub password: String,
}

/// `GET /api/v1/auth/status`
pub async fn get_auth_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Json<AuthStatusResponse> {
    let auth_enabled = state.auth.is_enabled();
    let authenticated = state.auth.is_request_authenticated(&headers);
    Json(AuthStatusResponse {
        auth_enabled,
        authenticated,
    })
}

/// `POST /api/v1/auth/login`
pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    extensions: Extensions,
    Json(payload): Json<LoginRequest>,
) -> Response {
    if !state.auth.is_enabled() {
        return Json(AuthStatusResponse {
            auth_enabled: false,
            authenticated: true,
        })
        .into_response();
    }

    let connect_info = extensions.get::<ConnectInfo<SocketAddr>>();
    let client_ip = extract_client_ip(&headers, connect_info);

    if let Err(retry_after) = state.auth.check_rate_limit(&client_ip) {
        let mut resp = AppError::TooManyRequests(
            "Too many failed login attempts. Please wait a minute and try again.".to_string(),
        )
        .into_response();
        if let Ok(val) = HeaderValue::from_str(&retry_after.to_string()) {
            resp.headers_mut().insert(RETRY_AFTER, val);
        }
        return resp;
    }

    if !state.auth.verify_password(&payload.password) {
        state.auth.record_failed_login(&client_ip);
        return AppError::Unauthorized("Invalid password".to_string()).into_response();
    }

    state.auth.clear_failed_logins(&client_ip);
    let token = state.auth.create_session();
    let secure = is_https_request(&headers, &uri);
    let cookie = build_session_cookie(&token, secure);

    let mut resp = (
        StatusCode::OK,
        Json(AuthStatusResponse {
            auth_enabled: true,
            authenticated: true,
        }),
    )
        .into_response();

    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(SET_COOKIE, val);
    }

    resp
}

/// `POST /api/v1/auth/logout`
pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(token) = extract_session_cookie(&headers) {
        state.auth.invalidate_session(&token);
    }

    let auth_enabled = state.auth.is_enabled();
    let secure = is_https_request(&headers, &uri);
    let clear_cookie = build_clear_cookie(secure);

    let mut resp = (
        StatusCode::OK,
        Json(AuthStatusResponse {
            auth_enabled,
            authenticated: !auth_enabled,
        }),
    )
        .into_response();

    if let Ok(val) = HeaderValue::from_str(&clear_cookie) {
        resp.headers_mut().insert(SET_COOKIE, val);
    }

    resp
}

/// Auth middleware protecting all `/api/v1/*` routes when `KEEPIO_PASSWORD` is configured,
/// while keeping `/health` and `/auth/*` publicly accessible.
pub async fn require_auth(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    if !state.auth.is_enabled() || req.method() == Method::OPTIONS {
        return next.run(req).await;
    }

    let path = req.uri().path();
    if is_public_api_path(path) {
        return next.run(req).await;
    }

    if state.auth.is_request_authenticated(req.headers()) {
        return next.run(req).await;
    }

    AppError::Unauthorized("Authentication required".to_string()).into_response()
}

fn is_public_api_path(path: &str) -> bool {
    matches!(
        path,
        "/health"
            | "/auth/status"
            | "/auth/login"
            | "/auth/logout"
            | "/api/v1/health"
            | "/api/v1/auth/status"
            | "/api/v1/auth/login"
            | "/api/v1/auth/logout"
    )
}
