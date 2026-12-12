use crate::auth::CurrentUser;
use crate::db::begin_rls_tx;
use crate::db::repos::referensi_repo::{
    ambil_pohon_kategori, catat_perubahan_log, tandai_aturan_perlu_ditinjau,
};
use crate::error::{AppError, AppResult};
use crate::services::excel_kategori::{
    amankan_teks_sel_ekspor, normalisasi_spasi, parse_kategori_xlsx_bytes,
    validasi_berkas_excel_aman, ParsedKategoriWorkbook,
};
use rust_xlsxwriter::{Format, Workbook};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffPerubahanField {
    pub field: String,
    pub lama: String,
    pub baru: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemBaruDto {
    pub kategori_kode: String,
    pub kategori_nama: String,
    pub kategori_baru: bool,
    pub topik: String,
    pub kode: String,
    pub nama: String,
    pub ruang_lingkup: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemBerubahDto {
    pub sub_kategori_id: i32,
    pub kode: String,
    pub perubahan: Vec<DiffPerubahanField>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemCocokNamaDto {
    pub kode_file: String,
    pub nama_file: String,
    pub kategori_kode_file: String,
    pub kandidat_db_id: i32,
    pub kandidat_kode_lama: String,
    pub kandidat_nama_lama: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemHilangDto {
    pub sub_kategori_id: i32,
    pub kategori_kode: String,
    pub kode: String,
    pub nama: String,
    pub jumlah_isu: i64,
}

/// Hasil preview perbedaan upload `KATEGORI.xlsx` dibanding database saat ini.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewImportKategoriDto {
    pub batch_id: Uuid,
    pub nama_file: String,
    pub jumlah_baru: usize,
    pub jumlah_kandidat_cocok_nama: usize,
    pub jumlah_berubah: usize,
    pub jumlah_tidak_berubah: usize,
    pub jumlah_hilang_di_file: usize,
    pub baru: Vec<ItemBaruDto>,
    pub kandidat_cocok_nama: Vec<ItemCocokNamaDto>,
    pub berubah: Vec<ItemBerubahDto>,
    pub hilang_di_file: Vec<ItemHilangDto>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct KonfirmasiImportKategoriReq {
    pub batch_id: Uuid,
    /// `"biarkan"` atau `"nonaktifkan"` untuk sub-kategori yang tidak ada di file unggahan.
    #[serde(default = "default_aksi_hilang")]
    pub aksi_hilang: String,
    /// Pemetaan opsional: kode baru di file -> ID sub-kategori lama di DB hasil pencocokan nama.
    #[serde(default)]
    pub cocokkan_nama_ke_id: HashMap<String, i32>,
}

fn default_aksi_hilang() -> String {
    "biarkan".to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct HasilImportKategoriDto {
    pub batch_id: Uuid,
    pub kategori_ditambah: usize,
    pub sub_ditambah: usize,
    pub sub_diubah: usize,
    pub sub_dinonaktifkan: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KategoriImportSnapshot {
    parsed: ParsedKategoriWorkbook,
    preview: PreviewImportKategoriDto,
}

/// Mengekspor kategori dan sub-kategori saat ini ke format `.xlsx` yang identik dengan `seed/KATEGORI.xlsx`.
pub async fn ekspor_kategori_xlsx(
    pool: &PgPool,
    user: &CurrentUser,
    hanya_aktif: bool,
) -> AppResult<Vec<u8>> {
    let mut tx = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
    let status_filter = if hanya_aktif { Some("aktif") } else { None };
    let tree = ambil_pohon_kategori(&mut tx, None, status_filter).await?;
    tx.commit().await?;

    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("KATEGORI")
        .map_err(|e| AppError::Excel(format!("Gagal menamai sheet: {e}")))?;

    let header_fmt = Format::new().set_bold();
    let headers = [
        "NO",
        "ID_BIDANG",
        "BIDANG",
        "TOPIK",
        "ID_SUB_TOPIK",
        "SUB_TOPIK",
        "CONTOH_ORGANISASI",
    ];
    for (col, h) in headers.iter().enumerate() {
        ws.write_string_with_format(0, col as u16, *h, &header_fmt)
            .map_err(|e| AppError::Excel(e.to_string()))?;
    }

    let fmt = Format::new();
    let mut row_idx: u32 = 1;
    let mut no_urut: u32 = 1;

    for kat in &tree {
        if kat.sub_kategori.is_empty() {
            continue;
        }
        let start_row = row_idx;
        let end_row = row_idx + (kat.sub_kategori.len() as u32) - 1;

        let mut topik_start = row_idx;
        let mut current_topik = kat.sub_kategori[0].topik.clone();

        for (idx, sub) in kat.sub_kategori.iter().enumerate() {
            ws.write_number(row_idx, 0, no_urut as f64)
                .map_err(|e| AppError::Excel(e.to_string()))?;
            if idx == 0 {
                ws.write_string(row_idx, 1, amankan_teks_sel_ekspor(&kat.kode))
                    .map_err(|e| AppError::Excel(e.to_string()))?;
                ws.write_string(row_idx, 2, amankan_teks_sel_ekspor(&kat.nama))
                    .map_err(|e| AppError::Excel(e.to_string()))?;
            }
            if idx == 0 || sub.topik != current_topik {
                if idx > 0 && (row_idx - 1) > topik_start {
                    ws.merge_range(
                        topik_start,
                        3,
                        row_idx - 1,
                        3,
                        &amankan_teks_sel_ekspor(&current_topik),
                        &fmt,
                    )
                    .map_err(|e| AppError::Excel(e.to_string()))?;
                }
                current_topik = sub.topik.clone();
                topik_start = row_idx;
                ws.write_string(row_idx, 3, amankan_teks_sel_ekspor(&sub.topik))
                    .map_err(|e| AppError::Excel(e.to_string()))?;
            }
            ws.write_string(row_idx, 4, amankan_teks_sel_ekspor(&sub.kode))
                .map_err(|e| AppError::Excel(e.to_string()))?;
            ws.write_string(row_idx, 5, amankan_teks_sel_ekspor(&sub.nama))
                .map_err(|e| AppError::Excel(e.to_string()))?;
            ws.write_string(row_idx, 6, amankan_teks_sel_ekspor(&sub.ruang_lingkup))
                .map_err(|e| AppError::Excel(e.to_string()))?;

            row_idx += 1;
            no_urut += 1;
        }

        if end_row > topik_start {
            ws.merge_range(
                topik_start,
                3,
                end_row,
                3,
                &amankan_teks_sel_ekspor(&current_topik),
                &fmt,
            )
            .map_err(|e| AppError::Excel(e.to_string()))?;
        }
        if end_row > start_row {
            ws.merge_range(
                start_row,
                1,
                end_row,
                1,
                &amankan_teks_sel_ekspor(&kat.kode),
                &fmt,
            )
            .map_err(|e| AppError::Excel(e.to_string()))?;
            ws.merge_range(
                start_row,
                2,
                end_row,
                2,
                &amankan_teks_sel_ekspor(&kat.nama),
                &fmt,
            )
            .map_err(|e| AppError::Excel(e.to_string()))?;
        }
    }

    ws.autofit();
    wb.save_to_buffer()
        .map_err(|e| AppError::Excel(format!("Gagal menghasilkan buffer Excel: {e}")))
}

/// Mem-parsing file kategori Excel dan menghasilkan preview diff tanpa mengubah tabel referensi.
pub async fn preview_import_kategori(
    pool: &PgPool,
    admin: &CurrentUser,
    nama_file: &str,
    bytes: &[u8],
    max_bytes: usize,
) -> AppResult<PreviewImportKategoriDto> {
    validasi_berkas_excel_aman(nama_file, bytes, max_bytes)?;
    let parsed = parse_kategori_xlsx_bytes(bytes)?;

    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let file_hash = hex::encode(hasher.finalize());

    let mut tx = begin_rls_tx(pool, admin.id, admin.role.as_str()).await?;
    let tree = ambil_pohon_kategori(&mut tx, None, None).await?;

    let mut db_kat_by_kode: HashMap<String, (i32, String, bool)> = HashMap::new();
    let mut db_sub_by_kode: HashMap<String, (String, crate::models::referensi::SubKategoriDto)> =
        HashMap::new();
    let mut db_sub_by_nama: HashMap<String, Vec<(String, crate::models::referensi::SubKategoriDto)>> =
        HashMap::new();

    for kat in &tree {
        db_kat_by_kode.insert(
            kat.kode.to_uppercase(),
            (kat.id, kat.nama.clone(), kat.aktif),
        );
        for sub in &kat.sub_kategori {
            db_sub_by_kode.insert(sub.kode.to_uppercase(), (kat.kode.clone(), sub.clone()));
            db_sub_by_nama
                .entry(normalisasi_spasi(&sub.nama).to_lowercase())
                .or_default()
                .push((kat.kode.clone(), sub.clone()));
        }
    }

    let file_kat_map: HashMap<String, String> = parsed
        .kategori
        .iter()
        .map(|k| (k.kode.to_uppercase(), k.nama.clone()))
        .collect();

    let mut baru = Vec::new();
    let mut kandidat_cocok_nama = Vec::new();
    let mut berubah = Vec::new();
    let mut tidak_berubah = 0usize;
    let mut matched_db_sub_ids: HashSet<i32> = HashSet::new();

    for sub_file in &parsed.sub_kategori {
        let kode_upper = sub_file.kode.to_uppercase();
        let kat_kode_upper = sub_file.kategori_kode.to_uppercase();
        let kat_nama_file = file_kat_map
            .get(&kat_kode_upper)
            .cloned()
            .unwrap_or_else(|| kat_kode_upper.clone());

        if let Some((db_kat_kode, db_sub)) = db_sub_by_kode.get(&kode_upper) {
            matched_db_sub_ids.insert(db_sub.id);
            let mut diff = Vec::new();

            if !db_kat_kode.eq_ignore_ascii_case(&kat_kode_upper) {
                diff.push(DiffPerubahanField {
                    field: "kategori_induk".into(),
                    lama: db_kat_kode.clone(),
                    baru: kat_kode_upper.clone(),
                });
            }
            if db_sub.topik != sub_file.topik {
                diff.push(DiffPerubahanField {
                    field: "topik".into(),
                    lama: db_sub.topik.clone(),
                    baru: sub_file.topik.clone(),
                });
            }
            if db_sub.nama != sub_file.nama {
                diff.push(DiffPerubahanField {
                    field: "sub_topik".into(),
                    lama: db_sub.nama.clone(),
                    baru: sub_file.nama.clone(),
                });
            }
            if db_sub.ruang_lingkup != sub_file.ruang_lingkup {
                diff.push(DiffPerubahanField {
                    field: "ruang_lingkup".into(),
                    lama: db_sub.ruang_lingkup.clone(),
                    baru: sub_file.ruang_lingkup.clone(),
                });
            }
            if !db_sub.aktif {
                diff.push(DiffPerubahanField {
                    field: "aktif".into(),
                    lama: "nonaktif".into(),
                    baru: "aktif".into(),
                });
            }

            if diff.is_empty() {
                tidak_berubah += 1;
            } else {
                berubah.push(ItemBerubahDto {
                    sub_kategori_id: db_sub.id,
                    kode: db_sub.kode.clone(),
                    perubahan: diff,
                });
            }
        } else {
            let nama_norm = normalisasi_spasi(&sub_file.nama).to_lowercase();
            let kandidat = db_sub_by_nama.get(&nama_norm).and_then(|list| {
                list.iter()
                    .find(|(_, s)| !matched_db_sub_ids.contains(&s.id))
                    .map(|(_, s)| s)
            });

            if let Some(cand) = kandidat {
                matched_db_sub_ids.insert(cand.id);
                kandidat_cocok_nama.push(ItemCocokNamaDto {
                    kode_file: kode_upper,
                    nama_file: sub_file.nama.clone(),
                    kategori_kode_file: kat_kode_upper,
                    kandidat_db_id: cand.id,
                    kandidat_kode_lama: cand.kode.clone(),
                    kandidat_nama_lama: cand.nama.clone(),
                });
            } else {
                baru.push(ItemBaruDto {
                    kategori_kode: kat_kode_upper.clone(),
                    kategori_nama: kat_nama_file,
                    kategori_baru: !db_kat_by_kode.contains_key(&kat_kode_upper),
                    topik: sub_file.topik.clone(),
                    kode: kode_upper,
                    nama: sub_file.nama.clone(),
                    ruang_lingkup: sub_file.ruang_lingkup.clone(),
                });
            }
        }
    }

    let mut hilang_di_file = Vec::new();
    for kat in &tree {
        for sub in &kat.sub_kategori {
            if sub.aktif && !matched_db_sub_ids.contains(&sub.id) {
                hilang_di_file.push(ItemHilangDto {
                    sub_kategori_id: sub.id,
                    kategori_kode: kat.kode.clone(),
                    kode: sub.kode.clone(),
                    nama: sub.nama.clone(),
                    jumlah_isu: sub.jumlah_isu,
                });
            }
        }
    }

    let batch_id = Uuid::new_v4();
    let preview = PreviewImportKategoriDto {
        batch_id,
        nama_file: nama_file.to_string(),
        jumlah_baru: baru.len(),
        jumlah_kandidat_cocok_nama: kandidat_cocok_nama.len(),
        jumlah_berubah: berubah.len(),
        jumlah_tidak_berubah: tidak_berubah,
        jumlah_hilang_di_file: hilang_di_file.len(),
        baru,
        kandidat_cocok_nama,
        berubah,
        hilang_di_file,
    };

    let snapshot = KategoriImportSnapshot {
        parsed: parsed.clone(),
        preview: preview.clone(),
    };

    sqlx::query(
        r#"
        INSERT INTO public.import_batch (
            id, tipe, nama_file, file_hash, ukuran_bytes, total_baris,
            valid_count, status, kolom_mapping, uploaded_by
        )
        VALUES ($1, 'kategori', $2, $3, $4, $5, $5, 'READY_FOR_REVIEW', $6, $7)
        "#,
    )
    .bind(batch_id)
    .bind(nama_file)
    .bind(file_hash)
    .bind(bytes.len() as i64)
    .bind(parsed.sub_kategori.len() as i32)
    .bind(serde_json::to_value(&snapshot).map_err(|e| AppError::Validasi(e.to_string()))?)
    .bind(admin.id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(preview)
}

/// Menerapkan hasil preview import kategori secara atomik dalam satu transaksi
/// dan mencatat seluruh perubahan ke `ref_perubahan_log`.
pub async fn konfirmasi_import_kategori(
    pool: &PgPool,
    admin: &CurrentUser,
    req: &KonfirmasiImportKategoriReq,
) -> AppResult<HasilImportKategoriDto> {
    if !matches!(req.aksi_hilang.as_str(), "biarkan" | "nonaktifkan") {
        return Err(AppError::Validasi(
            "aksi_hilang harus bernilai 'biarkan' atau 'nonaktifkan'".into(),
        ));
    }

    let mut tx = begin_rls_tx(pool, admin.id, admin.role.as_str()).await?;
    let batch_row = sqlx::query(
        "SELECT status, kolom_mapping FROM public.import_batch WHERE id = $1 AND tipe = 'kategori' FOR UPDATE",
    )
    .bind(req.batch_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::TidakDitemukan("Batch import kategori tidak ditemukan".into()))?;

    let status: String = batch_row.get("status");
    if status != "READY_FOR_REVIEW" {
        return Err(AppError::Konflik(format!(
            "Batch import kategori tidak berada pada status READY_FOR_REVIEW (status saat ini: {status})"
        )));
    }

    let snapshot_val: serde_json::Value = batch_row.get("kolom_mapping");
    let snapshot: KategoriImportSnapshot = serde_json::from_value(snapshot_val)
        .map_err(|e| AppError::Validasi(format!("Snapshot preview rusak: {e}")))?;

    let mut kategori_ditambah = 0usize;
    let mut sub_ditambah = 0usize;
    let mut sub_diubah = 0usize;
    let mut sub_dinonaktifkan = 0usize;

    // 1. Pastikan semua kategori induk tersedia & terbaru
    let mut kat_id_map: HashMap<String, i32> = HashMap::new();
    for kat in &snapshot.parsed.kategori {
        let existing = sqlx::query(
            "SELECT id, nama, aktif FROM public.ref_kategori WHERE UPPER(kode) = UPPER($1)",
        )
        .bind(&kat.kode)
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(row) = existing {
            let kat_id: i32 = row.get("id");
            let nama_lama: String = row.get("nama");
            let aktif_lama: bool = row.get("aktif");
            if nama_lama != kat.nama || !aktif_lama {
                sqlx::query("UPDATE public.ref_kategori SET nama = $2, aktif = true WHERE id = $1")
                    .bind(kat_id)
                    .bind(&kat.nama)
                    .execute(&mut *tx)
                    .await?;
                catat_perubahan_log(
                    &mut tx,
                    "kategori",
                    kat_id,
                    "import_ubah",
                    Some(json!({ "nama": nama_lama, "aktif": aktif_lama })),
                    Some(json!({ "nama": kat.nama, "aktif": true })),
                    admin.id,
                )
                .await?;
            }
            kat_id_map.insert(kat.kode.to_uppercase(), kat_id);
        } else {
            let row = sqlx::query(
                r#"
                INSERT INTO public.ref_kategori (kode, nama, urutan, aktif)
                VALUES ($1, $2, $3, true)
                RETURNING id
                "#,
            )
            .bind(kat.kode.to_uppercase())
            .bind(&kat.nama)
            .bind(kat.urutan)
            .fetch_one(&mut *tx)
            .await?;
            let kat_id: i32 = row.get("id");
            kategori_ditambah += 1;
            catat_perubahan_log(
                &mut tx,
                "kategori",
                kat_id,
                "import_tambah",
                None,
                Some(json!(&kat)),
                admin.id,
            )
            .await?;
            kat_id_map.insert(kat.kode.to_uppercase(), kat_id);
        }
    }

    // 2. Proses setiap sub-kategori dari file
    for sub in &snapshot.parsed.sub_kategori {
        let kode_upper = sub.kode.to_uppercase();
        let kat_id = kat_id_map
            .get(&sub.kategori_kode.to_uppercase())
            .copied()
            .ok_or_else(|| {
                AppError::Validasi(format!("Kategori induk '{}' hilang", sub.kategori_kode))
            })?;

        // Cek apakah admin mencocokkan kode baru ini ke ID sub-kategori lama berdasarkan nama
        if let Some(&target_existing_id) = req.cocokkan_nama_ke_id.get(&kode_upper) {
            let lama_row = sqlx::query(
                "SELECT id, kategori_id, kode, nama, ruang_lingkup, aktif FROM public.ref_sub_kategori WHERE id = $1",
            )
            .bind(target_existing_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| AppError::TidakDitemukan("Target pencocokan nama tidak ditemukan".into()))?;

            let kode_lama: String = lama_row.get("kode");
            let nama_lama: String = lama_row.get("nama");

            sqlx::query(
                r#"
                UPDATE public.ref_sub_kategori
                SET kategori_id = $2, kode = $3, topik = $4, nama = $5, ruang_lingkup = $6, urutan = $7, aktif = true
                WHERE id = $1
                "#,
            )
            .bind(target_existing_id)
            .bind(kat_id)
            .bind(&kode_upper)
            .bind(&sub.topik)
            .bind(&sub.nama)
            .bind(&sub.ruang_lingkup)
            .bind(sub.urutan)
            .execute(&mut *tx)
            .await?;

            sub_diubah += 1;
            catat_perubahan_log(
                &mut tx,
                "sub_kategori",
                target_existing_id,
                "import_cocokkan_nama",
                Some(json!({ "kode": kode_lama, "nama": nama_lama })),
                Some(json!({ "kode": kode_upper, "nama": sub.nama, "kategori_id": kat_id })),
                admin.id,
            )
            .await?;
            continue;
        }

        let existing = sqlx::query(
            "SELECT id, kategori_id, kode, topik, nama, ruang_lingkup, aktif FROM public.ref_sub_kategori WHERE UPPER(kode) = UPPER($1)",
        )
        .bind(&kode_upper)
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(row) = existing {
            let sub_id: i32 = row.get("id");
            let kat_lama: i32 = row.get("kategori_id");
            let topik_lama: String = row.get("topik");
            let nama_lama: String = row.get("nama");
            let ruang_lama: String = row.get("ruang_lingkup");
            let aktif_lama: bool = row.get("aktif");

            if kat_lama != kat_id
                || topik_lama != sub.topik
                || nama_lama != sub.nama
                || ruang_lama != sub.ruang_lingkup
                || !aktif_lama
            {
                sqlx::query(
                    r#"
                    UPDATE public.ref_sub_kategori
                    SET kategori_id = $2, topik = $3, nama = $4, ruang_lingkup = $5, urutan = $6, aktif = true
                    WHERE id = $1
                    "#,
                )
                .bind(sub_id)
                .bind(kat_id)
                .bind(&sub.topik)
                .bind(&sub.nama)
                .bind(&sub.ruang_lingkup)
                .bind(sub.urutan)
                .execute(&mut *tx)
                .await?;

                sub_diubah += 1;
                catat_perubahan_log(
                    &mut tx,
                    "sub_kategori",
                    sub_id,
                    "import_ubah",
                    Some(json!({
                        "kategori_id": kat_lama,
                        "topik": topik_lama,
                        "nama": nama_lama,
                        "ruang_lingkup": ruang_lama,
                        "aktif": aktif_lama
                    })),
                    Some(json!({
                        "kategori_id": kat_id,
                        "topik": sub.topik,
                        "nama": sub.nama,
                        "ruang_lingkup": sub.ruang_lingkup,
                        "aktif": true
                    })),
                    admin.id,
                )
                .await?;
            }
        } else {
            let row = sqlx::query(
                r#"
                INSERT INTO public.ref_sub_kategori (
                    kategori_id, kode, topik, nama, ruang_lingkup, urutan, aktif
                )
                VALUES ($1, $2, $3, $4, $5, $6, true)
                RETURNING id
                "#,
            )
            .bind(kat_id)
            .bind(&kode_upper)
            .bind(&sub.topik)
            .bind(&sub.nama)
            .bind(&sub.ruang_lingkup)
            .bind(sub.urutan)
            .fetch_one(&mut *tx)
            .await?;

            let sub_id: i32 = row.get("id");
            sub_ditambah += 1;
            catat_perubahan_log(
                &mut tx,
                "sub_kategori",
                sub_id,
                "import_tambah",
                None,
                Some(json!(&sub)),
                admin.id,
            )
            .await?;
        }
    }

    // 3. Tangani sub-kategori di DB yang tidak ada di file unggahan
    if req.aksi_hilang == "nonaktifkan" {
        let matched_by_name_ids: HashSet<i32> = req.cocokkan_nama_ke_id.values().copied().collect();
        for hilang in &snapshot.preview.hilang_di_file {
            if matched_by_name_ids.contains(&hilang.sub_kategori_id) {
                continue;
            }
            sqlx::query("UPDATE public.ref_sub_kategori SET aktif = false WHERE id = $1")
                .bind(hilang.sub_kategori_id)
                .execute(&mut *tx)
                .await?;

            tandai_aturan_perlu_ditinjau(
                &mut tx,
                hilang.sub_kategori_id,
                &format!(
                    "Sub-kategori '{}' dinonaktifkan lewat import kategori",
                    hilang.kode
                ),
            )
            .await?;

            catat_perubahan_log(
                &mut tx,
                "sub_kategori",
                hilang.sub_kategori_id,
                "import_nonaktifkan",
                Some(json!({ "kode": hilang.kode, "aktif": true })),
                Some(json!({ "kode": hilang.kode, "aktif": false })),
                admin.id,
            )
            .await?;

            sub_dinonaktifkan += 1;
        }
    }

    sqlx::query(
        r#"
        UPDATE public.import_batch
        SET status = 'COMPLETED',
            inserted_count = $2,
            updated_count = $3,
            finished_at = now()
        WHERE id = $1
        "#,
    )
    .bind(req.batch_id)
    .bind(sub_ditambah as i32)
    .bind((sub_diubah + sub_dinonaktifkan) as i32)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(HasilImportKategoriDto {
        batch_id: req.batch_id,
        kategori_ditambah,
        sub_ditambah,
        sub_diubah,
        sub_dinonaktifkan,
    })
}
