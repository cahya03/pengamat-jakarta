pub mod security;

use crate::error::{AppError, AppResult};
use crate::state::{AppState, CachedJwks};
use axum::extract::FromRequestParts;
use axum::http::header::{AUTHORIZATION, COOKIE};
use axum::http::request::Parts;
use jsonwebtoken::jwk::AlgorithmParameters;
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Peran pengguna PENGAMAT-JAKARTA.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Peran {
    Admin,
    Analis,
    Pimpinan,
}

impl Peran {
    pub fn as_str(self) -> &'static str {
        match self {
            Peran::Admin => "admin",
            Peran::Analis => "analis",
            Peran::Pimpinan => "pimpinan",
        }
    }

    pub fn from_db(value: &str) -> Option<Self> {
        match value {
            "admin" => Some(Peran::Admin),
            "analis" => Some(Peran::Analis),
            "pimpinan" => Some(Peran::Pimpinan),
            _ => None,
        }
    }
}

/// Representasi pengguna terautentikasi yang lolos verifikasi JWT dan cek `profil_pengguna`.
#[derive(Debug, Clone, Serialize)]
pub struct CurrentUser {
    pub id: Uuid,
    pub email: String,
    pub nama: String,
    pub role: Peran,
}

/// Extractor khusus role `admin`.
#[derive(Debug, Clone)]
pub struct AdminUser(pub CurrentUser);

/// Extractor khusus role `analis` atau `admin`.
#[derive(Debug, Clone)]
pub struct AnalisOrAdminUser(pub CurrentUser);

#[derive(Debug, Deserialize)]
struct SupabaseClaims {
    sub: String,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    exp: Option<usize>,
}

fn ekstrak_token_dari_parts(parts: &Parts) -> Option<String> {
    if let Some(auth_val) = parts
        .headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        let trimmed = auth_val.trim();
        if let Some(token) = trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
        {
            let tok = token.trim();
            if !tok.is_empty() {
                return Some(tok.to_string());
            }
        }
    }

    if let Some(cookie_header) = parts.headers.get(COOKIE).and_then(|v| v.to_str().ok()) {
        for segment in cookie_header.split(';') {
            let mut kv = segment.trim().splitn(2, '=');
            if let (Some(k), Some(v)) = (kv.next(), kv.next()) {
                if k.trim() == "sb_access_token" && !v.trim().is_empty() {
                    return Some(v.trim().to_string());
                }
            }
        }
    }

    None
}

async fn ambil_jwks(state: &AppState, force_refresh: bool) -> AppResult<jsonwebtoken::jwk::JwkSet> {
    if !force_refresh {
        let guard = state.jwks_cache.read().await;
        if let Some(cached) = guard.as_ref() {
            if cached.fetched_at.elapsed() < Duration::from_secs(600) {
                return Ok(cached.jwks.clone());
            }
        }
    }

    if state.config.supabase_url.trim().is_empty() {
        return Err(AppError::TidakTerautentikasi(
            "SUPABASE_URL belum dikonfigurasi untuk verifikasi JWKS".into(),
        ));
    }

    let jwks_url = format!(
        "{}/auth/v1/.well-known/jwks.json",
        state.config.supabase_url.trim_end_matches('/')
    );
    let resp = state
        .http_client
        .get(&jwks_url)
        .send()
        .await
        .map_err(|e| AppError::TidakTerautentikasi(format!("Gagal mengambil JWKS: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::TidakTerautentikasi(format!(
            "Endpoint JWKS mengembalikan status {}",
            resp.status()
        )));
    }

    let jwks: jsonwebtoken::jwk::JwkSet = resp
        .json()
        .await
        .map_err(|e| AppError::TidakTerautentikasi(format!("Format JWKS tidak valid: {e}")))?;

    let mut guard = state.jwks_cache.write().await;
    *guard = Some(CachedJwks {
        jwks: jwks.clone(),
        fetched_at: Instant::now(),
    });

    Ok(jwks)
}

/// Memverifikasi JWT Supabase (mendukung HS256 maupun ES256/RS256 via JWKS).
pub async fn verifikasi_jwt_dan_muat_user(
    state: &AppState,
    token: &str,
) -> AppResult<CurrentUser> {
    let header = decode_header(token)
        .map_err(|e| AppError::TidakTerautentikasi(format!("Header JWT tidak valid: {e}")))?;

    let claims: SupabaseClaims = match header.alg {
        Algorithm::HS256 => {
            let secret = state.config.supabase_jwt_secret.as_deref().ok_or_else(|| {
                AppError::TidakTerautentikasi("SUPABASE_JWT_SECRET tidak tersedia untuk HS256".into())
            })?;
            let mut validation = Validation::new(Algorithm::HS256);
            validation.validate_aud = false;
            let data = decode::<SupabaseClaims>(
                token,
                &DecodingKey::from_secret(secret.as_bytes()),
                &validation,
            )
            .map_err(|e| AppError::TidakTerautentikasi(format!("Token JWT tidak valid: {e}")))?;
            data.claims
        }
        alg @ (Algorithm::ES256 | Algorithm::RS256) => {
            let kid = header.kid.as_deref().ok_or_else(|| {
                AppError::TidakTerautentikasi("Token asimetris tidak memiliki kid".into())
            })?;

            let mut jwks = ambil_jwks(state, false).await?;
            let mut jwk = jwks.find(kid).cloned();
            if jwk.is_none() {
                jwks = ambil_jwks(state, true).await?;
                jwk = jwks.find(kid).cloned();
            }

            let jwk = jwk.ok_or_else(|| {
                AppError::TidakTerautentikasi("Kunci JWKS (kid) tidak ditemukan".into())
            })?;

            let decoding_key = match &jwk.algorithm {
                AlgorithmParameters::EllipticCurve(ec) => DecodingKey::from_ec_components(&ec.x, &ec.y)
                    .map_err(|e| AppError::TidakTerautentikasi(format!("Kunci EC tidak valid: {e}")))?,
                AlgorithmParameters::RSA(rsa) => DecodingKey::from_rsa_components(&rsa.n, &rsa.e)
                    .map_err(|e| AppError::TidakTerautentikasi(format!("Kunci RSA tidak valid: {e}")))?,
                _ => {
                    return Err(AppError::TidakTerautentikasi(
                        "Algoritma kunci JWKS tidak didukung".into(),
                    ))
                }
            };

            let mut validation = Validation::new(alg);
            validation.validate_aud = false;
            let data = decode::<SupabaseClaims>(token, &decoding_key, &validation)
                .map_err(|e| AppError::TidakTerautentikasi(format!("Token JWT tidak valid: {e}")))?;
            data.claims
        }
        _ => {
            return Err(AppError::TidakTerautentikasi(
                "Algoritma JWT tidak didukung".into(),
            ))
        }
    };

    if claims.exp.is_none() {
        return Err(AppError::TidakTerautentikasi(
            "Token JWT wajib memiliki klaim exp".into(),
        ));
    }

    let user_id = Uuid::parse_str(&claims.sub)
        .map_err(|_| AppError::TidakTerautentikasi("Subjek UUID token tidak valid".into()))?;

    muat_profil_pengguna_cached(state, user_id, claims.email).await
}

/// Memuat profil pengguna dengan cache memori TTL 60 detik agar tidak memukul DB di setiap request.
pub async fn muat_profil_pengguna_cached(
    state: &AppState,
    user_id: Uuid,
    claim_email: Option<String>,
) -> AppResult<CurrentUser> {
    const PROFIL_TTL: Duration = Duration::from_secs(60);

    {
        let guard = state.profil_cache.read().await;
        if let Some(cached) = guard.get(&user_id) {
            if cached.cached_at.elapsed() < PROFIL_TTL {
                if !cached.aktif {
                    return Err(AppError::AksesDitolak(
                        "Akun Anda berstatus nonaktif".into(),
                    ));
                }
                let role = Peran::from_db(&cached.role)
                    .ok_or_else(|| AppError::AksesDitolak("Peran pengguna tidak dikenal".into()))?;
                return Ok(CurrentUser {
                    id: user_id,
                    email: claim_email.unwrap_or_else(|| cached.email.clone()),
                    nama: cached.nama.clone(),
                    role,
                });
            }
        }
    }

    let row = sqlx::query(
        r#"
        SELECT id, email, nama, role, aktif
        FROM public.profil_pengguna
        WHERE id = $1
        "#,
    )
    .bind(user_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| {
        AppError::AksesDitolak(
            "Akun belum terdaftar pada profil_pengguna PENGAMAT-JAKARTA. Hubungi admin.".into(),
        )
    })?;

    let email_db: String = row.get("email");
    let nama: String = row.get("nama");
    let role_str: String = row.get("role");
    let aktif: bool = row.get("aktif");

    {
        let mut guard = state.profil_cache.write().await;
        if guard.len() > 2_000 {
            guard.clear();
        }
        guard.insert(
            user_id,
            crate::state::CachedProfil {
                email: email_db.clone(),
                nama: nama.clone(),
                role: role_str.clone(),
                aktif,
                cached_at: Instant::now(),
            },
        );
    }

    if !aktif {
        return Err(AppError::AksesDitolak(
            "Akun Anda berstatus nonaktif".into(),
        ));
    }

    let role = Peran::from_db(&role_str)
        .ok_or_else(|| AppError::AksesDitolak("Peran pengguna tidak dikenal".into()))?;

    Ok(CurrentUser {
        id: user_id,
        email: claim_email.unwrap_or(email_db),
        nama,
        role,
    })
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let token = ekstrak_token_dari_parts(parts)
            .ok_or_else(|| AppError::TidakTerautentikasi("Token autentikasi tidak ditemukan".into()))?;
        verifikasi_jwt_dan_muat_user(state, &token).await
    }
}

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let user = CurrentUser::from_request_parts(parts, state).await?;
        if user.role != Peran::Admin {
            return Err(AppError::AksesDitolak(
                "Hanya administrator yang dapat mengakses fitur ini".into(),
            ));
        }
        Ok(AdminUser(user))
    }
}

impl FromRequestParts<AppState> for AnalisOrAdminUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let user = CurrentUser::from_request_parts(parts, state).await?;
        if !matches!(user.role, Peran::Admin | Peran::Analis) {
            return Err(AppError::AksesDitolak(
                "Akses terbatas untuk analis dan administrator".into(),
            ));
        }
        Ok(AnalisOrAdminUser(user))
    }
}
