use crate::auth::{AnalisOrAdminUser, CurrentUser};
use crate::db::begin_rls_tx;
use crate::db::repos::isu_repo;
use crate::error::{AppError, AppResult};
use crate::models::isu::{BuatIsuReq, FilterIsuQuery, SimpanBatchIsuReq, UbahIsuReq};
use crate::services::agregasi::refresh_agregasi_rentang;
use crate::services::early_warning::picu_fast_track_isu_kritis;
use crate::services::wa_parser::parse_pesan_wa_lengkap;
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde::Deserialize;
use serde_json::json;
use validator::Validate;

#[derive(Debug, Deserialize)]
pub struct EksporIsuQuery {
    #[serde(default = "default_format")]
    pub format: String,
    #[serde(flatten)]
    pub filter: FilterIsuQuery,
}

fn default_format() -> String {
    "csv".to_string()
}

pub async fn list_isu(
    user: CurrentUser,
    State(state): State<AppState>,
    Query(filter): Query<FilterIsuQuery>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let res = isu_repo::list_isu_keyset(&mut tx, &filter).await?;
    tx.commit().await?;
    Ok(Json(res))
}

pub async fn get_isu(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(no): Path<i64>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let item = isu_repo::get_isu_by_no(&mut tx, no).await?;
    tx.commit().await?;
    Ok(Json(item))
}

pub async fn create_isu(
    AnalisOrAdminUser(user): AnalisOrAdminUser,
    State(state): State<AppState>,
    Json(req): Json<BuatIsuReq>,
) -> AppResult<impl IntoResponse> {
    req.validate()
        .map_err(|e| AppError::Validasi(e.to_string()))?;
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let created = isu_repo::create_isu(&mut tx, &req, user.id).await?;
    tx.commit().await?;

    refresh_agregasi_rentang(&state.pool, Some(created.tanggal), Some(created.tanggal)).await?;
    picu_fast_track_isu_kritis(&state, std::slice::from_ref(&created)).await;
    Ok((StatusCode::CREATED, Json(created)))
}

pub async fn update_isu(
    AnalisOrAdminUser(user): AnalisOrAdminUser,
    State(state): State<AppState>,
    Path(no): Path<i64>,
    Json(req): Json<UbahIsuReq>,
) -> AppResult<impl IntoResponse> {
    req.validate()
        .map_err(|e| AppError::Validasi(e.to_string()))?;
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let (updated, tgl_lama) = isu_repo::update_isu(&mut tx, no, &req, user.id).await?;
    tx.commit().await?;

    let dari = tgl_lama.min(updated.tanggal);
    let sampai = tgl_lama.max(updated.tanggal);
    refresh_agregasi_rentang(&state.pool, Some(dari), Some(sampai)).await?;
    Ok(Json(updated))
}

pub async fn delete_isu(
    AnalisOrAdminUser(user): AnalisOrAdminUser,
    State(state): State<AppState>,
    Path(no): Path<i64>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let tgl = isu_repo::soft_delete_isu(&mut tx, no, user.id).await?;
    tx.commit().await?;

    refresh_agregasi_rentang(&state.pool, Some(tgl), Some(tgl)).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
pub struct ParseWaReq {
    pub teks: String,
}

pub async fn parse_wa_isu(
    AnalisOrAdminUser(user): AnalisOrAdminUser,
    State(state): State<AppState>,
    Json(req): Json<ParseWaReq>,
) -> AppResult<impl IntoResponse> {
    let (items, pohon_kategori_aktif) =
        parse_pesan_wa_lengkap(&state.pool, &user, &req.teks).await?;
    Ok(Json(json!({
        "items": items,
        "pohon_kategori_aktif": pohon_kategori_aktif
    })))
}

pub async fn simpan_batch_isu(
    AnalisOrAdminUser(user): AnalisOrAdminUser,
    State(state): State<AppState>,
    Json(req): Json<SimpanBatchIsuReq>,
) -> AppResult<impl IntoResponse> {
    if req.items.is_empty() {
        return Err(AppError::Validasi(
            "Daftar item isu untuk disimpan tidak boleh kosong".into(),
        ));
    }
    if req.items.len() > 100 {
        return Err(AppError::Validasi(
            "Maksimal 100 laporan per penyimpanan batch".into(),
        ));
    }
    for item in &req.items {
        item.validate()
            .map_err(|e| AppError::Validasi(e.to_string()))?;
    }

    let mut min_tgl = req.items[0].tanggal;
    let mut max_tgl = req.items[0].tanggal;
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let mut saved = Vec::with_capacity(req.items.len());
    for item in &req.items {
        min_tgl = min_tgl.min(item.tanggal);
        max_tgl = max_tgl.max(item.tanggal);
        let created = isu_repo::create_isu(&mut tx, item, user.id).await?;
        saved.push(created);
    }
    tx.commit().await?;

    refresh_agregasi_rentang(&state.pool, Some(min_tgl), Some(max_tgl)).await?;
    picu_fast_track_isu_kritis(&state, &saved).await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "saved_count": saved.len(), "items": saved })),
    ))
}

pub async fn ekspor_isu(
    user: CurrentUser,
    State(state): State<AppState>,
    Query(q): Query<EksporIsuQuery>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let is_xlsx = q.format.eq_ignore_ascii_case("xlsx");
    let bytes = if is_xlsx {
        isu_repo::ekspor_isu_xlsx(&mut tx, &q.filter, user.id).await?
    } else {
        isu_repo::ekspor_isu_csv(&mut tx, &q.filter, user.id).await?
    };
    tx.commit().await?;

    if is_xlsx {
        Ok((
            [
                (
                    CONTENT_TYPE,
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                ),
                (
                    CONTENT_DISPOSITION,
                    "attachment; filename=\"DATA_ISU_PENGAMAT_JAKARTA.xlsx\"",
                ),
            ],
            bytes,
        )
            .into_response())
    } else {
        Ok((
            [
                (CONTENT_TYPE, "text/csv; charset=utf-8"),
                (
                    CONTENT_DISPOSITION,
                    "attachment; filename=\"DATA_ISU_PENGAMAT_JAKARTA.csv\"",
                ),
            ],
            bytes,
        )
            .into_response())
    }
}
