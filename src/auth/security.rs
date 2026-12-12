use crate::state::AppState;
use axum::body::Body;
use axum::extract::State;
use axum::http::header::{AUTHORIZATION, COOKIE};
use axum::http::{Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Menghasilkan token CSRF deterministik terikat pada sesi pengguna & `csrf_secret`.
pub fn buat_csrf_token(user_id: Uuid, csrf_secret: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("csrf:{user_id}:{csrf_secret}").as_bytes());
    hex::encode(hasher.finalize())
}

fn ambil_cookie(cookie_header: &str, key: &str) -> Option<String> {
    for part in cookie_header.split(';') {
        let mut kv = part.trim().splitn(2, '=');
        if let (Some(k), Some(v)) = (kv.next(), kv.next()) {
            if k.trim() == key && !v.trim().is_empty() {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

/// Middleware perlindungan CSRF untuk sesi berbasis Cookie (`sb_access_token`)
/// serta pembatasan laju permintaan (*rate limiting*) berbasis IP/klien.
pub async fn security_middleware(
    State(state): State<AppState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    let method = req.method().clone();

    // 1. Rate limiting (khusus /auth/login lebih ketat: 20 req/menit, endpoint lain: 600 req/menit)
    let client_key = req
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "local".to_string());

    let is_login = path == "/auth/login";
    let bucket_key = if is_login {
        format!("login:{client_key}")
    } else {
        format!("api:{client_key}")
    };
    let max_per_min: u32 = if is_login { 20 } else { 600 };

    {
        let mut guard = state.rate_limiter.lock().await;
        let now = Instant::now();
        let entry = guard.entry(bucket_key).or_insert((now, 0));
        if now.duration_since(entry.0) >= Duration::from_secs(60) {
            *entry = (now, 1);
        } else {
            entry.1 += 1;
            if entry.1 > max_per_min {
                return (
                    StatusCode::TOO_MANY_REQUESTS,
                    Json(json!({ "error": "Terlalu banyak permintaan, silakan coba sesaat lagi" })),
                )
                    .into_response();
            }
        }
        if guard.len() > 5_000 {
            guard.retain(|_, (ts, _)| now.duration_since(*ts) < Duration::from_secs(120));
        }
    }

    // 2. Verifikasi CSRF untuk metode mutasi yang memakai autentikasi Cookie browser
    let is_mutating = matches!(
        method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    if is_mutating && path != "/auth/login" && path != "/auth/logout" && path != "/auth/refresh" {
        let has_bearer = req
            .headers()
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim_start().to_lowercase().starts_with("bearer "))
            .unwrap_or(false);

        if !has_bearer {
            if let Some(cookie_str) = req.headers().get(COOKIE).and_then(|v| v.to_str().ok()) {
                if ambil_cookie(cookie_str, "sb_access_token").is_some() {
                    let cookie_csrf = ambil_cookie(cookie_str, "csrf_token");
                    let header_csrf = req
                        .headers()
                        .get("x-csrf-token")
                        .and_then(|v| v.to_str().ok())
                        .map(|s| s.trim().to_string());

                    match (cookie_csrf, header_csrf) {
                        (Some(c), Some(h)) if !c.is_empty() && c == h => {}
                        _ => {
                            return (
                                StatusCode::FORBIDDEN,
                                Json(json!({ "error": "Token CSRF tidak valid atau hilang" })),
                            )
                                .into_response();
                        }
                    }
                }
            }
        }
    }

    next.run(req).await
}
