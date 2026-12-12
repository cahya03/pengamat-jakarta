use crate::auth::{AdminUser, CurrentUser};
use crate::db::begin_rls_tx;
use crate::db::repos::referensi_repo;
use crate::error::{AppError, AppResult};
use crate::models::referensi::TambahAliasWilayahReq;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde_json::json;
use validator::Validate;

pub async fn list_wilayah(
    user: CurrentUser,
    State(state): State<AppState>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let daftar = referensi_repo::ambil_daftar_wilayah(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(daftar))
}

pub async fn add_alias_wilayah(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(wilayah_id): Path<i32>,
    Json(req): Json<TambahAliasWilayahReq>,
) -> AppResult<impl IntoResponse> {
    req.validate()
        .map_err(|e| AppError::Validasi(e.to_string()))?;
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let created =
        referensi_repo::tambah_alias_wilayah(&mut tx, wilayah_id, &req.alias, admin.id).await?;
    tx.commit().await?;
    state.invalidate_ssr_referensi().await;
    Ok((StatusCode::CREATED, Json(created)))
}

pub async fn remove_alias_wilayah(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(alias_id): Path<i32>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    referensi_repo::hapus_alias_wilayah(&mut tx, alias_id, admin.id).await?;
    tx.commit().await?;
    state.invalidate_ssr_referensi().await;
    Ok(Json(json!({ "ok": true })))
}
