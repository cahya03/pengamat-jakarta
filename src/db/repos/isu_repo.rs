use crate::error::{AppError, AppResult};
use crate::models::isu::{BuatIsuReq, FilterIsuQuery, IsuListResp, IsuViewDto, UbahIsuReq};
use crate::services::excel_kategori::{amankan_teks_sel_ekspor, normalisasi_spasi};
use chrono::NaiveDate;
use rust_xlsxwriter::{Format, Workbook};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{Postgres, QueryBuilder, Row, Transaction};
use std::collections::HashSet;
use uuid::Uuid;

/// Menghitung hash deterministik baris isu untuk deteksi duplikat (`tanggal + wilayah_id + isu_utama + sumber`).
pub fn hitung_row_hash(
    tanggal: NaiveDate,
    wilayah_id: i32,
    isu_utama: &str,
    sumber: Option<&str>,
) -> String {
    let isu_norm = normalisasi_spasi(isu_utama).to_lowercase();
    let sumber_norm = sumber
        .map(normalisasi_spasi)
        .unwrap_or_default()
        .to_lowercase();
    let mut hasher = Sha256::new();
    hasher.update(format!("{tanggal}|{wilayah_id}|{isu_norm}|{sumber_norm}").as_bytes());
    hex::encode(hasher.finalize())
}

/// Membersihkan daftar tokoh: trim, buang kosong, dan hilangkan duplikat dengan urutan terjaga.
pub fn normalisasi_daftar_tokoh(raw: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in raw {
        let clean = normalisasi_spasi(item);
        if !clean.is_empty() && seen.insert(clean.to_lowercase()) {
            out.push(clean);
        }
    }
    out
}

/// Mencatat audit akses data pribadi (UU No. 27/2022 PDP).
pub async fn catat_audit_akses(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    aksi: &str,
    entitas: &str,
    entitas_id: Option<&str>,
    metadata: Option<serde_json::Value>,
) -> AppResult<()> {
    sqlx::query(
        r#"
        INSERT INTO public.audit_akses_log (user_id, aksi, entitas, entitas_id, metadata)
        VALUES ($1, $2, $3, $4, $5)
        "#,
    )
    .bind(user_id)
    .bind(aksi)
    .bind(entitas)
    .bind(entitas_id)
    .bind(metadata)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Mengambil daftar isu dari `v_isu` menggunakan keyset pagination.
pub async fn list_isu_keyset(
    tx: &mut Transaction<'_, Postgres>,
    filter: &FilterIsuQuery,
) -> AppResult<IsuListResp> {
    let limit = filter.limit.unwrap_or(50).clamp(1, 200);
    let mut qb: QueryBuilder<'_, Postgres> = QueryBuilder::new(
        r#"
        SELECT
            no, tanggal, kabupaten_kota, kategori_kode, kategori,
            sub_kategori_kode, topik, sub_kategori, isu_utama, ringkasan,
            tokoh, organisasi, sumber, tingkat_ancaman,
            waktu_kejadian, lokasi_detail, jumlah_peserta,
            wilayah_id, kategori_id,
            sub_kategori_id, import_batch_id, created_by, created_at, updated_at
        FROM public.v_isu
        WHERE 1=1
        "#,
    );

    if let Some(dari) = filter.dari {
        qb.push(" AND tanggal >= ").push_bind(dari);
    }
    if let Some(sampai) = filter.sampai {
        qb.push(" AND tanggal <= ").push_bind(sampai);
    }
    if let Some(wil_id) = filter.wilayah_id {
        qb.push(" AND wilayah_id = ").push_bind(wil_id);
    }
    if let Some(kat_id) = filter.kategori_id {
        qb.push(" AND kategori_id = ").push_bind(kat_id);
    }
    if let Some(ref tp) = filter.topik {
        let tp_clean = normalisasi_spasi(tp);
        if !tp_clean.is_empty() {
            qb.push(" AND LOWER(topik) = LOWER(")
                .push_bind(tp_clean)
                .push(")");
        }
    }
    if let Some(sub_id) = filter.sub_kategori_id {
        qb.push(" AND sub_kategori_id = ").push_bind(sub_id);
    }
    if let Some(ref tokoh) = filter.tokoh {
        let t = normalisasi_spasi(tokoh);
        if !t.is_empty() {
            qb.push(" AND EXISTS (SELECT 1 FROM unnest(tokoh) tk WHERE tk ILIKE ")
                .push_bind(format!("%{t}%"))
                .push(")");
        }
    }
    if let Some(ref org) = filter.organisasi {
        let o = normalisasi_spasi(org);
        if !o.is_empty() {
            qb.push(" AND EXISTS (SELECT 1 FROM unnest(organisasi) og WHERE og ILIKE ")
                .push_bind(format!("%{o}%"))
                .push(")");
        }
    }
    if let Some(ref q) = filter.q {
        let q_clean = normalisasi_spasi(q);
        if !q_clean.is_empty() {
            qb.push(" AND (search_tsv @@ plainto_tsquery('simple', ")
                .push_bind(q_clean.clone())
                .push(") OR isu_utama ILIKE ")
                .push_bind(format!("%{q_clean}%"))
                .push(")");
        }
    }
    if let (Some(c_tgl), Some(c_no)) = (filter.cursor_tanggal, filter.cursor_no) {
        qb.push(" AND (tanggal, no) < (")
            .push_bind(c_tgl)
            .push(", ")
            .push_bind(c_no)
            .push(")");
    }

    qb.push(" ORDER BY tanggal DESC, no DESC LIMIT ")
        .push_bind(limit + 1);

    let mut rows = qb.build_query_as::<IsuViewDto>().fetch_all(&mut **tx).await?;
    let has_more = rows.len() as i64 > limit;
    if has_more {
        rows.truncate(limit as usize);
    }

    let (next_cursor_tanggal, next_cursor_no) = rows
        .last()
        .map(|r| (Some(r.tanggal), Some(r.no)))
        .unwrap_or((None, None));

    Ok(IsuListResp {
        items: rows,
        next_cursor_tanggal,
        next_cursor_no,
        has_more,
    })
}

pub async fn get_isu_by_no(
    tx: &mut Transaction<'_, Postgres>,
    no: i64,
) -> AppResult<IsuViewDto> {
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
        WHERE no = $1
        "#,
    )
    .bind(no)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::TidakDitemukan(format!("Isu #{no} tidak ditemukan")))
}

async fn validasi_referensi_isu_aktif(
    tx: &mut Transaction<'_, Postgres>,
    wilayah_id: i32,
    sub_kategori_id: i32,
) -> AppResult<()> {
    let wil_aktif: Option<bool> =
        sqlx::query_scalar("SELECT aktif FROM public.ref_wilayah WHERE id = $1")
            .bind(wilayah_id)
            .fetch_optional(&mut **tx)
            .await?;
    match wil_aktif {
        None => return Err(AppError::Validasi("Wilayah tidak ditemukan".into())),
        Some(false) => return Err(AppError::Validasi("Wilayah berstatus nonaktif".into())),
        Some(true) => {}
    }

    let sub_row = sqlx::query(
        r#"
        SELECT sk.aktif AS sub_aktif, k.aktif AS kat_aktif
        FROM public.ref_sub_kategori sk
        JOIN public.ref_kategori k ON k.id = sk.kategori_id
        WHERE sk.id = $1
        "#,
    )
    .bind(sub_kategori_id)
    .fetch_optional(&mut **tx)
    .await?;

    let Some(row) = sub_row else {
        return Err(AppError::Validasi("Sub-kategori tidak ditemukan".into()));
    };
    if !row.get::<bool, _>("sub_aktif") || !row.get::<bool, _>("kat_aktif") {
        return Err(AppError::Validasi(
            "Kategori atau sub-kategori berstatus nonaktif".into(),
        ));
    }

    Ok(())
}

pub async fn create_isu(
    tx: &mut Transaction<'_, Postgres>,
    req: &BuatIsuReq,
    user_id: Uuid,
) -> AppResult<IsuViewDto> {
    validasi_referensi_isu_aktif(tx, req.wilayah_id, req.sub_kategori_id).await?;

    let isu_utama = normalisasi_spasi(&req.isu_utama);
    let ringkasan = req
        .ringkasan
        .as_deref()
        .map(normalisasi_spasi)
        .filter(|s| !s.is_empty());
    let tokoh = normalisasi_daftar_tokoh(&req.tokoh);
    let organisasi = normalisasi_daftar_tokoh(&req.organisasi);
    let sumber = req
        .sumber
        .as_deref()
        .map(normalisasi_spasi)
        .filter(|s| !s.is_empty());
    let waktu_kejadian = req
        .waktu_kejadian
        .as_deref()
        .map(normalisasi_spasi)
        .filter(|s| !s.is_empty());
    let lokasi_detail = req
        .lokasi_detail
        .as_deref()
        .map(normalisasi_spasi)
        .filter(|s| !s.is_empty());
    let row_hash = hitung_row_hash(req.tanggal, req.wilayah_id, &isu_utama, sumber.as_deref());

    let no: i64 = sqlx::query_scalar(
        r#"
        INSERT INTO public.isu (
            tanggal, wilayah_id, sub_kategori_id, isu_utama, ringkasan,
            tokoh, organisasi, sumber, tingkat_ancaman,
            waktu_kejadian, lokasi_detail, jumlah_peserta,
            row_hash, created_by
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
        RETURNING no
        "#,
    )
    .bind(req.tanggal)
    .bind(req.wilayah_id)
    .bind(req.sub_kategori_id)
    .bind(&isu_utama)
    .bind(&ringkasan)
    .bind(&tokoh)
    .bind(&organisasi)
    .bind(&sumber)
    .bind(req.tingkat_ancaman)
    .bind(&waktu_kejadian)
    .bind(&lokasi_detail)
    .bind(req.jumlah_peserta)
    .bind(&row_hash)
    .bind(user_id)
    .fetch_one(&mut **tx)
    .await?;

    catat_audit_akses(
        tx,
        user_id,
        "buat_isu",
        "isu",
        Some(&no.to_string()),
        Some(json!({ "tanggal": req.tanggal, "wilayah_id": req.wilayah_id })),
    )
    .await?;

    get_isu_by_no(tx, no).await
}

pub async fn update_isu(
    tx: &mut Transaction<'_, Postgres>,
    no: i64,
    req: &UbahIsuReq,
    user_id: Uuid,
) -> AppResult<(IsuViewDto, NaiveDate)> {
    let lama = get_isu_by_no(tx, no).await?;
    validasi_referensi_isu_aktif(tx, req.wilayah_id, req.sub_kategori_id).await?;

    let isu_utama = normalisasi_spasi(&req.isu_utama);
    let ringkasan = req
        .ringkasan
        .as_deref()
        .map(normalisasi_spasi)
        .filter(|s| !s.is_empty());
    let tokoh = normalisasi_daftar_tokoh(&req.tokoh);
    let organisasi = normalisasi_daftar_tokoh(&req.organisasi);
    let sumber = req
        .sumber
        .as_deref()
        .map(normalisasi_spasi)
        .filter(|s| !s.is_empty());
    let waktu_kejadian = req
        .waktu_kejadian
        .as_deref()
        .map(normalisasi_spasi)
        .filter(|s| !s.is_empty());
    let lokasi_detail = req
        .lokasi_detail
        .as_deref()
        .map(normalisasi_spasi)
        .filter(|s| !s.is_empty());
    let row_hash = hitung_row_hash(req.tanggal, req.wilayah_id, &isu_utama, sumber.as_deref());

    sqlx::query(
        r#"
        UPDATE public.isu
        SET tanggal = $2, wilayah_id = $3, sub_kategori_id = $4,
            isu_utama = $5, ringkasan = $6, tokoh = $7, organisasi = $8, sumber = $9,
            tingkat_ancaman = $10, waktu_kejadian = $11, lokasi_detail = $12,
            jumlah_peserta = $13, row_hash = $14
        WHERE no = $1 AND deleted_at IS NULL
        "#,
    )
    .bind(no)
    .bind(req.tanggal)
    .bind(req.wilayah_id)
    .bind(req.sub_kategori_id)
    .bind(&isu_utama)
    .bind(&ringkasan)
    .bind(&tokoh)
    .bind(&organisasi)
    .bind(&sumber)
    .bind(req.tingkat_ancaman)
    .bind(&waktu_kejadian)
    .bind(&lokasi_detail)
    .bind(req.jumlah_peserta)
    .bind(&row_hash)
    .execute(&mut **tx)
    .await?;

    catat_audit_akses(
        tx,
        user_id,
        "ubah_isu",
        "isu",
        Some(&no.to_string()),
        Some(json!({ "tanggal_lama": lama.tanggal, "tanggal_baru": req.tanggal })),
    )
    .await?;

    let baru = get_isu_by_no(tx, no).await?;
    Ok((baru, lama.tanggal))
}

pub async fn soft_delete_isu(
    tx: &mut Transaction<'_, Postgres>,
    no: i64,
    user_id: Uuid,
) -> AppResult<NaiveDate> {
    let lama = get_isu_by_no(tx, no).await?;

    sqlx::query("UPDATE public.isu SET deleted_at = now() WHERE no = $1 AND deleted_at IS NULL")
        .bind(no)
        .execute(&mut **tx)
        .await?;

    catat_audit_akses(
        tx,
        user_id,
        "hapus_isu",
        "isu",
        Some(&no.to_string()),
        Some(json!({ "tanggal": lama.tanggal })),
    )
    .await?;

    Ok(lama.tanggal)
}

/// Mengekspor daftar isu (maks 100.000 baris per unduhan) dari `v_isu` ke CSV aman anti-injection.
pub async fn ekspor_isu_csv(
    tx: &mut Transaction<'_, Postgres>,
    filter: &FilterIsuQuery,
    user_id: Uuid,
) -> AppResult<Vec<u8>> {
    let mut f = filter.clone();
    f.limit = Some(10_000);
    let data = list_isu_keyset(tx, &f).await?;

    catat_audit_akses(
        tx,
        user_id,
        "ekspor_csv",
        "v_isu",
        None,
        Some(json!({ "jumlah_baris": data.items.len() })),
    )
    .await?;

    let mut wtr = csv::Writer::from_writer(Vec::new());
    wtr.write_record([
        "NO",
        "TANGGAL",
        "WAKTU_KEJADIAN",
        "KABUPATEN/KOTA",
        "LOKASI_DETAIL",
        "BIDANG",
        "TOPIK",
        "SUB_TOPIK",
        "ISU_UTAMA",
        "RINGKASAN",
        "JUMLAH_PESERTA",
        "ORGANISASI",
        "TOKOH",
        "SUMBER",
    ])
    .map_err(|e| AppError::Excel(e.to_string()))?;

    for item in &data.items {
        wtr.write_record([
            item.no.to_string(),
            item.tanggal.format("%Y-%m-%d").to_string(),
            amankan_teks_sel_ekspor(item.waktu_kejadian.as_deref().unwrap_or("")),
            amankan_teks_sel_ekspor(&item.kabupaten_kota),
            amankan_teks_sel_ekspor(item.lokasi_detail.as_deref().unwrap_or("")),
            amankan_teks_sel_ekspor(&format!("{} - {}", item.kategori_kode, item.kategori)),
            amankan_teks_sel_ekspor(&item.topik),
            amankan_teks_sel_ekspor(&format!(
                "{} - {}",
                item.sub_kategori_kode, item.sub_kategori
            )),
            amankan_teks_sel_ekspor(&item.isu_utama),
            amankan_teks_sel_ekspor(item.ringkasan.as_deref().unwrap_or("")),
            item.jumlah_peserta.map(|j| j.to_string()).unwrap_or_default(),
            amankan_teks_sel_ekspor(&item.organisasi.join("; ")),
            amankan_teks_sel_ekspor(&item.tokoh.join("; ")),
            amankan_teks_sel_ekspor(item.sumber.as_deref().unwrap_or("")),
        ])
        .map_err(|e| AppError::Excel(e.to_string()))?;
    }

    wtr.into_inner()
        .map_err(|e| AppError::Excel(format!("Gagal finalisasi CSV: {e}")))
}

/// Mengekspor daftar isu dari `v_isu` ke `.xlsx` aman anti-injection.
pub async fn ekspor_isu_xlsx(
    tx: &mut Transaction<'_, Postgres>,
    filter: &FilterIsuQuery,
    user_id: Uuid,
) -> AppResult<Vec<u8>> {
    let mut f = filter.clone();
    f.limit = Some(10_000);
    let data = list_isu_keyset(tx, &f).await?;

    catat_audit_akses(
        tx,
        user_id,
        "ekspor_xlsx",
        "v_isu",
        None,
        Some(json!({ "jumlah_baris": data.items.len() })),
    )
    .await?;

    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("DATA_ISU")
        .map_err(|e| AppError::Excel(e.to_string()))?;

    let header_fmt = Format::new().set_bold();
    let headers = [
        "NO",
        "TANGGAL",
        "WAKTU_KEJADIAN",
        "KABUPATEN/KOTA",
        "LOKASI_DETAIL",
        "BIDANG",
        "TOPIK",
        "SUB_TOPIK",
        "ISU_UTAMA",
        "RINGKASAN",
        "JUMLAH_PESERTA",
        "ORGANISASI",
        "TOKOH",
        "SUMBER",
    ];
    for (col, h) in headers.iter().enumerate() {
        ws.write_string_with_format(0, col as u16, *h, &header_fmt)
            .map_err(|e| AppError::Excel(e.to_string()))?;
    }

    for (idx, item) in data.items.iter().enumerate() {
        let r = (idx + 1) as u32;
        ws.write_number(r, 0, item.no as f64)
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 1, item.tanggal.format("%Y-%m-%d").to_string())
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(
            r,
            2,
            amankan_teks_sel_ekspor(item.waktu_kejadian.as_deref().unwrap_or("")),
        )
        .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 3, amankan_teks_sel_ekspor(&item.kabupaten_kota))
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(
            r,
            4,
            amankan_teks_sel_ekspor(item.lokasi_detail.as_deref().unwrap_or("")),
        )
        .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(
            r,
            5,
            amankan_teks_sel_ekspor(&format!("{} - {}", item.kategori_kode, item.kategori)),
        )
        .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 6, amankan_teks_sel_ekspor(&item.topik))
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(
            r,
            7,
            amankan_teks_sel_ekspor(&format!(
                "{} - {}",
                item.sub_kategori_kode, item.sub_kategori
            )),
        )
        .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 8, amankan_teks_sel_ekspor(&item.isu_utama))
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(
            r,
            9,
            amankan_teks_sel_ekspor(item.ringkasan.as_deref().unwrap_or("")),
        )
        .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(
            r,
            10,
            item.jumlah_peserta.map(|j| j.to_string()).unwrap_or_default(),
        )
        .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 11, amankan_teks_sel_ekspor(&item.organisasi.join("; ")))
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 12, amankan_teks_sel_ekspor(&item.tokoh.join("; ")))
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(
            r,
            13,
            amankan_teks_sel_ekspor(item.sumber.as_deref().unwrap_or("")),
        )
        .map_err(|e| AppError::Excel(e.to_string()))?;
    }

    ws.autofit();
    wb.save_to_buffer()
        .map_err(|e| AppError::Excel(e.to_string()))
}
