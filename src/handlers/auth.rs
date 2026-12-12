use crate::auth::security::buat_csrf_token;
use crate::auth::{verifikasi_jwt_dan_muat_user, CurrentUser};
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use axum::extract::State;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::IntoResponse;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Deserialize)]
pub struct LoginReq {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
struct SupabaseTokenResp {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: i64,
}

#[derive(Debug, Serialize)]
pub struct LoginResp {
    pub ok: bool,
    pub email: String,
}

/// Menukar email + password ke Supabase Auth REST API dan menyetel cookie HttpOnly `sb_access_token` + `csrf_token`.
pub async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginReq>,
) -> AppResult<impl IntoResponse> {
    if state.config.supabase_url.trim().is_empty()
        || state.config.supabase_publishable_key.trim().is_empty()
    {
        return Err(AppError::Konfigurasi(
            "SUPABASE_URL dan SUPABASE_PUBLISHABLE_KEY wajib diisi untuk login".into(),
        ));
    }

    let url = format!(
        "{}/auth/v1/token?grant_type=password",
        state.config.supabase_url.trim_end_matches('/')
    );

    let resp = state
        .http_client
        .post(&url)
        .header("apikey", &state.config.supabase_publishable_key)
        .json(&json!({
            "email": req.email.trim(),
            "password": req.password,
        }))
        .send()
        .await
        .map_err(|e| {
            AppError::TidakTerautentikasi(format!("Gagal menghubungi Supabase Auth: {e}"))
        })?;

    if !resp.status().is_success() {
        return Err(AppError::TidakTerautentikasi(
            "Email atau kata sandi salah".into(),
        ));
    }

    let token_resp: SupabaseTokenResp = resp.json().await.map_err(|e| {
        AppError::TidakTerautentikasi(format!("Respon Supabase tidak valid: {e}"))
    })?;

    // Pastikan user juga terdaftar & aktif pada profil_pengguna sebelum menerbitkan sesi
    let user = verifikasi_jwt_dan_muat_user(&state, &token_resp.access_token).await?;

    let max_age = token_resp.expires_in.max(3600);
    let secure_attr = if state.config.cookie_secure {
        "; Secure"
    } else {
        ""
    };
    let cookie_val = format!(
        "sb_access_token={}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}{}",
        token_resp.access_token, max_age, secure_attr
    );
    let csrf = buat_csrf_token(user.id, &state.config.csrf_secret);
    let csrf_cookie = format!(
        "csrf_token={csrf}; SameSite=Lax; Path=/; Max-Age={max_age}{secure_attr}"
    );

    let mut response = Json(LoginResp {
        ok: true,
        email: req.email,
    })
    .into_response();

    if let Ok(hv) = HeaderValue::from_str(&cookie_val) {
        response.headers_mut().append(SET_COOKIE, hv);
    }
    if let Some(ref rt) = token_resp.refresh_token {
        if !rt.trim().is_empty() {
            let rt_cookie = format!(
                "sb_refresh_token={}; HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000{}",
                rt.trim(),
                secure_attr
            );
            if let Ok(hv) = HeaderValue::from_str(&rt_cookie) {
                response.headers_mut().append(SET_COOKIE, hv);
            }
        }
    }
    if let Ok(hv) = HeaderValue::from_str(&csrf_cookie) {
        response.headers_mut().append(SET_COOKIE, hv);
    }

    Ok(response)
}

/// Menukar `sb_refresh_token` ke Supabase Auth untuk memperpanjang sesi tanpa login ulang.
pub async fn tukar_refresh_token_supabase(
    state: &AppState,
    refresh_token: &str,
) -> AppResult<(CurrentUser, String, Option<String>, i64)> {
    if state.config.supabase_url.trim().is_empty()
        || state.config.supabase_publishable_key.trim().is_empty()
    {
        return Err(AppError::TidakTerautentikasi(
            "Konfigurasi Supabase belum lengkap untuk refresh sesi".into(),
        ));
    }

    let url = format!(
        "{}/auth/v1/token?grant_type=refresh_token",
        state.config.supabase_url.trim_end_matches('/')
    );

    let resp = state
        .http_client
        .post(&url)
        .header("apikey", &state.config.supabase_publishable_key)
        .json(&json!({ "refresh_token": refresh_token }))
        .send()
        .await
        .map_err(|e| AppError::TidakTerautentikasi(format!("Gagal refresh sesi: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::TidakTerautentikasi(
            "Sesi telah berakhir, silakan login ulang".into(),
        ));
    }

    let token_resp: SupabaseTokenResp = resp.json().await.map_err(|e| {
        AppError::TidakTerautentikasi(format!("Respon refresh token tidak valid: {e}"))
    })?;

    let user = verifikasi_jwt_dan_muat_user(state, &token_resp.access_token).await?;
    let max_age = token_resp.expires_in.max(3600);
    Ok((user, token_resp.access_token, token_resp.refresh_token, max_age))
}

fn ekstrak_cookie_val(headers: &HeaderMap, key: &str) -> Option<String> {
    let cookie_str = headers.get(COOKIE).and_then(|v| v.to_str().ok())?;
    for part in cookie_str.split(';') {
        let mut kv = part.trim().splitn(2, '=');
        if let (Some(k), Some(v)) = (kv.next(), kv.next()) {
            if k.trim() == key && !v.trim().is_empty() {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

pub async fn refresh_session(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    let rt = ekstrak_cookie_val(&headers, "sb_refresh_token")
        .ok_or_else(|| AppError::TidakTerautentikasi("Refresh token tidak ditemukan".into()))?;
    let (user, access_token, new_rt, max_age) = tukar_refresh_token_supabase(&state, &rt).await?;

    let secure_attr = if state.config.cookie_secure {
        "; Secure"
    } else {
        ""
    };
    let csrf = buat_csrf_token(user.id, &state.config.csrf_secret);
    let access_cookie = format!(
        "sb_access_token={access_token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={max_age}{secure_attr}"
    );
    let csrf_cookie = format!(
        "csrf_token={csrf}; SameSite=Lax; Path=/; Max-Age={max_age}{secure_attr}"
    );

    let mut response = Json(json!({ "ok": true, "csrf_token": csrf })).into_response();
    if let Ok(hv) = HeaderValue::from_str(&access_cookie) {
        response.headers_mut().append(SET_COOKIE, hv);
    }
    if let Some(ref rt_val) = new_rt {
        if !rt_val.trim().is_empty() {
            let rt_cookie = format!(
                "sb_refresh_token={}; HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000{}",
                rt_val.trim(),
                secure_attr
            );
            if let Ok(hv) = HeaderValue::from_str(&rt_cookie) {
                response.headers_mut().append(SET_COOKIE, hv);
            }
        }
    }
    if let Ok(hv) = HeaderValue::from_str(&csrf_cookie) {
        response.headers_mut().append(SET_COOKIE, hv);
    }

    Ok(response)
}

pub async fn logout(State(state): State<AppState>) -> impl IntoResponse {
    let secure_attr = if state.config.cookie_secure {
        "; Secure"
    } else {
        ""
    };
    let cookie_val = format!(
        "sb_access_token=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{}",
        secure_attr
    );
    let rt_clear = format!(
        "sb_refresh_token=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{}",
        secure_attr
    );
    let csrf_clear = format!("csrf_token=; SameSite=Lax; Path=/; Max-Age=0{secure_attr}");

    let mut response = Json(json!({ "ok": true })).into_response();
    if let Ok(hv) = HeaderValue::from_str(&cookie_val) {
        response.headers_mut().append(SET_COOKIE, hv);
    }
    if let Ok(hv) = HeaderValue::from_str(&rt_clear) {
        response.headers_mut().append(SET_COOKIE, hv);
    }
    if let Ok(hv) = HeaderValue::from_str(&csrf_clear) {
        response.headers_mut().append(SET_COOKIE, hv);
    }
    response
}

pub async fn me(user: CurrentUser) -> Json<CurrentUser> {
    Json(user)
}
