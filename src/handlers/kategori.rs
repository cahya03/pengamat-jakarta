use crate::auth::{AdminUser, CurrentUser};
use crate::db::begin_rls_tx;
use crate::db::repos::referensi_repo;
use crate::error::{AppError, AppResult};
use crate::models::referensi::{
    BuatKategoriReq, BuatSubKategoriReq, MergeSubKategoriReq, PerubahanLogDto,
    PindahSubKategoriReq, UbahKategoriReq, UbahSubKategoriReq, UrutanKategoriReq,
    UrutanSubKategoriReq,
};
use crate::services::import_kategori::{
    ekspor_kategori_xlsx, konfirmasi_import_kategori, preview_import_kategori,
    KonfirmasiImportKategoriReq,
};
use crate::services::kategori_merge::{estimasi_merge, jalankan_merge, DEFAULT_MERGE_CHUNK_SIZE};
use crate::state::AppState;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde::Deserialize;
use serde_json::json;
use sqlx::Row;
use uuid::Uuid;
use validator::Validate;

#[derive(Debug, Deserialize)]
pub struct FilterKategoriQuery {
    pub q: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct EksporKategoriQuery {
    #[serde(default)]
    pub hanya_aktif: bool,
}

pub async fn list_pohon_kategori(
    user: CurrentUser,
    State(state): State<AppState>,
    Query(filter): Query<FilterKategoriQuery>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let tree = referensi_repo::ambil_pohon_kategori(
        &mut tx,
        filter.q.as_deref(),
        filter.status.as_deref(),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(tree))
}

pub async fn create_kategori(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Json(req): Json<BuatKategoriReq>,
) -> AppResult<impl IntoResponse> {
    req.validate()
        .map_err(|e| AppError::Validasi(e.to_string()))?;
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let created = referensi_repo::buat_kategori(&mut tx, &req, admin.id).await?;
    tx.commit().await?;
    state.invalidate_ssr_referensi().await;
    Ok((StatusCode::CREATED, Json(created)))
}

pub async fn update_kategori(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(id): Path<i32>,
    Json(req): Json<UbahKategoriReq>,
) -> AppResult<impl IntoResponse> {
    req.validate()
        .map_err(|e| AppError::Validasi(e.to_string()))?;
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let updated = referensi_repo::ubah_kategori(&mut tx, id, &req, admin.id).await?;
    tx.commit().await?;
    state.invalidate_ssr_referensi().await;
    Ok(Json(updated))
}

pub async fn delete_kategori(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(id): Path<i32>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    referensi_repo::hapus_kategori_permanen(&mut tx, id, admin.id).await?;
    tx.commit().await?;
    state.invalidate_ssr_referensi().await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn reorder_kategori(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Json(req): Json<UrutanKategoriReq>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    referensi_repo::perbarui_urutan_kategori(&mut tx, &req.kategori_ids, admin.id).await?;
    tx.commit().await?;
    state.invalidate_ssr_referensi().await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn create_sub_kategori(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Json(req): Json<BuatSubKategoriReq>,
) -> AppResult<impl IntoResponse> {
    req.validate()
        .map_err(|e| AppError::Validasi(e.to_string()))?;
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let created = referensi_repo::buat_sub_kategori(&mut tx, &req, admin.id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(created)))
}

pub async fn update_sub_kategori(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(id): Path<i32>,
    Json(req): Json<UbahSubKategoriReq>,
) -> AppResult<impl IntoResponse> {
    req.validate()
        .map_err(|e| AppError::Validasi(e.to_string()))?;
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let updated = referensi_repo::ubah_sub_kategori(&mut tx, id, &req, admin.id).await?;
    tx.commit().await?;
    Ok(Json(updated))
}

pub async fn reorder_sub_kategori(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Json(req): Json<UrutanSubKategoriReq>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    referensi_repo::perbarui_urutan_sub_kategori(
        &mut tx,
        req.kategori_id,
        &req.sub_kategori_ids,
        admin.id,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_sub_kategori(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(id): Path<i32>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    referensi_repo::hapus_sub_kategori_permanen(&mut tx, id, admin.id).await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn pindah_sub_kategori_handler(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(id): Path<i32>,
    Json(req): Json<PindahSubKategoriReq>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let updated =
        referensi_repo::pindah_sub_kategori(&mut tx, id, req.tujuan_kategori_id, admin.id).await?;
    tx.commit().await?;
    Ok(Json(updated))
}

pub async fn estimasi_merge_handler(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(sumber_id): Path<i32>,
    Json(req): Json<MergeSubKategoriReq>,
) -> AppResult<impl IntoResponse> {
    let est = estimasi_merge(&state.pool, &admin, sumber_id, req.tujuan_sub_kategori_id).await?;
    Ok(Json(est))
}

pub async fn eksekusi_merge_handler(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(sumber_id): Path<i32>,
    Json(req): Json<MergeSubKategoriReq>,
) -> AppResult<impl IntoResponse> {
    let hasil = jalankan_merge(
        &state.pool,
        admin.id,
        sumber_id,
        req.tujuan_sub_kategori_id,
        DEFAULT_MERGE_CHUNK_SIZE,
    )
    .await?;
    Ok(Json(hasil))
}

pub async fn status_job_handler(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(job_id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let row = sqlx::query(
        "SELECT id, tipe, status, total, diproses, pesan, updated_at FROM public.background_job WHERE id = $1",
    )
    .bind(job_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::TidakDitemukan("Job tidak ditemukan".into()))?;
    tx.commit().await?;

    Ok(Json(json!({
        "id": row.get::<Uuid, _>("id"),
        "tipe": row.get::<String, _>("tipe"),
        "status": row.get::<String, _>("status"),
        "total": row.get::<i32, _>("total"),
        "diproses": row.get::<i32, _>("diproses"),
        "pesan": row.get::<Option<String>, _>("pesan"),
        "updated_at": row.get::<chrono::DateTime<chrono::Utc>, _>("updated_at"),
    })))
}

pub async fn ekspor_kategori_handler(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Query(q): Query<EksporKategoriQuery>,
) -> AppResult<impl IntoResponse> {
    let bytes = ekspor_kategori_xlsx(&state.pool, &admin, q.hanya_aktif).await?;
    Ok((
        [
            (
                CONTENT_TYPE,
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            ),
            (
                CONTENT_DISPOSITION,
                "attachment; filename=\"KATEGORI_PENGAMAT_JAKARTA.xlsx\"",
            ),
        ],
        bytes,
    ))
}

pub async fn preview_import_kategori_handler(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> AppResult<impl IntoResponse> {
    let max_bytes = (state.config.max_upload_mb as usize) * 1024 * 1024;
    let mut file_name = String::from("kategori.xlsx");
    let mut file_bytes: Option<Vec<u8>> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::Validasi(format!("Gagal membaca multipart upload: {e}")))?
    {
        let name = field.name().unwrap_or_default().to_string();
        if name == "file" || file_bytes.is_none() {
            if let Some(fname) = field.file_name() {
                file_name = fname.to_string();
            }
            let data = field
                .bytes()
                .await
                .map_err(|e| AppError::Validasi(format!("Gagal membaca isi berkas: {e}")))?;
            file_bytes = Some(data.to_vec());
            break;
        }
    }

    let bytes = file_bytes
        .ok_or_else(|| AppError::Validasi("Field berkas 'file' wajib diunggah".into()))?;
    let preview =
        preview_import_kategori(&state.pool, &admin, &file_name, &bytes, max_bytes).await?;
    Ok(Json(preview))
}

pub async fn konfirmasi_import_kategori_handler(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Json(req): Json<KonfirmasiImportKategoriReq>,
) -> AppResult<impl IntoResponse> {
    let hasil = konfirmasi_import_kategori(&state.pool, &admin, &req).await?;
    state.invalidate_ssr_referensi().await;
    Ok(Json(hasil))
}

pub async fn list_log_perubahan_referensi(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let logs = sqlx::query_as::<_, PerubahanLogDto>(
        r#"
        SELECT id, entitas, entitas_id, aksi, data_lama, data_baru, oleh, waktu
        FROM public.ref_perubahan_log
        ORDER BY waktu DESC, id DESC
        LIMIT 200
        "#,
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(logs))
}
