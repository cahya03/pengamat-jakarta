use crate::auth::AdminUser;
use crate::db::begin_rls_tx;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ProfilPenggunaDto {
    pub id: Uuid,
    pub email: String,
    pub nama: String,
    pub role: String,
    pub aktif: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SimpanPenggunaReq {
    pub id: Uuid,
    pub email: String,
    pub nama: String,
    pub role: String,
    #[serde(default = "default_true")]
    pub aktif: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UbahPenggunaReq {
    pub nama: String,
    pub role: String,
    pub aktif: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct AuditAksesDto {
    pub id: i64,
    pub user_id: Option<Uuid>,
    pub aksi: String,
    pub entitas: String,
    pub entitas_id: Option<String>,
    pub metadata: Option<Value>,
    pub waktu: DateTime<Utc>,
}

pub async fn list_pengguna(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let rows = sqlx::query_as::<_, ProfilPenggunaDto>(
        "SELECT id, email, nama, role, aktif, created_at FROM public.profil_pengguna ORDER BY created_at DESC",
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(rows))
}

pub async fn simpan_pengguna(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Json(req): Json<SimpanPenggunaReq>,
) -> AppResult<impl IntoResponse> {
    if !matches!(req.role.as_str(), "admin" | "analis" | "pimpinan") {
        return Err(AppError::Validasi(
            "Role harus admin, analis, atau pimpinan".into(),
        ));
    }
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let row = sqlx::query_as::<_, ProfilPenggunaDto>(
        r#"
        INSERT INTO public.profil_pengguna (id, email, nama, role, aktif)
        VALUES ($1, $2, $3, $4, $5)
        ON CONFLICT (id) DO UPDATE SET
            email = EXCLUDED.email,
            nama = EXCLUDED.nama,
            role = EXCLUDED.role,
            aktif = EXCLUDED.aktif
        RETURNING id, email, nama, role, aktif, created_at
        "#,
    )
    .bind(req.id)
    .bind(req.email.trim())
    .bind(req.nama.trim())
    .bind(&req.role)
    .bind(req.aktif)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    state.invalidate_profil(Some(req.id)).await;
    Ok((StatusCode::CREATED, Json(row)))
}

pub async fn ubah_pengguna(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<UbahPenggunaReq>,
) -> AppResult<impl IntoResponse> {
    if !matches!(req.role.as_str(), "admin" | "analis" | "pimpinan") {
        return Err(AppError::Validasi(
            "Role harus admin, analis, atau pimpinan".into(),
        ));
    }
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let row = sqlx::query_as::<_, ProfilPenggunaDto>(
        r#"
        UPDATE public.profil_pengguna
        SET nama = $2, role = $3, aktif = $4
        WHERE id = $1
        RETURNING id, email, nama, role, aktif, created_at
        "#,
    )
    .bind(id)
    .bind(req.nama.trim())
    .bind(&req.role)
    .bind(req.aktif)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::TidakDitemukan("Pengguna tidak ditemukan".into()))?;
    tx.commit().await?;
    state.invalidate_profil(Some(id)).await;
    Ok(Json(row))
}

pub async fn list_audit_akses(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let rows = sqlx::query_as::<_, AuditAksesDto>(
        r#"
        SELECT id, user_id, aksi, entitas, entitas_id, metadata, waktu
        FROM public.audit_akses_log
        ORDER BY waktu DESC
        LIMIT 200
        "#,
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(rows))
}
