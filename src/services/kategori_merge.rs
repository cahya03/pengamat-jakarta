use crate::auth::CurrentUser;
use crate::db::begin_rls_tx;
use crate::db::repos::referensi_repo::{
    ambil_sub_kategori_by_id, catat_perubahan_log, tandai_aturan_perlu_ditinjau,
};
use crate::error::{AppError, AppResult};
use crate::models::referensi::{EstimasiMergeDto, HasilMergeDto};
use serde_json::json;
use sqlx::{PgPool, Row};
use uuid::Uuid;

pub const DEFAULT_MERGE_CHUNK_SIZE: i64 = 5_000;

/// Menghitung estimasi jumlah isu yang akan dialihkan sebelum eksekusi merge sub-kategori.
pub async fn estimasi_merge(
    pool: &PgPool,
    user: &CurrentUser,
    sumber_id: i32,
    tujuan_id: i32,
) -> AppResult<EstimasiMergeDto> {
    if sumber_id == tujuan_id {
        return Err(AppError::Validasi(
            "Sub-kategori sumber dan tujuan tidak boleh sama".into(),
        ));
    }

    let mut tx = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
    let sumber = ambil_sub_kategori_by_id(&mut tx, sumber_id).await?;
    let tujuan = ambil_sub_kategori_by_id(&mut tx, tujuan_id).await?;

    if !tujuan.aktif {
        return Err(AppError::Validasi(format!(
            "Sub-kategori tujuan '{}' sedang nonaktif. Aktifkan terlebih dahulu sebelum merge.",
            tujuan.kode
        )));
    }

    let estimasi_baris_isu: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM public.isu WHERE sub_kategori_id = $1 AND deleted_at IS NULL",
    )
    .bind(sumber_id)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(EstimasiMergeDto {
        sumber_id,
        sumber_kode: sumber.kode,
        sumber_nama: sumber.nama,
        tujuan_id,
        tujuan_kode: tujuan.kode,
        tujuan_nama: tujuan.nama,
        estimasi_baris_isu,
    })
}

/// Menjalankan merge sub-kategori `sumber_id` -> `tujuan_id` secara bertahap (transaksi per chunk),
/// mencatat audit log, menandai aturan peringatan terkait, menyegarkan agregat, dan menonaktifkan sumber.
pub async fn jalankan_merge(
    pool: &PgPool,
    admin_id: Uuid,
    sumber_id: i32,
    tujuan_id: i32,
    chunk_size: i64,
) -> AppResult<HasilMergeDto> {
    if sumber_id == tujuan_id {
        return Err(AppError::Validasi(
            "Sub-kategori sumber dan tujuan tidak boleh sama".into(),
        ));
    }
    let chunk = chunk_size.max(1);

    let mut prep_tx = begin_rls_tx(pool, admin_id, "admin").await?;
    let sumber = ambil_sub_kategori_by_id(&mut prep_tx, sumber_id).await?;
    let tujuan = ambil_sub_kategori_by_id(&mut prep_tx, tujuan_id).await?;
    if !tujuan.aktif {
        return Err(AppError::Validasi(format!(
            "Sub-kategori tujuan '{}' berstatus nonaktif",
            tujuan.kode
        )));
    }

    let total_isu: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::BIGINT FROM public.isu WHERE sub_kategori_id = $1")
            .bind(sumber_id)
            .fetch_one(&mut *prep_tx)
            .await?;

    let date_bounds = sqlx::query(
        "SELECT MIN(tanggal) AS min_tgl, MAX(tanggal) AS max_tgl FROM public.isu WHERE sub_kategori_id = $1 AND deleted_at IS NULL",
    )
    .bind(sumber_id)
    .fetch_one(&mut *prep_tx)
    .await?;
    let min_tgl: Option<chrono::NaiveDate> = date_bounds.get("min_tgl");
    let max_tgl: Option<chrono::NaiveDate> = date_bounds.get("max_tgl");

    let job_id = Uuid::new_v4();
    sqlx::query(
        r#"
        INSERT INTO public.background_job (id, tipe, status, total, diproses, pesan, payload, created_by)
        VALUES ($1, 'merge_sub_kategori', 'RUNNING', $2, 0, $3, $4, $5)
        "#,
    )
    .bind(job_id)
    .bind(total_isu as i32)
    .bind(format!("Memindahkan isu dari {} ke {}", sumber.kode, tujuan.kode))
    .bind(json!({
        "sumber_id": sumber_id,
        "sumber_kode": sumber.kode,
        "tujuan_id": tujuan_id,
        "tujuan_kode": tujuan.kode,
    }))
    .bind(admin_id)
    .execute(&mut *prep_tx)
    .await?;
    prep_tx.commit().await?;

    let mut total_dipindahkan: i64 = 0;

    loop {
        let mut chunk_tx = begin_rls_tx(pool, admin_id, "admin").await?;
        let moved = sqlx::query(
            r#"
            WITH target AS (
                SELECT no, tanggal
                FROM public.isu
                WHERE sub_kategori_id = $1
                LIMIT $3
                FOR UPDATE
            )
            UPDATE public.isu i
            SET sub_kategori_id = $2
            FROM target t
            WHERE i.no = t.no AND i.tanggal = t.tanggal
            "#,
        )
        .bind(sumber_id)
        .bind(tujuan_id)
        .bind(chunk)
        .execute(&mut *chunk_tx)
        .await?
        .rows_affected() as i64;

        total_dipindahkan += moved;

        sqlx::query("UPDATE public.background_job SET diproses = $2 WHERE id = $1")
            .bind(job_id)
            .bind(total_dipindahkan as i32)
            .execute(&mut *chunk_tx)
            .await?;

        chunk_tx.commit().await?;

        if moved == 0 {
            break;
        }
    }

    // Finalisasi: nonaktifkan sub-kategori sumber, tandai aturan terkait, catat audit log
    let mut fin_tx = begin_rls_tx(pool, admin_id, "admin").await?;
    sqlx::query("UPDATE public.ref_sub_kategori SET aktif = false WHERE id = $1")
        .bind(sumber_id)
        .execute(&mut *fin_tx)
        .await?;

    tandai_aturan_perlu_ditinjau(
        &mut fin_tx,
        sumber_id,
        &format!(
            "Sub-kategori '{}' digabungkan ke '{}'",
            sumber.kode, tujuan.kode
        ),
    )
    .await?;

    catat_perubahan_log(
        &mut fin_tx,
        "sub_kategori",
        sumber_id,
        "merge",
        Some(json!({
            "sumber_id": sumber_id,
            "sumber_kode": sumber.kode,
            "sumber_nama": sumber.nama
        })),
        Some(json!({
            "tujuan_id": tujuan_id,
            "tujuan_kode": tujuan.kode,
            "tujuan_nama": tujuan.nama,
            "total_dipindahkan": total_dipindahkan,
            "job_id": job_id
        })),
        admin_id,
    )
    .await?;

    sqlx::query(
        "UPDATE public.background_job SET status = 'COMPLETED', pesan = $2 WHERE id = $1",
    )
    .bind(job_id)
    .bind(format!(
        "Selesai memindahkan {total_dipindahkan} isu dari {} ke {} dan menonaktifkan {}",
        sumber.kode, tujuan.kode, sumber.kode
    ))
    .execute(&mut *fin_tx)
    .await?;

    fin_tx.commit().await?;

    // Segarkan agregat dashboard untuk rentang tanggal yang terdampak
    if let (Some(dari), Some(sampai)) = (min_tgl, max_tgl) {
        sqlx::query("SELECT public.refresh_agg_harian($1, $2)")
            .bind(dari)
            .bind(sampai)
            .execute(pool)
            .await?;
    }

    Ok(HasilMergeDto {
        job_id,
        sumber_id,
        tujuan_id,
        total_dipindahkan,
        sumber_dinonaktifkan: true,
    })
}
