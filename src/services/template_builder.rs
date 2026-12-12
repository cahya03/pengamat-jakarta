use crate::auth::CurrentUser;
use crate::db::begin_rls_tx;
use crate::db::repos::referensi_repo::{ambil_daftar_wilayah, ambil_pohon_kategori};
use crate::error::{AppError, AppResult};
use crate::services::excel_kategori::amankan_teks_sel_ekspor;
use rust_xlsxwriter::{DataValidation, DataValidationRule, Format, Formula, Workbook};
use sqlx::PgPool;

/// Baris gagal untuk diekspor kembali menjadi Laporan Error `.xlsx`.
#[derive(Debug, Clone)]
pub struct BarisErrorEkspor {
    pub row_num: i32,
    pub tanggal: String,
    pub kabupaten_kota: String,
    pub kategori: String,
    pub sub_kategori: String,
    pub isu_utama: String,
    pub ringkasan: String,
    pub organisasi: String,
    pub tokoh: String,
    pub sumber: String,
    pub alasan_error: String,
}

/// Menghasilkan berkas template resmi `.xlsx` dengan dropdown validation dinamis dari database.
pub async fn buat_template_isu_xlsx(pool: &PgPool, user: &CurrentUser) -> AppResult<Vec<u8>> {
    let mut tx = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
    let tree = ambil_pohon_kategori(&mut tx, None, Some("aktif")).await?;
    let wilayah = ambil_daftar_wilayah(&mut tx).await?;
    tx.commit().await?;

    let mut wb = Workbook::new();

    // 1. Sheet DATA (header persis)
    let ws_data = wb.add_worksheet();
    ws_data
        .set_name("DATA")
        .map_err(|e| AppError::Excel(e.to_string()))?;

    let header_fmt = Format::new().set_bold();
    let headers = [
        "NO",
        "TANGGAL",
        "KABUPATEN/KOTA",
        "BIDANG",
        "SUB_TOPIK",
        "ISU_UTAMA",
        "RINGKASAN",
        "ORGANISASI",
        "TOKOH",
        "SUMBER",
    ];
    for (col, h) in headers.iter().enumerate() {
        ws_data
            .write_string_with_format(0, col as u16, *h, &header_fmt)
            .map_err(|e| AppError::Excel(e.to_string()))?;
    }

    // 2. Sheet PETUNJUK
    let ws_petunjuk = wb.add_worksheet();
    ws_petunjuk
        .set_name("PETUNJUK")
        .map_err(|e| AppError::Excel(e.to_string()))?;
    let petunjuk = [
        ("ATURAN PENGISIAN TEMPLATE IMPORT DATA PENGAMAT-JAKARTA", ""),
        ("1. NO", "Boleh dikosongkan; nomor urut dibuat otomatis oleh sistem."),
        ("2. TANGGAL", "Format yyyy-mm-dd, dd/mm/yyyy, serial Excel, atau teks Indonesia (mis. 10 Desember 2026)."),
        ("3. KABUPATEN/KOTA", "Pilih dari dropdown atau isi salah satu dari 12 Kab/Kota Jadetabek (tanpa Bogor/Kab. Bogor)."),
        ("4. BIDANG", "Opsional jika SUB_TOPIK diisi; jika diisi harus cocok dengan bidang induknya."),
        ("5. SUB_TOPIK", "Isi kode (mis. PL01) atau nama sub-topik yang aktif (mis. Giat Parpol)."),
        ("6. ISU_UTAMA", "Wajib diisi (judul/pokok isu)."),
        ("7. RINGKASAN", "Opsional, uraian ringkas isu."),
        ("8. ORGANISASI", "Opsional, nama organisasi/kelompok/ormas (pisahkan dengan `;` atau `,`)."),
        ("9. TOKOH", "Opsional, pisahkan beberapa tokoh dengan tanda titik koma (;) atau koma (,)."),
        ("10. SUMBER", "Opsional, sumber informasi/media/laporan."),
    ];
    for (idx, (k, v)) in petunjuk.iter().enumerate() {
        ws_petunjuk
            .write_string(idx as u32, 0, *k)
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws_petunjuk
            .write_string(idx as u32, 1, *v)
            .map_err(|e| AppError::Excel(e.to_string()))?;
    }
    ws_petunjuk.autofit();

    // 3. Sheet REFERENSI (daftar wilayah, kategori, sub-kategori aktif)
    let ws_ref = wb.add_worksheet();
    ws_ref
        .set_name("REFERENSI")
        .map_err(|e| AppError::Excel(e.to_string()))?;
    ws_ref
        .write_string_with_format(0, 0, "KABUPATEN_KOTA", &header_fmt)
        .map_err(|e| AppError::Excel(e.to_string()))?;
    ws_ref
        .write_string_with_format(0, 1, "BIDANG_KODE", &header_fmt)
        .map_err(|e| AppError::Excel(e.to_string()))?;
    ws_ref
        .write_string_with_format(0, 2, "BIDANG_NAMA", &header_fmt)
        .map_err(|e| AppError::Excel(e.to_string()))?;
    ws_ref
        .write_string_with_format(0, 3, "SUB_TOPIK_KODE", &header_fmt)
        .map_err(|e| AppError::Excel(e.to_string()))?;
    ws_ref
        .write_string_with_format(0, 4, "TOPIK", &header_fmt)
        .map_err(|e| AppError::Excel(e.to_string()))?;
    ws_ref
        .write_string_with_format(0, 5, "SUB_TOPIK_NAMA", &header_fmt)
        .map_err(|e| AppError::Excel(e.to_string()))?;

    let mut wil_count = 0u32;
    for (i, w) in wilayah.iter().filter(|w| w.aktif).enumerate() {
        ws_ref
            .write_string((i + 1) as u32, 0, &w.nama)
            .map_err(|e| AppError::Excel(e.to_string()))?;
        wil_count = (i + 1) as u32;
    }

    let mut kat_count = 0u32;
    for (i, k) in tree.iter().enumerate() {
        ws_ref
            .write_string((i + 1) as u32, 1, &k.kode)
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws_ref
            .write_string((i + 1) as u32, 2, &k.nama)
            .map_err(|e| AppError::Excel(e.to_string()))?;
        kat_count = (i + 1) as u32;
    }

    let mut sub_count = 0u32;
    let mut sub_row = 1u32;
    for k in &tree {
        for s in &k.sub_kategori {
            ws_ref
                .write_string(sub_row, 3, &s.kode)
                .map_err(|e| AppError::Excel(e.to_string()))?;
            ws_ref
                .write_string(sub_row, 4, &s.topik)
                .map_err(|e| AppError::Excel(e.to_string()))?;
            ws_ref
                .write_string(sub_row, 5, &s.nama)
                .map_err(|e| AppError::Excel(e.to_string()))?;
            sub_count = sub_row;
            sub_row += 1;
        }
    }
    ws_ref.autofit();

    // Tambahkan Data Validation Dropdown pada sheet DATA (baris 2..1000)
    if let Some(ws_data_mut) = wb.worksheets_mut().first_mut() {
        if wil_count > 0 {
            let dv_wil = DataValidation::new().allow_list_formula(Formula::new(format!(
                "=REFERENSI!$A$2:$A${}",
                wil_count + 1
            )));
            ws_data_mut
                .add_data_validation(1, 2, 1000, 2, &dv_wil)
                .map_err(|e| AppError::Excel(e.to_string()))?;
        }
        if kat_count > 0 {
            let dv_kat = DataValidation::new().allow_list_formula(Formula::new(format!(
                "=REFERENSI!$B$2:$B${}",
                kat_count + 1
            )));
            ws_data_mut
                .add_data_validation(1, 3, 1000, 3, &dv_kat)
                .map_err(|e| AppError::Excel(e.to_string()))?;
        }
        if sub_count > 0 {
            let dv_sub = DataValidation::new().allow_list_formula(Formula::new(format!(
                "=REFERENSI!$D$2:$D${}",
                sub_count + 1
            )));
            ws_data_mut
                .add_data_validation(1, 4, 1000, 4, &dv_sub)
                .map_err(|e| AppError::Excel(e.to_string()))?;
        }

        let dv_date = DataValidation::new().allow_date(DataValidationRule::Between(
            rust_xlsxwriter::ExcelDateTime::from_ymd(2000, 1, 1)
                .map_err(|e| AppError::Excel(e.to_string()))?,
            rust_xlsxwriter::ExcelDateTime::from_ymd(2035, 12, 31)
                .map_err(|e| AppError::Excel(e.to_string()))?,
        ));
        ws_data_mut
            .add_data_validation(1, 1, 1000, 1, &dv_date)
            .map_err(|e| AppError::Excel(e.to_string()))?;

        ws_data_mut.autofit();
    }

    wb.save_to_buffer()
        .map_err(|e| AppError::Excel(e.to_string()))
}

/// Menghasilkan Laporan Error `.xlsx` dalam format template + kolom `ALASAN_ERROR`
/// agar analis dapat memperbaiki baris gagal dan mengunggahnya kembali.
pub fn buat_laporan_error_xlsx(baris: &[BarisErrorEkspor]) -> AppResult<Vec<u8>> {
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("DATA")
        .map_err(|e| AppError::Excel(e.to_string()))?;

    let header_fmt = Format::new().set_bold();
    let headers = [
        "NO",
        "TANGGAL",
        "KABUPATEN/KOTA",
        "BIDANG",
        "SUB_TOPIK",
        "ISU_UTAMA",
        "RINGKASAN",
        "ORGANISASI",
        "TOKOH",
        "SUMBER",
        "ALASAN_ERROR",
    ];
    for (col, h) in headers.iter().enumerate() {
        ws.write_string_with_format(0, col as u16, *h, &header_fmt)
            .map_err(|e| AppError::Excel(e.to_string()))?;
    }

    for (idx, b) in baris.iter().enumerate() {
        let r = (idx + 1) as u32;
        ws.write_number(r, 0, b.row_num as f64)
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 1, amankan_teks_sel_ekspor(&b.tanggal))
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 2, amankan_teks_sel_ekspor(&b.kabupaten_kota))
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 3, amankan_teks_sel_ekspor(&b.kategori))
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 4, amankan_teks_sel_ekspor(&b.sub_kategori))
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 5, amankan_teks_sel_ekspor(&b.isu_utama))
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 6, amankan_teks_sel_ekspor(&b.ringkasan))
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 7, amankan_teks_sel_ekspor(&b.organisasi))
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 8, amankan_teks_sel_ekspor(&b.tokoh))
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 9, amankan_teks_sel_ekspor(&b.sumber))
            .map_err(|e| AppError::Excel(e.to_string()))?;
        ws.write_string(r, 10, amankan_teks_sel_ekspor(&b.alasan_error))
            .map_err(|e| AppError::Excel(e.to_string()))?;
    }

    ws.autofit();
    wb.save_to_buffer()
        .map_err(|e| AppError::Excel(e.to_string()))
}
