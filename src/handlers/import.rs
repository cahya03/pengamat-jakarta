use crate::auth::{AdminUser, AnalisOrAdminUser};
use crate::db::begin_rls_tx;
use crate::error::{AppError, AppResult};
use crate::services::import_isu::{
    ambil_preview_import_isu, ambil_progress_import_isu, ekspor_error_report_xlsx,
    konfirmasi_import_isu, rollback_import_batch, terapkan_mapping_dan_validasi_isu,
    upload_dan_validasi_isu, KonfirmasiImportIsuReq, MappingKolomIsuReq, OpsiUploadIsu,
    RiwayatImportDto,
};
use crate::services::template_builder::buat_template_isu_xlsx;
use crate::state::AppState;
use axum::extract::{Multipart, Path, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::IntoResponse;
use axum::Json;
use futures_util::stream::{self, Stream};
use serde_json::json;
use std::convert::Infallible;
use std::time::Duration;
use uuid::Uuid;

pub async fn unduh_template(
    AnalisOrAdminUser(user): AnalisOrAdminUser,
    State(state): State<AppState>,
) -> AppResult<impl IntoResponse> {
    let bytes = buat_template_isu_xlsx(&state.pool, &user).await?;
    Ok((
        [
            (
                CONTENT_TYPE,
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            ),
            (
                CONTENT_DISPOSITION,
                "attachment; filename=\"TEMPLATE_IMPORT_PENGAMAT_JAKARTA.xlsx\"",
            ),
        ],
        bytes,
    ))
}

pub async fn upload_isu(
    AnalisOrAdminUser(user): AnalisOrAdminUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> AppResult<impl IntoResponse> {
    let max_bytes = (state.config.max_upload_mb as usize) * 1024 * 1024;
    let mut file_name = String::from("import.xlsx");
    let mut file_bytes: Option<Vec<u8>> = None;
    let mut sheet_pilihan: Option<String> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::Validasi(format!("Gagal membaca multipart upload: {e}")))?
    {
        let name = field.name().unwrap_or_default().to_string();
        if name == "sheet" {
            if let Ok(s) = field.text().await {
                if !s.trim().is_empty() {
                    sheet_pilihan = Some(s);
                }
            }
        } else if name == "file" || file_bytes.is_none() {
            if let Some(fname) = field.file_name() {
                file_name = fname.to_string();
            }
            let data = field
                .bytes()
                .await
                .map_err(|e| AppError::Validasi(format!("Gagal membaca isi berkas: {e}")))?;
            file_bytes = Some(data.to_vec());
        }
    }

    let bytes = file_bytes
        .ok_or_else(|| AppError::Validasi("Field berkas 'file' wajib diunggah".into()))?;

    let resp = upload_dan_validasi_isu(
        &state.pool,
        &user,
        &file_name,
        bytes,
        OpsiUploadIsu {
            sheet_pilihan,
            max_bytes,
            reject_future_dates: state.config.reject_future_dates,
            temp_upload_dir: state.config.temp_upload_dir.clone(),
        },
    )
    .await?;

    Ok(Json(resp))
}

pub async fn mapping_import(
    AnalisOrAdminUser(user): AnalisOrAdminUser,
    State(state): State<AppState>,
    Path(batch_id): Path<Uuid>,
    Json(mapping): Json<MappingKolomIsuReq>,
) -> AppResult<impl IntoResponse> {
    let resp = terapkan_mapping_dan_validasi_isu(
        &state.pool,
        &user,
        batch_id,
        mapping,
        state.config.reject_future_dates,
        &state.config.temp_upload_dir,
    )
    .await?;
    Ok(Json(resp))
}

pub async fn progress_import_sse(
    AnalisOrAdminUser(user): AnalisOrAdminUser,
    State(state): State<AppState>,
    Path(batch_id): Path<Uuid>,
) -> AppResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    // Validasi awal bahwa batch memang ada dan boleh diakses user
    let initial = ambil_progress_import_isu(&state.pool, &user, batch_id).await?;

    let pool = state.pool.clone();
    let s = stream::unfold(
        (Some(initial), false),
        move |(first_opt, sudah_berhenti)| {
            let pool = pool.clone();
            let user = user.clone();
            async move {
                if sudah_berhenti {
                    return None;
                }
                if let Some(first) = first_opt {
                    let done = first.selesai;
                    let data = serde_json::to_string(&first).unwrap_or_else(|_| "{}".into());
                    return Some((Ok(Event::default().event("progress").data(data)), (None, done)));
                }

                tokio::time::sleep(Duration::from_millis(400)).await;
                match ambil_progress_import_isu(&pool, &user, batch_id).await {
                    Ok(prog) => {
                        let done = prog.selesai;
                        let data = serde_json::to_string(&prog).unwrap_or_else(|_| "{}".into());
                        Some((Ok(Event::default().event("progress").data(data)), (None, done)))
                    }
                    Err(_) => None,
                }
            }
        },
    );

    Ok(Sse::new(s).keep_alive(KeepAlive::default()))
}

pub async fn preview_import(
    AnalisOrAdminUser(user): AnalisOrAdminUser,
    State(state): State<AppState>,
    Path(batch_id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    let preview = ambil_preview_import_isu(&state.pool, &user, batch_id).await?;
    Ok(Json(preview))
}

pub async fn konfirmasi_import(
    AnalisOrAdminUser(user): AnalisOrAdminUser,
    State(state): State<AppState>,
    Path(batch_id): Path<Uuid>,
    Json(req): Json<KonfirmasiImportIsuReq>,
) -> AppResult<impl IntoResponse> {
    let hasil = konfirmasi_import_isu(&state.pool, &user, batch_id, &req).await?;
    Ok(Json(hasil))
}

pub async fn unduh_error_report(
    AnalisOrAdminUser(user): AnalisOrAdminUser,
    State(state): State<AppState>,
    Path(batch_id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    let bytes = ekspor_error_report_xlsx(&state.pool, &user, batch_id).await?;
    Ok((
        [
            (
                CONTENT_TYPE,
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            ),
            (
                CONTENT_DISPOSITION,
                "attachment; filename=\"LAPORAN_ERROR_IMPORT_PENGAMAT_JAKARTA.xlsx\"",
            ),
        ],
        bytes,
    ))
}

pub async fn riwayat_import(
    AnalisOrAdminUser(user): AnalisOrAdminUser,
    State(state): State<AppState>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let rows = sqlx::query_as::<_, RiwayatImportDto>(
        r#"
        SELECT id, tipe, nama_file, total_baris, valid_count, error_count,
               duplikat_count, inserted_count, status, uploaded_by,
               created_at, finished_at, rolled_back_at
        FROM public.import_batch
        ORDER BY created_at DESC
        LIMIT 100
        "#,
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(rows))
}

pub async fn rollback_import(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(batch_id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    let affected = rollback_import_batch(&state.pool, &admin, batch_id).await?;
    Ok(Json(json!({ "ok": true, "soft_deleted": affected })))
}
