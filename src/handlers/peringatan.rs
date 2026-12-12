use crate::auth::{AdminUser, CurrentUser, Peran};
use crate::db::begin_rls_tx;
use crate::error::{AppError, AppResult};
use crate::models::isu::IsuViewDto;
use crate::models::peringatan::{
    AturanPeringatanDto, FilterPeringatanQuery, JalankanEarlyWarningReq, PeringatanDto,
    SimpanAturanPeringatanReq, TindakLanjutPeringatanReq,
};
use crate::services::early_warning::{
    ambil_ringkasan_eksekutif_harian, evaluasi_early_warning, hitung_matriks_skor_risiko,
    list_peringatan,
};
use crate::services::notifier::siarkan_peringatan;
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::IntoResponse;
use axum::Json;
use chrono::{NaiveDate, Utc};
use futures_util::stream::{self, Stream};
use serde::Deserialize;
use serde_json::json;
use std::convert::Infallible;
use validator::Validate;

#[derive(Debug, Deserialize, Default)]
pub struct TanggalQuery {
    pub tanggal: Option<NaiveDate>,
}

pub async fn get_daftar_peringatan(
    user: CurrentUser,
    State(state): State<AppState>,
    Query(filter): Query<FilterPeringatanQuery>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let items = list_peringatan(&mut tx, &filter).await?;
    tx.commit().await?;
    Ok(Json(items))
}

pub async fn get_detail_peringatan(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let item = sqlx::query_as::<_, PeringatanDto>(
        r#"
        SELECT
            p.id, p.tanggal, p.level, p.skor,
            p.wilayah_id, w.nama AS wilayah_nama,
            p.sub_kategori_id, sk.kode AS sub_kategori_kode, sk.nama AS sub_kategori_nama,
            p.aturan_id, a.nama AS aturan_nama,
            p.judul, p.penjelasan, p.isu_nos, p.status,
            p.catatan_tindak_lanjut, p.ditangani_oleh, p.created_at, p.updated_at
        FROM public.peringatan p
        LEFT JOIN public.ref_wilayah w ON w.id = p.wilayah_id
        LEFT JOIN public.ref_sub_kategori sk ON sk.id = p.sub_kategori_id
        LEFT JOIN public.aturan_peringatan a ON a.id = p.aturan_id
        WHERE p.id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::TidakDitemukan("Peringatan tidak ditemukan".into()))?;

    let isu_pemicu = if item.isu_nos.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as::<_, IsuViewDto>(
            r#"
            SELECT
                no, tanggal, kabupaten_kota, kategori_kode, kategori,
                sub_kategori_kode, topik, sub_kategori, isu_utama, ringkasan,
                tokoh, organisasi, sumber, tingkat_ancaman,
                waktu_kejadian, lokasi_detail, jumlah_peserta,
                wilayah_id, kategori_id,
                sub_kategori_id, import_batch_id, created_by, created_at, updated_at
            FROM public.v_isu
            WHERE no = ANY($1)
            ORDER BY tanggal DESC, no DESC
            "#,
        )
        .bind(&item.isu_nos)
        .fetch_all(&mut *tx)
        .await?
    };

    tx.commit().await?;
    Ok(Json(json!({
        "peringatan": item,
        "isu_pemicu": isu_pemicu,
    })))
}

pub async fn update_status_peringatan(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<TindakLanjutPeringatanReq>,
) -> AppResult<impl IntoResponse> {
    if !matches!(user.role, Peran::Admin | Peran::Pimpinan) {
        return Err(AppError::AksesDitolak(
            "Hanya pimpinan dan administrator yang dapat menindaklanjuti status peringatan".into(),
        ));
    }
    if !matches!(
        req.status.as_str(),
        "baru" | "ditinjau" | "ditindaklanjuti" | "ditutup"
    ) {
        return Err(AppError::Validasi(
            "Status peringatan harus salah satu dari: baru, ditinjau, ditindaklanjuti, ditutup"
                .into(),
        ));
    }

    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let affected = sqlx::query(
        r#"
        UPDATE public.peringatan
        SET status = $2,
            catatan_tindak_lanjut = $3,
            ditangani_oleh = $4
        WHERE id = $1
        "#,
    )
    .bind(id)
    .bind(&req.status)
    .bind(&req.catatan_tindak_lanjut)
    .bind(user.id)
    .execute(&mut *tx)
    .await?
    .rows_affected();

    if affected == 0 {
        return Err(AppError::TidakDitemukan("Peringatan tidak ditemukan".into()));
    }
    tx.commit().await?;

    Ok(Json(json!({ "ok": true })))
}

pub async fn get_skor_risiko(
    user: CurrentUser,
    State(state): State<AppState>,
    Query(q): Query<TanggalQuery>,
) -> AppResult<impl IntoResponse> {
    let tgl = q.tanggal.unwrap_or_else(|| Utc::now().date_naive());
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let matriks = hitung_matriks_skor_risiko(&mut tx, tgl).await?;
    tx.commit().await?;
    Ok(Json(matriks))
}

pub async fn get_ringkasan_harian(
    user: CurrentUser,
    State(state): State<AppState>,
    Query(q): Query<TanggalQuery>,
) -> AppResult<impl IntoResponse> {
    let tgl = q.tanggal.unwrap_or_else(|| Utc::now().date_naive());
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let ringkasan = ambil_ringkasan_eksekutif_harian(&mut tx, tgl).await?;
    tx.commit().await?;
    Ok(Json(ringkasan))
}

pub async fn stream_peringatan_sse(
    _user: CurrentUser,
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.alert_tx.subscribe();
    let s = stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let data = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".into());
                    return Some((Ok(Event::default().event("peringatan").data(data)), rx));
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    Sse::new(s).keep_alive(KeepAlive::default())
}

// ===== Admin: Kelola Aturan & Trigger Manual Early Warning =====

pub async fn list_aturan(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let rows = sqlx::query_as::<_, AturanPeringatanDto>(
        r#"
        SELECT
            id, nama, jenis, sub_kategori_ids,
            z_waspada::FLOAT8 AS z_waspada,
            z_siaga::FLOAT8 AS z_siaga,
            z_awas::FLOAT8 AS z_awas,
            min_wilayah, jendela_jam, min_kemunculan_tokoh,
            bobot_tambahan, aktif, perlu_ditinjau, catatan_tinjauan, updated_at
        FROM public.aturan_peringatan
        ORDER BY id ASC
        "#,
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(rows))
}

fn validasi_req_aturan(req: &SimpanAturanPeringatanReq) -> AppResult<()> {
    req.validate()
        .map_err(|e| AppError::Validasi(e.to_string()))?;
    if !matches!(
        req.jenis.as_str(),
        "lonjakan_volume"
            | "konvergensi_wilayah"
            | "konvergensi_kategori"
            | "tokoh_berulang"
            | "organisasi_berulang"
    ) {
        return Err(AppError::Validasi("Jenis aturan tidak valid".into()));
    }
    if req.jenis == "konvergensi_kategori" && req.sub_kategori_ids.len() < 2 {
        return Err(AppError::Validasi(
            "Aturan konvergensi_kategori membutuhkan minimal 2 sub-kategori yang dipantau".into(),
        ));
    }
    Ok(())
}

pub async fn create_aturan(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Json(req): Json<SimpanAturanPeringatanReq>,
) -> AppResult<impl IntoResponse> {
    validasi_req_aturan(&req)?;
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let row = sqlx::query_as::<_, AturanPeringatanDto>(
        r#"
        INSERT INTO public.aturan_peringatan (
            nama, jenis, sub_kategori_ids, z_waspada, z_siaga, z_awas,
            min_wilayah, jendela_jam, min_kemunculan_tokoh, bobot_tambahan, aktif
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
        RETURNING
            id, nama, jenis, sub_kategori_ids,
            z_waspada::FLOAT8 AS z_waspada,
            z_siaga::FLOAT8 AS z_siaga,
            z_awas::FLOAT8 AS z_awas,
            min_wilayah, jendela_jam, min_kemunculan_tokoh,
            bobot_tambahan, aktif, perlu_ditinjau, catatan_tinjauan, updated_at
        "#,
    )
    .bind(req.nama.trim())
    .bind(&req.jenis)
    .bind(&req.sub_kategori_ids)
    .bind(req.z_waspada)
    .bind(req.z_siaga)
    .bind(req.z_awas)
    .bind(req.min_wilayah.max(1))
    .bind(req.jendela_jam.max(24))
    .bind(req.min_kemunculan_tokoh.max(2))
    .bind(req.bobot_tambahan)
    .bind(req.aktif)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(row)))
}

pub async fn update_aturan(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(id): Path<i32>,
    Json(req): Json<SimpanAturanPeringatanReq>,
) -> AppResult<impl IntoResponse> {
    validasi_req_aturan(&req)?;
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    let row = sqlx::query_as::<_, AturanPeringatanDto>(
        r#"
        UPDATE public.aturan_peringatan
        SET nama = $2, jenis = $3, sub_kategori_ids = $4,
            z_waspada = $5, z_siaga = $6, z_awas = $7,
            min_wilayah = $8, jendela_jam = $9, min_kemunculan_tokoh = $10,
            bobot_tambahan = $11, aktif = $12,
            perlu_ditinjau = false, catatan_tinjauan = NULL
        WHERE id = $1
        RETURNING
            id, nama, jenis, sub_kategori_ids,
            z_waspada::FLOAT8 AS z_waspada,
            z_siaga::FLOAT8 AS z_siaga,
            z_awas::FLOAT8 AS z_awas,
            min_wilayah, jendela_jam, min_kemunculan_tokoh,
            bobot_tambahan, aktif, perlu_ditinjau, catatan_tinjauan, updated_at
        "#,
    )
    .bind(id)
    .bind(req.nama.trim())
    .bind(&req.jenis)
    .bind(&req.sub_kategori_ids)
    .bind(req.z_waspada)
    .bind(req.z_siaga)
    .bind(req.z_awas)
    .bind(req.min_wilayah.max(1))
    .bind(req.jendela_jam.max(24))
    .bind(req.min_kemunculan_tokoh.max(2))
    .bind(req.bobot_tambahan)
    .bind(req.aktif)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::TidakDitemukan("Aturan peringatan tidak ditemukan".into()))?;
    tx.commit().await?;
    Ok(Json(row))
}

pub async fn delete_aturan(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(id): Path<i32>,
) -> AppResult<impl IntoResponse> {
    let mut tx = begin_rls_tx(&state.pool, admin.id, admin.role.as_str()).await?;
    sqlx::query("DELETE FROM public.aturan_peringatan WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn jalankan_early_warning_manual(
    AdminUser(_admin): AdminUser,
    State(state): State<AppState>,
    Json(req): Json<JalankanEarlyWarningReq>,
) -> AppResult<impl IntoResponse> {
    let tgl = req.tanggal.unwrap_or_else(|| Utc::now().date_naive());
    let hasil = evaluasi_early_warning(&state.pool, tgl).await?;
    if !hasil.daftar_event.is_empty() {
        siarkan_peringatan(
            &state.alert_tx,
            &state.http_client,
            &state.config,
            &hasil.daftar_event,
        )
        .await;
    }
    Ok(Json(hasil))
}
