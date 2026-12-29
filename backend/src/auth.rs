use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::ConnectInfo;
use axum::http::header::COOKIE;
use axum::http::{HeaderMap, Uri};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// HttpOnly session cookie name used for Keepio password protection.
pub const SESSION_COOKIE_NAME: &str = "keepio_session";
/// Session lifetime (7 days).
pub const SESSION_TTL_SECS: u64 = 7 * 24 * 60 * 60;
/// Maximum failed login attempts allowed per IP within the rate-limit window.
pub const LOGIN_RATE_LIMIT_MAX_FAILURES: usize = 5;
/// Sliding window duration for per-IP login rate limiting (60 seconds).
pub const LOGIN_RATE_LIMIT_WINDOW_SECS: u64 = 60;
const MAX_ACTIVE_SESSIONS: usize = 1024;
const MAX_TRACKED_IPS: usize = 4096;

/// Manages optional password authentication, in-memory HttpOnly sessions, and per-IP login rate limits.
#[derive(Clone)]
pub struct AuthManager {
    inner: Arc<AuthInner>,
}

struct AuthInner {
    hmac_key: [u8; 32],
    expected_digest: Option<[u8; 32]>,
    sessions: Mutex<HashMap<String, Instant>>,
    failed_attempts: Mutex<HashMap<String, Vec<Instant>>>,
}

impl AuthManager {
    /// Creates an auth manager with password protection disabled.
    pub fn disabled() -> Self {
        Self::from_password(None)
    }

    /// Creates an auth manager from an optional `KEEPIO_PASSWORD` value.
    /// Empty or whitespace-only strings disable authentication.
    pub fn from_password(password: Option<&str>) -> Self {
        let hmac_key = generate_random_32_bytes();
        let expected_digest = password
            .filter(|p| !p.trim().is_empty())
            .map(|p| *blake3::keyed_hash(&hmac_key, p.as_bytes()).as_bytes());

        Self {
            inner: Arc::new(AuthInner {
                hmac_key,
                expected_digest,
                sessions: Mutex::new(HashMap::new()),
                failed_attempts: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// Returns `true` when `KEEPIO_PASSWORD` is configured and auth protection is active.
    pub fn is_enabled(&self) -> bool {
        self.inner.expected_digest.is_some()
    }

    /// Verifies `candidate` against the configured password in constant time
    /// using a per-process keyed BLAKE3 digest (preventing both content and length timing leaks).
    pub fn verify_password(&self, candidate: &str) -> bool {
        let Some(expected) = self.inner.expected_digest.as_ref() else {
            return true;
        };
        let actual = blake3::keyed_hash(&self.inner.hmac_key, candidate.as_bytes());
        constant_time_eq_32(actual.as_bytes(), expected)
    }

    /// Checks whether `client_ip` has exceeded the per-minute failed login threshold.
    /// Returns `Err(retry_after_secs)` if rate-limited.
    pub fn check_rate_limit(&self, client_ip: &str) -> Result<(), u64> {
        let now = Instant::now();
        let window = Duration::from_secs(LOGIN_RATE_LIMIT_WINDOW_SECS);
        let mut guard = self
            .inner
            .failed_attempts
            .lock()
            .expect("failed_attempts mutex poisoned");

        if let Some(timestamps) = guard.get_mut(client_ip) {
            timestamps.retain(|&ts| now.saturating_duration_since(ts) < window);
            if timestamps.len() >= LOGIN_RATE_LIMIT_MAX_FAILURES {
                let oldest = timestamps.iter().copied().min().unwrap_or(now);
                let elapsed = now.saturating_duration_since(oldest);
                let remaining = window.saturating_sub(elapsed).as_secs().max(1);
                return Err(remaining);
            }
            if timestamps.is_empty() {
                guard.remove(client_ip);
            }
        }
        Ok(())
    }

    /// Records a failed login attempt for `client_ip`.
    pub fn record_failed_login(&self, client_ip: &str) {
        let now = Instant::now();
        let window = Duration::from_secs(LOGIN_RATE_LIMIT_WINDOW_SECS);
        let mut guard = self
            .inner
            .failed_attempts
            .lock()
            .expect("failed_attempts mutex poisoned");

        // Opportunistic cleanup to keep tracked IP map bounded under abuse.
        if guard.len() >= MAX_TRACKED_IPS {
            guard.retain(|_, list| {
                list.retain(|&ts| now.saturating_duration_since(ts) < window);
                !list.is_empty()
            });
        }

        let entry = guard.entry(client_ip.to_string()).or_default();
        entry.retain(|&ts| now.saturating_duration_since(ts) < window);
        entry.push(now);
    }

    /// Clears failed login tracking for `client_ip` after a successful login.
    pub fn clear_failed_logins(&self, client_ip: &str) {
        let mut guard = self
            .inner
            .failed_attempts
            .lock()
            .expect("failed_attempts mutex poisoned");
        guard.remove(client_ip);
    }

    /// Creates a new cryptographically random 32-byte session token (64 hex chars) with 7-day TTL.
    pub fn create_session(&self) -> String {
        let token = bytes_to_lower_hex(&generate_random_32_bytes());
        let now = Instant::now();
        let expires_at = now + Duration::from_secs(SESSION_TTL_SECS);

        let mut guard = self
            .inner
            .sessions
            .lock()
            .expect("sessions mutex poisoned");

        // Evict expired sessions first.
        guard.retain(|_, &mut exp| exp > now);

        // If still over cap, evict oldest-expiring entry.
        if guard.len() >= MAX_ACTIVE_SESSIONS {
            if let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, exp)| *exp)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_key);
            }
        }

        guard.insert(token.clone(), expires_at);
        token
    }

    /// Returns `true` if `token` corresponds to an active, unexpired session.
    pub fn validate_session(&self, token: &str) -> bool {
        if token.is_empty() {
            return false;
        }
        let now = Instant::now();
        let mut guard = self
            .inner
            .sessions
            .lock()
            .expect("sessions mutex poisoned");

        match guard.get(token).copied() {
            Some(exp) if exp > now => true,
            Some(_) => {
                guard.remove(token);
                false
            }
            None => false,
        }
    }

    /// Invalidates a session token immediately.
    pub fn invalidate_session(&self, token: &str) {
        let mut guard = self
            .inner
            .sessions
            .lock()
            .expect("sessions mutex poisoned");
        guard.remove(token);
    }

    /// Checks whether incoming request headers carry a valid session cookie.
    pub fn is_request_authenticated(&self, headers: &HeaderMap) -> bool {
        if !self.is_enabled() {
            return true;
        }
        match extract_session_cookie(headers) {
            Some(token) => self.validate_session(&token),
            None => false,
        }
    }
}

/// Generates 32 cryptographically random bytes by hashing 3 fresh OS-CSPRNG UUIDv4 values
/// (366 bits of CSPRNG entropy via `getrandom`) with SHA-256.
fn generate_random_32_bytes() -> [u8; 32] {
    let mut hasher = Sha256::new();
    for _ in 0..3 {
        hasher.update(Uuid::new_v4().as_bytes());
    }
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Constant-time 32-byte slice comparison preventing early-exit timing leaks.
fn constant_time_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff: u8 = 0;
    for i in 0..32 {
        diff |= a[i] ^ b[i];
    }
    std::hint::black_box(diff) == 0
}

fn bytes_to_lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Extracts the `keepio_session` cookie value from HTTP `Cookie` headers.
pub fn extract_session_cookie(headers: &HeaderMap) -> Option<String> {
    for header_val in headers.get_all(COOKIE) {
        let Ok(raw) = header_val.to_str() else {
            continue;
        };
        for pair in raw.split(';') {
            let Some((name, value)) = pair.trim().split_once('=') else {
                continue;
            };
            if name.trim() == SESSION_COOKIE_NAME {
                let cleaned = value.trim();
                if !cleaned.is_empty() {
                    return Some(cleaned.to_string());
                }
            }
        }
    }
    None
}

/// Detects whether the request arrived over HTTPS (directly or behind a reverse proxy / Cloudflare Tunnel).
pub fn is_https_request(headers: &HeaderMap, uri: &Uri) -> bool {
    if uri
        .scheme_str()
        .is_some_and(|s| s.eq_ignore_ascii_case("https"))
    {
        return true;
    }

    if let Some(proto) = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
    {
        if proto
            .split(',')
            .next()
            .map(str::trim)
            .is_some_and(|p| p.eq_ignore_ascii_case("https"))
        {
            return true;
        }
    }

    if let Some(fwd) = headers.get("forwarded").and_then(|v| v.to_str().ok()) {
        if fwd.to_ascii_lowercase().contains("proto=https") {
            return true;
        }
    }

    false
}

/// Formats the `Set-Cookie` header value for an authenticated Keepio session.
pub fn build_session_cookie(token: &str, secure: bool) -> String {
    if secure {
        format!(
            "{SESSION_COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={SESSION_TTL_SECS}; Secure"
        )
    } else {
        format!(
            "{SESSION_COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={SESSION_TTL_SECS}"
        )
    }
}

/// Formats the `Set-Cookie` header value that clears `keepio_session` on logout.
pub fn build_clear_cookie(secure: bool) -> String {
    if secure {
        format!("{SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0; Secure")
    } else {
        format!("{SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0")
    }
}

/// Resolves the best client IP identifier for login rate limiting
/// (Cloudflare `CF-Connecting-IP` > `X-Forwarded-For` > `X-Real-IP` > socket peer IP > `"local"`).
pub fn extract_client_ip(
    headers: &HeaderMap,
    connect_info: Option<&ConnectInfo<SocketAddr>>,
) -> String {
    if let Some(ip) = headers
        .get("cf-connecting-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return ip.to_string();
    }

    if let Some(xff) = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
    {
        if let Some(first) = xff.split(',').next().map(str::trim).filter(|s| !s.is_empty()) {
            return first.to_string();
        }
    }

    if let Some(real_ip) = headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return real_ip.to_string();
    }

    if let Some(ConnectInfo(addr)) = connect_info {
        return addr.ip().to_string();
    }

    "local".to_string()
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, HeaderValue, Uri};

    use super::{
        build_clear_cookie, build_session_cookie, extract_session_cookie, is_https_request,
        AuthManager, LOGIN_RATE_LIMIT_MAX_FAILURES,
    };

    #[test]
    fn disabled_auth_treats_blank_password_as_disabled() {
        assert!(!AuthManager::disabled().is_enabled());
        assert!(!AuthManager::from_password(Some("")).is_enabled());
        assert!(!AuthManager::from_password(Some("   ")).is_enabled());
        assert!(AuthManager::from_password(Some("s3cr3t!")).is_enabled());
    }

    #[test]
    fn password_verification_and_session_lifecycle() {
        let auth = AuthManager::from_password(Some("super-secret-pass"));
        assert!(auth.verify_password("super-secret-pass"));
        assert!(!auth.verify_password("super-secret-pas"));
        assert!(!auth.verify_password("wrong"));
        assert!(!auth.verify_password(""));

        let token = auth.create_session();
        assert_eq!(token.len(), 64, "32 random bytes encode to 64 hex chars");
        assert!(auth.validate_session(&token));
        assert!(!auth.validate_session("invalid-token"));

        auth.invalidate_session(&token);
        assert!(!auth.validate_session(&token));
    }

    #[test]
    fn rate_limiter_blocks_after_five_failures_per_ip_independently() {
        let auth = AuthManager::from_password(Some("secret"));
        for _ in 0..LOGIN_RATE_LIMIT_MAX_FAILURES {
            assert!(auth.check_rate_limit("203.0.113.10").is_ok());
            auth.record_failed_login("203.0.113.10");
        }
        assert!(auth.check_rate_limit("203.0.113.10").is_err());
        // Different IP remains unaffected.
        assert!(auth.check_rate_limit("203.0.113.11").is_ok());

        auth.clear_failed_logins("203.0.113.10");
        assert!(auth.check_rate_limit("203.0.113.10").is_ok());
    }

    #[test]
    fn cookie_parsing_and_https_detection() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "cookie",
            HeaderValue::from_static("theme=dark; keepio_session=abc123; other=1"),
        );
        assert_eq!(extract_session_cookie(&headers).as_deref(), Some("abc123"));

        let http_uri: Uri = "/api/v1/auth/login".parse().unwrap();
        assert!(!is_https_request(&headers, &http_uri));
        assert!(!build_session_cookie("tok", false).contains("Secure"));
        assert!(build_session_cookie("tok", false).contains("HttpOnly"));
        assert!(build_session_cookie("tok", false).contains("SameSite=Lax"));

        headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        assert!(is_https_request(&headers, &http_uri));
        assert!(build_session_cookie("tok", true).contains("; Secure"));
        assert!(build_clear_cookie(true).contains("Max-Age=0; Secure"));
    }
}
