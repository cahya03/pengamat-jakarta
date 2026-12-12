use crate::auth::CurrentUser;
use crate::db::begin_rls_tx;
use crate::db::repos::isu_repo::{catat_audit_akses, hitung_row_hash, normalisasi_daftar_tokoh};
use crate::error::{AppError, AppResult};
use crate::services::agregasi::refresh_agregasi_rentang;
use crate::services::excel_kategori::{normalisasi_spasi, validasi_berkas_excel_aman};
use crate::services::template_builder::{buat_laporan_error_xlsx, BarisErrorEkspor};
use crate::services::wilayah_seed::normalisasi_alias;
use calamine::{open_workbook_auto_from_rs, Data, Reader};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::PathBuf;
use uuid::Uuid;

pub const IMPORT_CHUNK_SIZE: usize = 5_000;

#[derive(Debug, Clone, Serialize)]
pub struct UploadIsuResp {
    pub batch_id: Uuid,
    pub status: String,
    pub peringatan_file_sama: Option<String>,
    pub total_baris: i32,
    pub valid_count: i32,
    pub error_count: i32,
    pub duplikat_count: i32,
    pub detected_headers: Vec<String>,
}

/// Pemetaan indeks kolom manual ketika header berkas tidak dikenali otomatis.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MappingKolomIsuReq {
    pub tanggal: usize,
    pub kabupaten_kota: usize,
    pub kategori: Option<usize>,
    pub sub_kategori: usize,
    pub isu_utama: usize,
    pub ringkasan: Option<usize>,
    #[serde(default)]
    pub organisasi: Option<usize>,
    pub tokoh: Option<usize>,
    pub sumber: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProgressImportDto {
    pub batch_id: Uuid,
    pub status: String,
    pub total_baris: i32,
    pub valid_count: i32,
    pub error_count: i32,
    pub duplikat_count: i32,
    pub inserted_count: i32,
    pub updated_count: i32,
    pub selesai: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PreviewBarisValid {
    pub row_num: i32,
    pub tanggal: NaiveDate,
    pub kabupaten_kota: String,
    pub sub_kategori_kode: String,
    pub isu_utama: String,
    pub tokoh: Vec<String>,
    pub organisasi: Vec<String>,
    pub sumber: Option<String>,
    pub is_duplicate: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PreviewBarisError {
    pub row_num: i32,
    pub error_msg: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PreviewImportIsuDto {
    pub batch_id: Uuid,
    pub nama_file: String,
    pub status: String,
    pub total_baris: i32,
    pub valid_count: i32,
    pub error_count: i32,
    pub duplikat_count: i32,
    pub sampel_valid: Vec<PreviewBarisValid>,
    pub daftar_error: Vec<PreviewBarisError>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct KonfirmasiImportIsuReq {
    #[serde(default = "default_mode_duplikat")]
    pub mode_duplikat: String,
    #[serde(default = "default_mode_error")]
    pub mode_error: String,
}

fn default_mode_duplikat() -> String {
    "lewati".to_string()
}

fn default_mode_error() -> String {
    "impor_valid".to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct HasilImportIsuDto {
    pub batch_id: Uuid,
    pub status: String,
    pub inserted_count: i32,
    pub updated_count: i32,
    pub skipped_count: i32,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct RiwayatImportDto {
    pub id: Uuid,
    pub tipe: String,
    pub nama_file: String,
    pub total_baris: i32,
    pub valid_count: i32,
    pub error_count: i32,
    pub duplikat_count: i32,
    pub inserted_count: i32,
    pub status: String,
    pub uploaded_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub rolled_back_at: Option<DateTime<Utc>>,
}

/// Mem-parsing tanggal dari serial Excel, `yyyy-mm-dd`, `dd/mm/yyyy`, `dd-mm-yyyy`,
/// maupun teks Indonesia seperti `"10 Desember 2026"` atau `"10 Des 2026"`.
pub fn parse_tanggal_toleran(
    cell: Option<&Data>,
    raw_text: &str,
    reject_future: bool,
    today: NaiveDate,
) -> Result<NaiveDate, String> {
    let mut parsed: Option<NaiveDate> = None;

    if let Some(Data::DateTime(dt)) = cell {
        let f = dt.as_f64();
        if (20000.0..=80000.0).contains(&f) {
            if let Some(epoch) = NaiveDate::from_ymd_opt(1899, 12, 30) {
                parsed = Some(epoch + Duration::days(f.trunc() as i64));
            }
        }
    } else if let Some(Data::Float(f)) = cell {
        if (20000.0..=80000.0).contains(f) {
            if let Some(epoch) = NaiveDate::from_ymd_opt(1899, 12, 30) {
                parsed = Some(epoch + Duration::days(f.trunc() as i64));
            }
        }
    } else if let Some(Data::Int(i)) = cell {
        if (20000..=80000).contains(i) {
            if let Some(epoch) = NaiveDate::from_ymd_opt(1899, 12, 30) {
                parsed = Some(epoch + Duration::days(*i));
            }
        }
    }

    let text = normalisasi_spasi(raw_text);
    if parsed.is_none() && !text.is_empty() {
        if let Ok(serial) = text.parse::<i64>() {
            if (20000..=80000).contains(&serial) {
                if let Some(epoch) = NaiveDate::from_ymd_opt(1899, 12, 30) {
                    parsed = Some(epoch + Duration::days(serial));
                }
            }
        }
    }

    if parsed.is_none() && !text.is_empty() {
        for fmt in ["%Y-%m-%d", "%d/%m/%Y", "%d-%m-%Y", "%Y/%m/%d"] {
            if let Ok(d) = NaiveDate::parse_from_str(&text, fmt) {
                parsed = Some(d);
                break;
            }
        }
    }

    if parsed.is_none() && !text.is_empty() {
        parsed = parse_tanggal_indonesia(&text);
    }

    let date = parsed.ok_or_else(|| format!("Format tanggal tidak dikenali: '{text}'"))?;

    if reject_future && date > today {
        return Err(format!(
            "Tanggal {date} berada di masa depan (melebihi {today})"
        ));
    }

    Ok(date)
}

fn parse_tanggal_indonesia(text: &str) -> Option<NaiveDate> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.len() != 3 {
        return None;
    }
    let day: u32 = parts[0].parse().ok()?;
    let year: i32 = parts[2].parse().ok()?;
    let month: u32 = match parts[1].to_lowercase().as_str() {
        "jan" | "januari" => 1,
        "feb" | "februari" => 2,
        "mar" | "maret" => 3,
        "apr" | "april" => 4,
        "mei" => 5,
        "jun" | "juni" => 6,
        "jul" | "juli" => 7,
        "agu" | "agt" | "agustus" => 8,
        "sep" | "sept" | "september" => 9,
        "okt" | "oktober" => 10,
        "nov" | "november" => 11,
        "des" | "desember" => 12,
        _ => return None,
    };
    NaiveDate::from_ymd_opt(year, month, day)
}

/// Memecah kolom TOKOH dengan pemisah `;`, `,`, atau baris baru, trim & hilangkan duplikat.
pub fn parse_tokoh_toleran(raw: &str) -> Vec<String> {
    let items: Vec<String> = raw
        .split([';', ',', '\n', '\r'])
        .map(str::to_string)
        .collect();
    normalisasi_daftar_tokoh(&items)
}

fn normalisasi_header_isu(h: &str) -> String {
    normalisasi_spasi(h)
        .to_uppercase()
        .replace([' ', '-', '/'], "_")
}

#[derive(Debug, Clone)]
struct RawRowIsu {
    row_num: i32,
    sheet_name: String,
    tanggal_cell: Option<Data>,
    tanggal_str: String,
    wilayah: String,
    kategori: String,
    sub_kategori: String,
    isu_utama: String,
    ringkasan: String,
    organisasi: String,
    tokoh: String,
    sumber: String,
}

fn cell_to_text(cell: Option<&Data>) -> String {
    match cell {
        Some(Data::String(s)) => normalisasi_spasi(s),
        Some(Data::Float(f)) => {
            if f.fract() == 0.0 {
                format!("{:.0}", f)
            } else {
                f.to_string()
            }
        }
        Some(Data::Int(i)) => i.to_string(),
        Some(Data::Bool(b)) => b.to_string(),
        Some(Data::DateTime(dt)) => {
            let f = dt.as_f64();
            NaiveDate::from_ymd_opt(1899, 12, 30)
                .map(|epoch| (epoch + Duration::days(f.trunc() as i64)).format("%Y-%m-%d").to_string())
                .unwrap_or_default()
        }
        _ => String::new(),
    }
}

fn mapping_to_hashmap(m: &MappingKolomIsuReq) -> HashMap<&'static str, usize> {
    let mut map = HashMap::new();
    map.insert("TANGGAL", m.tanggal);
    map.insert("KABUPATEN_KOTA", m.kabupaten_kota);
    map.insert("SUB_KATEGORI", m.sub_kategori);
    map.insert("ISU_UTAMA", m.isu_utama);
    if let Some(k) = m.kategori {
        map.insert("KATEGORI", k);
    }
    if let Some(r) = m.ringkasan {
        map.insert("RINGKASAN", r);
    }
    if let Some(o) = m.organisasi {
        map.insert("ORGANISASI", o);
    }
    if let Some(t) = m.tokoh {
        map.insert("TOKOH", t);
    }
    if let Some(s) = m.sumber {
        map.insert("SUMBER", s);
    }
    map
}

fn deteksi_kolom_isu(headers: &[String]) -> Option<HashMap<&'static str, usize>> {
    let mut map = HashMap::new();
    for (idx, h) in headers.iter().enumerate() {
        let norm = normalisasi_header_isu(h);
        match norm.as_str() {
            "TANGGAL" | "TGL" | "DATE" => {
                map.entry("TANGGAL").or_insert(idx);
            }
            "KABUPATEN_KOTA" | "KAB_KOTA" | "WILAYAH" | "KOTA_KABUPATEN" => {
                map.entry("KABUPATEN_KOTA").or_insert(idx);
            }
            "BIDANG" | "ID_BIDANG" | "KODE_BIDANG" | "KATEGORI" | "ID_KATEGORI"
            | "KODE_KATEGORI" => {
                map.entry("KATEGORI").or_insert(idx);
            }
            "SUB_TOPIK" | "ID_SUB_TOPIK" | "KODE_SUB_TOPIK" | "SUB_KATEGORI"
            | "ID_SUB_KATEGORI" | "KODE_SUB_KATEGORI" => {
                map.entry("SUB_KATEGORI").or_insert(idx);
            }
            "ISU_UTAMA" | "ISU" | "JUDUL" => {
                map.entry("ISU_UTAMA").or_insert(idx);
            }
            "RINGKASAN" | "URAIAN" | "DESKRIPSI" => {
                map.entry("RINGKASAN").or_insert(idx);
            }
            "ORGANISASI" | "ORMAS" | "KELOMPOK" | "LSM" => {
                map.entry("ORGANISASI").or_insert(idx);
            }
            "TOKOH" | "AKTOR" => {
                map.entry("TOKOH").or_insert(idx);
            }
            "SUMBER" | "MEDIA" => {
                map.entry("SUMBER").or_insert(idx);
            }
            _ => {}
        }
    }

    if map.contains_key("TANGGAL")
        && map.contains_key("KABUPATEN_KOTA")
        && map.contains_key("SUB_KATEGORI")
        && map.contains_key("ISU_UTAMA")
    {
        Some(map)
    } else {
        None
    }
}

fn parse_raw_rows_csv(
    bytes: &[u8],
    explicit_mapping: Option<&MappingKolomIsuReq>,
) -> AppResult<(Vec<RawRowIsu>, Vec<String>)> {
    let mut rdr = csv::ReaderBuilder::new()
        .flexible(true)
        .has_headers(false)
        .from_reader(Cursor::new(bytes));

    let mut records_iter = rdr.records();
    let mut header_idx_map: Option<HashMap<&'static str, usize>> = None;
    let mut detected_headers = Vec::new();

    for rec_res in &mut records_iter {
        let rec = rec_res.map_err(|e| AppError::Excel(format!("CSV tidak valid: {e}")))?;
        let row_vec: Vec<String> = rec.iter().map(normalisasi_spasi).collect();
        if row_vec.iter().all(|s| s.is_empty()) {
            continue;
        }
        if let Some(exp) = explicit_mapping {
            detected_headers = row_vec;
            header_idx_map = Some(mapping_to_hashmap(exp));
            break;
        } else if let Some(m) = deteksi_kolom_isu(&row_vec) {
            detected_headers = row_vec;
            header_idx_map = Some(m);
            break;
        } else if detected_headers.is_empty() {
            detected_headers = row_vec;
        }
    }

    let Some(cols) = header_idx_map else {
        return Ok((Vec::new(), detected_headers));
    };

    let mut out = Vec::new();
    for (i, rec_res) in records_iter.enumerate() {
        let rec = rec_res.map_err(|e| AppError::Excel(format!("CSV baris gagal: {e}")))?;
        let get = |key: &str| -> String {
            cols.get(key)
                .and_then(|&idx| rec.get(idx))
                .map(normalisasi_spasi)
                .unwrap_or_default()
        };
        let tgl = get("TANGGAL");
        let wil = get("KABUPATEN_KOTA");
        let sub = get("SUB_KATEGORI");
        let isu = get("ISU_UTAMA");
        if tgl.is_empty() && wil.is_empty() && sub.is_empty() && isu.is_empty() {
            continue;
        }
        out.push(RawRowIsu {
            row_num: (i + 2) as i32,
            sheet_name: "CSV".into(),
            tanggal_cell: None,
            tanggal_str: tgl,
            wilayah: wil,
            kategori: get("KATEGORI"),
            sub_kategori: sub,
            isu_utama: isu,
            ringkasan: get("RINGKASAN"),
            organisasi: get("ORGANISASI"),
            tokoh: get("TOKOH"),
            sumber: get("SUMBER"),
        });
    }

    Ok((out, detected_headers))
}

fn parse_raw_rows_excel(
    bytes: &[u8],
    sheet_pilihan: Option<&str>,
    explicit_mapping: Option<&MappingKolomIsuReq>,
) -> AppResult<(Vec<RawRowIsu>, Vec<String>)> {
    let mut wb = open_workbook_auto_from_rs(Cursor::new(bytes))
        .map_err(|e| AppError::Excel(format!("Gagal membuka berkas Excel: {e}")))?;

    let sheets: Vec<String> = match sheet_pilihan {
        Some(s) if !s.trim().is_empty() && s != "__ALL__" => vec![s.to_string()],
        _ => {
            let all = wb.sheet_names().to_vec();
            all.into_iter()
                .filter(|n| !matches!(n.to_uppercase().as_str(), "PETUNJUK" | "REFERENSI"))
                .collect()
        }
    };

    let mut all_rows = Vec::new();
    let mut detected_headers = Vec::new();

    for sheet_name in sheets {
        let Ok(range) = wb.worksheet_range(&sheet_name) else {
            continue;
        };
        let mut rows_iter = range.rows().enumerate();
        let mut cols_opt: Option<HashMap<&'static str, usize>> = None;

        for (_idx, row) in &mut rows_iter {
            let row_vec: Vec<String> = row.iter().map(|c| cell_to_text(Some(c))).collect();
            if row_vec.iter().all(|s| s.is_empty()) {
                continue;
            }
            if let Some(exp) = explicit_mapping {
                detected_headers = row_vec;
                cols_opt = Some(mapping_to_hashmap(exp));
                break;
            } else if let Some(m) = deteksi_kolom_isu(&row_vec) {
                detected_headers = row_vec;
                cols_opt = Some(m);
                break;
            } else if detected_headers.is_empty() {
                detected_headers = row_vec;
            }
        }

        let Some(cols) = cols_opt else {
            continue;
        };

        for (r_idx, row) in rows_iter {
            let get = |key: &str| -> String {
                cols.get(key)
                    .and_then(|&idx| row.get(idx))
                    .map(|c| cell_to_text(Some(c)))
                    .unwrap_or_default()
            };
            let tgl_cell = cols.get("TANGGAL").and_then(|&idx| row.get(idx)).cloned();
            let tgl_str = cell_to_text(tgl_cell.as_ref());
            let wil = get("KABUPATEN_KOTA");
            let sub = get("SUB_KATEGORI");
            let isu = get("ISU_UTAMA");
            if tgl_str.is_empty() && wil.is_empty() && sub.is_empty() && isu.is_empty() {
                continue;
            }

            all_rows.push(RawRowIsu {
                row_num: (r_idx + 1) as i32,
                sheet_name: sheet_name.clone(),
                tanggal_cell: tgl_cell,
                tanggal_str: tgl_str,
                wilayah: wil,
                kategori: get("KATEGORI"),
                sub_kategori: sub,
                isu_utama: isu,
                ringkasan: get("RINGKASAN"),
                organisasi: get("ORGANISASI"),
                tokoh: get("TOKOH"),
                sumber: get("SUMBER"),
            });
        }
    }

    Ok((all_rows, detected_headers))
}

struct LookupReferensiIsu {
    wil_lookup: HashMap<String, (i32, bool)>,
    kat_lookup: HashMap<String, (i32, bool)>,
    sub_lookup: HashMap<String, (i32, i32, bool)>,
}

async fn muat_lookup_referensi(pool: &PgPool, user: &CurrentUser) -> AppResult<LookupReferensiIsu> {
    let mut tx = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
    let wil_rows = sqlx::query("SELECT id, nama, aktif FROM public.ref_wilayah")
        .fetch_all(&mut *tx)
        .await?;
    let mut wil_lookup: HashMap<String, (i32, bool)> = HashMap::new();
    for r in wil_rows {
        let id: i32 = r.get("id");
        let nama: String = r.get("nama");
        let aktif: bool = r.get("aktif");
        wil_lookup.insert(normalisasi_alias(&nama), (id, aktif));
    }
    let alias_rows = sqlx::query(
        "SELECT a.alias, w.id, w.aktif FROM public.ref_wilayah_alias a JOIN public.ref_wilayah w ON w.id = a.wilayah_id",
    )
    .fetch_all(&mut *tx)
    .await?;
    for r in alias_rows {
        let alias: String = r.get("alias");
        let id: i32 = r.get("id");
        let aktif: bool = r.get("aktif");
        wil_lookup.insert(normalisasi_alias(&alias), (id, aktif));
    }

    let kat_rows = sqlx::query("SELECT id, kode, nama, aktif FROM public.ref_kategori")
        .fetch_all(&mut *tx)
        .await?;
    let mut kat_lookup: HashMap<String, (i32, bool)> = HashMap::new();
    for r in kat_rows {
        let id: i32 = r.get("id");
        let kode: String = r.get("kode");
        let nama: String = r.get("nama");
        let aktif: bool = r.get("aktif");
        let kode_upper = kode.to_uppercase();
        let nama_lower = normalisasi_spasi(&nama).to_lowercase();
        kat_lookup.insert(kode_upper.clone(), (id, aktif));
        kat_lookup.insert(nama_lower, (id, aktif));
        if kode_upper == "SB" {
            kat_lookup.entry("sosbud".to_string()).or_insert((id, aktif));
            kat_lookup
                .entry("sosial budaya".to_string())
                .or_insert((id, aktif));
        } else if kode_upper == "HK" {
            kat_lookup.entry("hankam".to_string()).or_insert((id, aktif));
            kat_lookup
                .entry("pertahanan dan keamanan".to_string())
                .or_insert((id, aktif));
        }
    }

    let sub_rows = sqlx::query(
        "SELECT id, kategori_id, kode, topik, nama, aktif FROM public.ref_sub_kategori",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut sub_lookup: HashMap<String, (i32, i32, bool)> = HashMap::new();
    for r in sub_rows {
        let id: i32 = r.get("id");
        let kat_id: i32 = r.get("kategori_id");
        let kode: String = r.get("kode");
        let topik: String = r.get("topik");
        let nama: String = r.get("nama");
        let aktif: bool = r.get("aktif");
        let nama_lower = normalisasi_spasi(&nama).to_lowercase();
        let topik_lower = normalisasi_spasi(&topik).to_lowercase();
        sub_lookup.insert(kode.to_uppercase(), (id, kat_id, aktif));
        sub_lookup.insert(nama_lower.clone(), (id, kat_id, aktif));
        if !topik_lower.is_empty() {
            sub_lookup.insert(format!("{topik_lower} - {nama_lower}"), (id, kat_id, aktif));
        }
    }
    tx.commit().await?;

    Ok(LookupReferensiIsu {
        wil_lookup,
        kat_lookup,
        sub_lookup,
    })
}

async fn validasi_dan_simpan_staging(
    pool: &PgPool,
    user: &CurrentUser,
    batch_id: Uuid,
    raw_rows: Vec<RawRowIsu>,
    reject_future_dates: bool,
) -> AppResult<(i32, i32, i32, i32)> {
    let lookup = muat_lookup_referensi(pool, user).await?;
    let today = Utc::now().date_naive();
    let total_baris = raw_rows.len() as i32;
    let mut valid_count = 0i32;
    let mut error_count = 0i32;
    let mut duplikat_count = 0i32;

    struct ValidatedRow {
        row_num: i32,
        sheet_name: String,
        tanggal: Option<NaiveDate>,
        wilayah_id: Option<i32>,
        sub_kategori_id: Option<i32>,
        isu_utama: Option<String>,
        ringkasan: Option<String>,
        tokoh: Vec<String>,
        organisasi: Vec<String>,
        sumber: Option<String>,
        row_hash: Option<String>,
        is_duplicate: bool,
        error_msg: Option<String>,
        raw_row: serde_json::Value,
    }

    let mut validated: Vec<ValidatedRow> = Vec::with_capacity(raw_rows.len());
    let mut candidate_hashes: Vec<String> = Vec::new();

    for r in raw_rows {
        let mut errors: Vec<String> = Vec::new();

        let tanggal = match parse_tanggal_toleran(
            r.tanggal_cell.as_ref(),
            &r.tanggal_str,
            reject_future_dates,
            today,
        ) {
            Ok(d) => Some(d),
            Err(e) => {
                errors.push(format!("TANGGAL: {e}"));
                None
            }
        };

        let wil_norm = normalisasi_alias(&r.wilayah);
        let wilayah_id = match lookup.wil_lookup.get(&wil_norm) {
            Some(&(id, true)) => Some(id),
            Some(&(_, false)) => {
                errors.push(format!(
                    "KABUPATEN/KOTA: '{}' berstatus nonaktif",
                    r.wilayah
                ));
                None
            }
            None => {
                errors.push(format!(
                    "KABUPATEN/KOTA: '{}' tidak dikenali sebagai wilayah Jadetabek",
                    r.wilayah
                ));
                None
            }
        };

        let sub_key_upper = r.sub_kategori.to_uppercase();
        let sub_key_lower = normalisasi_spasi(&r.sub_kategori).to_lowercase();
        let sub_match = lookup
            .sub_lookup
            .get(&sub_key_upper)
            .or_else(|| lookup.sub_lookup.get(&sub_key_lower))
            .copied();

        let sub_kategori_id = match sub_match {
            Some((sub_id, kat_id_sub, true)) => {
                if !r.kategori.trim().is_empty() {
                    let kat_upper = r.kategori.to_uppercase();
                    let kat_lower = normalisasi_spasi(&r.kategori).to_lowercase();
                    match lookup
                        .kat_lookup
                        .get(&kat_upper)
                        .or_else(|| lookup.kat_lookup.get(&kat_lower))
                    {
                        Some(&(kat_id, true)) if kat_id == kat_id_sub => Some(sub_id),
                        Some(&(kat_id, true)) => {
                            errors.push(format!(
                                "KATEGORI: '{}' tidak cocok dengan SUB_KATEGORI '{}' (kat_id {kat_id} != {kat_id_sub})",
                                r.kategori, r.sub_kategori
                            ));
                            None
                        }
                        Some(&(_, false)) => {
                            errors.push(format!("KATEGORI: '{}' berstatus nonaktif", r.kategori));
                            None
                        }
                        None => {
                            errors.push(format!("KATEGORI: '{}' tidak ditemukan", r.kategori));
                            None
                        }
                    }
                } else {
                    Some(sub_id)
                }
            }
            Some((_, _, false)) => {
                errors.push(format!(
                    "SUB_KATEGORI: '{}' berstatus nonaktif",
                    r.sub_kategori
                ));
                None
            }
            None => {
                errors.push(format!(
                    "SUB_KATEGORI: '{}' tidak ditemukan",
                    r.sub_kategori
                ));
                None
            }
        };

        let isu_clean = normalisasi_spasi(&r.isu_utama);
        if isu_clean.len() < 3 {
            errors.push("ISU_UTAMA: wajib diisi minimal 3 karakter".into());
        } else if isu_clean.len() > 2_000 {
            errors.push("ISU_UTAMA: melebihi batas 2000 karakter".into());
        }

        let sumber_opt = Some(normalisasi_spasi(&r.sumber)).filter(|s| !s.is_empty());
        let ringkasan_opt = Some(normalisasi_spasi(&r.ringkasan)).filter(|s| !s.is_empty());
        let tokoh = parse_tokoh_toleran(&r.tokoh);
        let organisasi = parse_tokoh_toleran(&r.organisasi);

        let row_hash = match (tanggal, wilayah_id) {
            (Some(t), Some(w)) if errors.is_empty() => {
                let h = hitung_row_hash(t, w, &isu_clean, sumber_opt.as_deref());
                candidate_hashes.push(h.clone());
                Some(h)
            }
            _ => None,
        };

        let error_msg = if errors.is_empty() {
            valid_count += 1;
            None
        } else {
            error_count += 1;
            Some(errors.join("; "))
        };

        validated.push(ValidatedRow {
            row_num: r.row_num,
            sheet_name: r.sheet_name,
            tanggal,
            wilayah_id,
            sub_kategori_id,
            isu_utama: if isu_clean.is_empty() {
                None
            } else {
                Some(isu_clean)
            },
            ringkasan: ringkasan_opt,
            tokoh,
            organisasi,
            sumber: sumber_opt,
            row_hash,
            is_duplicate: false,
            error_msg,
            raw_row: json!({
                "tanggal": r.tanggal_str,
                "kabupaten_kota": r.wilayah,
                "kategori": r.kategori,
                "sub_kategori": r.sub_kategori,
                "isu_utama": r.isu_utama,
                "ringkasan": r.ringkasan,
                "organisasi": r.organisasi,
                "tokoh": r.tokoh,
                "sumber": r.sumber,
            }),
        });
    }

    let mut existing_hashes: HashSet<String> = HashSet::new();
    if !candidate_hashes.is_empty() {
        let mut tx_dup = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
        for chunk in candidate_hashes.chunks(IMPORT_CHUNK_SIZE) {
            let found: Vec<String> = sqlx::query_scalar(
                "SELECT row_hash FROM public.isu WHERE deleted_at IS NULL AND row_hash = ANY($1)",
            )
            .bind(chunk)
            .fetch_all(&mut *tx_dup)
            .await?;
            existing_hashes.extend(found);
        }
        tx_dup.commit().await?;
    }

    for v in &mut validated {
        if v.error_msg.is_none() {
            if let Some(ref h) = v.row_hash {
                if existing_hashes.contains(h) {
                    v.is_duplicate = true;
                    duplikat_count += 1;
                }
            }
        }
    }

    // Simpan ke import_staging per chunk 5.000 baris menggunakan UNNEST
    for chunk in validated.chunks(IMPORT_CHUNK_SIZE) {
        let mut tx_stg = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
        let row_nums: Vec<i32> = chunk.iter().map(|r| r.row_num).collect();
        let sheets: Vec<String> = chunk.iter().map(|r| r.sheet_name.clone()).collect();
        let tanggals: Vec<Option<NaiveDate>> = chunk.iter().map(|r| r.tanggal).collect();
        let wilayahs: Vec<Option<i32>> = chunk.iter().map(|r| r.wilayah_id).collect();
        let subs: Vec<Option<i32>> = chunk.iter().map(|r| r.sub_kategori_id).collect();
        let isus: Vec<Option<String>> = chunk.iter().map(|r| r.isu_utama.clone()).collect();
        let ringkasans: Vec<Option<String>> = chunk.iter().map(|r| r.ringkasan.clone()).collect();
        let tokohs: Vec<String> = chunk.iter().map(|r| r.tokoh.join("; ")).collect();
        let organisasis: Vec<String> = chunk.iter().map(|r| r.organisasi.join("; ")).collect();
        let sumbers: Vec<Option<String>> = chunk.iter().map(|r| r.sumber.clone()).collect();
        let hashes: Vec<Option<String>> = chunk.iter().map(|r| r.row_hash.clone()).collect();
        let dups: Vec<bool> = chunk.iter().map(|r| r.is_duplicate).collect();
        let errs: Vec<Option<String>> = chunk.iter().map(|r| r.error_msg.clone()).collect();
        let raws: Vec<serde_json::Value> = chunk.iter().map(|r| r.raw_row.clone()).collect();

        sqlx::query(
            r#"
            INSERT INTO public.import_staging (
                batch_id, row_num, sheet_name, tanggal, wilayah_id, sub_kategori_id,
                isu_utama, ringkasan, tokoh, organisasi, sumber, row_hash, is_duplicate, error_msg, raw_row
            )
            SELECT
                $1,
                u.row_num, u.sheet_name, u.tanggal, u.wilayah_id, u.sub_kategori_id,
                u.isu_utama, u.ringkasan,
                CASE WHEN u.tokoh_str = '' THEN '{}'::TEXT[] ELSE string_to_array(u.tokoh_str, '; ') END,
                CASE WHEN u.org_str = '' THEN '{}'::TEXT[] ELSE string_to_array(u.org_str, '; ') END,
                u.sumber, u.row_hash, u.is_duplicate, u.error_msg, u.raw_row
            FROM UNNEST(
                $2::INT[], $3::TEXT[], $4::DATE[], $5::INT[], $6::INT[],
                $7::TEXT[], $8::TEXT[], $9::TEXT[], $10::TEXT[], $11::TEXT[], $12::TEXT[],
                $13::BOOL[], $14::TEXT[], $15::JSONB[]
            ) AS u(
                row_num, sheet_name, tanggal, wilayah_id, sub_kategori_id,
                isu_utama, ringkasan, tokoh_str, org_str, sumber, row_hash,
                is_duplicate, error_msg, raw_row
            )
            "#,
        )
        .bind(batch_id)
        .bind(&row_nums)
        .bind(&sheets)
        .bind(&tanggals)
        .bind(&wilayahs)
        .bind(&subs)
        .bind(&isus)
        .bind(&ringkasans)
        .bind(&tokohs)
        .bind(&organisasis)
        .bind(&sumbers)
        .bind(&hashes)
        .bind(&dups)
        .bind(&errs)
        .bind(&raws)
        .execute(&mut *tx_stg)
        .await?;
        tx_stg.commit().await?;
    }

    let mut tx_fin = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
    sqlx::query(
        r#"
        UPDATE public.import_batch
        SET total_baris = $2,
            valid_count = $3,
            error_count = $4,
            duplikat_count = $5,
            status = 'READY_FOR_REVIEW'
        WHERE id = $1
        "#,
    )
    .bind(batch_id)
    .bind(total_baris)
    .bind(valid_count)
    .bind(error_count)
    .bind(duplikat_count)
    .execute(&mut *tx_fin)
    .await?;
    tx_fin.commit().await?;

    Ok((total_baris, valid_count, error_count, duplikat_count))
}

fn path_berkas_sementara(temp_dir: &str, batch_id: Uuid, is_csv: bool) -> PathBuf {
    let ext = if is_csv { "csv" } else { "xlsx" };
    PathBuf::from(temp_dir).join(format!("{batch_id}.{ext}"))
}

/// Opsi konfigurasi untuk unggahan dan validasi berkas import isu.
#[derive(Debug, Clone)]
pub struct OpsiUploadIsu {
    pub sheet_pilihan: Option<String>,
    pub max_bytes: usize,
    pub reject_future_dates: bool,
    pub temp_upload_dir: String,
}

/// Mengunggah berkas Excel/CSV data isu, memvalidasi di `spawn_blocking`, dan mengisi `import_staging`.
pub async fn upload_dan_validasi_isu(
    pool: &PgPool,
    user: &CurrentUser,
    nama_file: &str,
    bytes: Vec<u8>,
    opsi: OpsiUploadIsu,
) -> AppResult<UploadIsuResp> {
    if bytes.is_empty() {
        return Err(AppError::Validasi("Berkas unggahan kosong".into()));
    }
    if bytes.len() > opsi.max_bytes {
        return Err(AppError::Validasi(format!(
            "Ukuran berkas melebihi batas {} MB",
            opsi.max_bytes / (1024 * 1024)
        )));
    }

    let is_csv = nama_file.to_lowercase().ends_with(".csv");
    if !is_csv {
        validasi_berkas_excel_aman(nama_file, &bytes, opsi.max_bytes)?;
    }

    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let file_hash = hex::encode(hasher.finalize());

    let mut tx = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
    let prev_upload: Option<DateTime<Utc>> = sqlx::query_scalar(
        "SELECT created_at FROM public.import_batch WHERE file_hash = $1 AND tipe = 'isu' ORDER BY created_at DESC LIMIT 1",
    )
    .bind(&file_hash)
    .fetch_optional(&mut *tx)
    .await?;

    let peringatan_file_sama = prev_upload.map(|dt| {
        format!(
            "Berkas dengan hash yang sama pernah diunggah pada {}",
            dt.format("%d-%m-%Y %H:%M UTC")
        )
    });

    let batch_id = Uuid::new_v4();
    sqlx::query(
        r#"
        INSERT INTO public.import_batch (
            id, tipe, nama_file, file_hash, ukuran_bytes, status, uploaded_by
        )
        VALUES ($1, 'isu', $2, $3, $4, 'VALIDATING', $5)
        "#,
    )
    .bind(batch_id)
    .bind(nama_file)
    .bind(&file_hash)
    .bind(bytes.len() as i64)
    .bind(user.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    let bytes_clone = bytes.clone();
    let sheet_clone = opsi.sheet_pilihan.clone();
    let parse_res = tokio::task::spawn_blocking(move || {
        if is_csv {
            parse_raw_rows_csv(&bytes_clone, None)
        } else {
            parse_raw_rows_excel(&bytes_clone, sheet_clone.as_deref(), None)
        }
    })
    .await
    .map_err(|e| AppError::Excel(format!("Task parsing gagal: {e}")))??;

    let (raw_rows, detected_headers) = parse_res;
    if raw_rows.is_empty() && !detected_headers.is_empty() {
        std::fs::create_dir_all(&opsi.temp_upload_dir)?;
        let temp_path = path_berkas_sementara(&opsi.temp_upload_dir, batch_id, is_csv);
        std::fs::write(&temp_path, &bytes)?;

        let mut tx_map = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
        sqlx::query(
            "UPDATE public.import_batch SET status = 'NEEDS_MAPPING', kolom_mapping = $2 WHERE id = $1",
        )
        .bind(batch_id)
        .bind(json!({
            "is_csv": is_csv,
            "sheet": opsi.sheet_pilihan,
            "detected_headers": detected_headers,
        }))
        .execute(&mut *tx_map)
        .await?;
        tx_map.commit().await?;

        return Ok(UploadIsuResp {
            batch_id,
            status: "NEEDS_MAPPING".into(),
            peringatan_file_sama,
            total_baris: 0,
            valid_count: 0,
            error_count: 0,
            duplikat_count: 0,
            detected_headers,
        });
    }

    let (total_baris, valid_count, error_count, duplikat_count) = validasi_dan_simpan_staging(
        pool,
        user,
        batch_id,
        raw_rows,
        opsi.reject_future_dates,
    )
    .await?;

    Ok(UploadIsuResp {
        batch_id,
        status: "READY_FOR_REVIEW".into(),
        peringatan_file_sama,
        total_baris,
        valid_count,
        error_count,
        duplikat_count,
        detected_headers,
    })
}

/// Menerapkan pemetaan kolom manual untuk berkas berstatus `NEEDS_MAPPING`,
/// memvalidasi isi berkas, lalu selalu menghapus berkas sementara setelah selesai.
pub async fn terapkan_mapping_dan_validasi_isu(
    pool: &PgPool,
    user: &CurrentUser,
    batch_id: Uuid,
    mapping: MappingKolomIsuReq,
    reject_future_dates: bool,
    temp_upload_dir: &str,
) -> AppResult<UploadIsuResp> {
    let mut tx = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
    let row = sqlx::query(
        "SELECT status, kolom_mapping FROM public.import_batch WHERE id = $1 AND tipe = 'isu' FOR UPDATE",
    )
    .bind(batch_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::TidakDitemukan("Batch import tidak ditemukan".into()))?;

    let status: String = row.get("status");
    if status != "NEEDS_MAPPING" {
        return Err(AppError::Konflik(format!(
            "Batch tidak membutuhkan pemetaan kolom (status: {status})"
        )));
    }

    let meta: serde_json::Value = row
        .get::<Option<serde_json::Value>, _>("kolom_mapping")
        .unwrap_or_else(|| json!({}));
    let is_csv = meta
        .get("is_csv")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let sheet_pilihan = meta
        .get("sheet")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    sqlx::query("UPDATE public.import_batch SET status = 'VALIDATING' WHERE id = $1")
        .bind(batch_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    let temp_path = path_berkas_sementara(temp_upload_dir, batch_id, is_csv);
    let bytes = std::fs::read(&temp_path).map_err(|_| {
        AppError::TidakDitemukan("Berkas sementara sudah tidak tersedia; silakan unggah ulang".into())
    })?;
    // Pastikan berkas sementara selalu dihapus segera setelah dibaca ke memori
    let _ = std::fs::remove_file(&temp_path);

    let mapping_clone = mapping.clone();
    let parse_res = tokio::task::spawn_blocking(move || {
        if is_csv {
            parse_raw_rows_csv(&bytes, Some(&mapping_clone))
        } else {
            parse_raw_rows_excel(&bytes, sheet_pilihan.as_deref(), Some(&mapping_clone))
        }
    })
    .await
    .map_err(|e| AppError::Excel(format!("Task parsing gagal: {e}")))??;

    let (raw_rows, detected_headers) = parse_res;
    let (total_baris, valid_count, error_count, duplikat_count) = validasi_dan_simpan_staging(
        pool,
        user,
        batch_id,
        raw_rows,
        reject_future_dates,
    )
    .await?;

    Ok(UploadIsuResp {
        batch_id,
        status: "READY_FOR_REVIEW".into(),
        peringatan_file_sama: None,
        total_baris,
        valid_count,
        error_count,
        duplikat_count,
        detected_headers,
    })
}

/// Mengambil status progres terkini suatu batch import untuk stream SSE.
pub async fn ambil_progress_import_isu(
    pool: &PgPool,
    user: &CurrentUser,
    batch_id: Uuid,
) -> AppResult<ProgressImportDto> {
    let mut tx = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
    let row = sqlx::query(
        r#"
        SELECT status, total_baris, valid_count, error_count, duplikat_count, inserted_count, updated_count
        FROM public.import_batch
        WHERE id = $1
        "#,
    )
    .bind(batch_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::TidakDitemukan("Batch import tidak ditemukan".into()))?;
    tx.commit().await?;

    let status: String = row.get("status");
    let selesai = !matches!(status.as_str(), "UPLOADED" | "VALIDATING" | "IMPORTING");

    Ok(ProgressImportDto {
        batch_id,
        status,
        total_baris: row.get("total_baris"),
        valid_count: row.get("valid_count"),
        error_count: row.get("error_count"),
        duplikat_count: row.get("duplikat_count"),
        inserted_count: row.get("inserted_count"),
        updated_count: row.get("updated_count"),
        selesai,
    })
}

pub async fn ambil_preview_import_isu(
    pool: &PgPool,
    user: &CurrentUser,
    batch_id: Uuid,
) -> AppResult<PreviewImportIsuDto> {
    let mut tx = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
    let batch = sqlx::query(
        "SELECT nama_file, status, total_baris, valid_count, error_count, duplikat_count FROM public.import_batch WHERE id = $1 AND tipe = 'isu'",
    )
    .bind(batch_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::TidakDitemukan("Batch import tidak ditemukan".into()))?;

    let valid_rows = sqlx::query(
        r#"
        SELECT s.row_num, s.tanggal, w.nama AS kabupaten_kota, sk.kode AS sub_kategori_kode,
               s.isu_utama, s.tokoh, s.organisasi, s.sumber, s.is_duplicate
        FROM public.import_staging s
        JOIN public.ref_wilayah w ON w.id = s.wilayah_id
        JOIN public.ref_sub_kategori sk ON sk.id = s.sub_kategori_id
        WHERE s.batch_id = $1 AND s.error_msg IS NULL
        ORDER BY s.row_num ASC
        LIMIT 50
        "#,
    )
    .bind(batch_id)
    .fetch_all(&mut *tx)
    .await?;

    let err_rows = sqlx::query(
        r#"
        SELECT row_num, error_msg
        FROM public.import_staging
        WHERE batch_id = $1 AND error_msg IS NOT NULL
        ORDER BY row_num ASC
        LIMIT 200
        "#,
    )
    .bind(batch_id)
    .fetch_all(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(PreviewImportIsuDto {
        batch_id,
        nama_file: batch.get("nama_file"),
        status: batch.get("status"),
        total_baris: batch.get("total_baris"),
        valid_count: batch.get("valid_count"),
        error_count: batch.get("error_count"),
        duplikat_count: batch.get("duplikat_count"),
        sampel_valid: valid_rows
            .into_iter()
            .map(|r| PreviewBarisValid {
                row_num: r.get("row_num"),
                tanggal: r.get("tanggal"),
                kabupaten_kota: r.get("kabupaten_kota"),
                sub_kategori_kode: r.get("sub_kategori_kode"),
                isu_utama: r.get("isu_utama"),
                tokoh: r.get("tokoh"),
                organisasi: r.get("organisasi"),
                sumber: r.get("sumber"),
                is_duplicate: r.get("is_duplicate"),
            })
            .collect(),
        daftar_error: err_rows
            .into_iter()
            .map(|r| PreviewBarisError {
                row_num: r.get("row_num"),
                error_msg: r.get("error_msg"),
            })
            .collect(),
    })
}

/// Mengonfirmasi import staging ke tabel `isu` secara bertahap (chunk 5.000 baris)
/// agar memori tetap stabil, lalu memicu refresh `agg_harian`.
pub async fn konfirmasi_import_isu(
    pool: &PgPool,
    user: &CurrentUser,
    batch_id: Uuid,
    req: &KonfirmasiImportIsuReq,
) -> AppResult<HasilImportIsuDto> {
    if !matches!(
        req.mode_duplikat.as_str(),
        "lewati" | "timpa" | "tetap_masukkan"
    ) {
        return Err(AppError::Validasi(
            "mode_duplikat harus 'lewati', 'timpa', atau 'tetap_masukkan'".into(),
        ));
    }
    if !matches!(req.mode_error.as_str(), "impor_valid" | "batalkan_semua") {
        return Err(AppError::Validasi(
            "mode_error harus 'impor_valid' atau 'batalkan_semua'".into(),
        ));
    }

    let mut tx_init = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
    let batch = sqlx::query(
        "SELECT status, error_count FROM public.import_batch WHERE id = $1 AND tipe = 'isu' FOR UPDATE",
    )
    .bind(batch_id)
    .fetch_optional(&mut *tx_init)
    .await?
    .ok_or_else(|| AppError::TidakDitemukan("Batch import tidak ditemukan".into()))?;

    let status: String = batch.get("status");
    let error_count: i32 = batch.get("error_count");

    if status != "READY_FOR_REVIEW" {
        return Err(AppError::Konflik(format!(
            "Batch tidak siap dikonfirmasi (status saat ini: {status})"
        )));
    }

    if req.mode_error == "batalkan_semua" && error_count > 0 {
        sqlx::query(
            "UPDATE public.import_batch SET status = 'CANCELLED', mode_error = $2, finished_at = now() WHERE id = $1",
        )
        .bind(batch_id)
        .bind(&req.mode_error)
        .execute(&mut *tx_init)
        .await?;
        tx_init.commit().await?;

        return Ok(HasilImportIsuDto {
            batch_id,
            status: "CANCELLED".into(),
            inserted_count: 0,
            updated_count: 0,
            skipped_count: error_count,
        });
    }

    sqlx::query(
        "UPDATE public.import_batch SET status = 'IMPORTING', mode_duplikat = $2, mode_error = $3 WHERE id = $1",
    )
    .bind(batch_id)
    .bind(&req.mode_duplikat)
    .bind(&req.mode_error)
    .execute(&mut *tx_init)
    .await?;
    tx_init.commit().await?;

    let mut updated_count = 0i32;
    if req.mode_duplikat == "timpa" {
        let mut tx_upd = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
        let upd = sqlx::query(
            r#"
            UPDATE public.isu i
            SET sub_kategori_id = s.sub_kategori_id,
                ringkasan = s.ringkasan,
                tokoh = s.tokoh,
                organisasi = s.organisasi,
                import_batch_id = $1
            FROM public.import_staging s
            WHERE s.batch_id = $1
              AND s.error_msg IS NULL
              AND s.is_duplicate = true
              AND i.deleted_at IS NULL
              AND i.row_hash = s.row_hash
            "#,
        )
        .bind(batch_id)
        .execute(&mut *tx_upd)
        .await?
        .rows_affected();
        updated_count = upd as i32;
        tx_upd.commit().await?;
    }

    // Insert bertahap per chunk 5.000 baris dari import_staging menggunakan keyset s.id
    let include_duplicates = req.mode_duplikat == "tetap_masukkan";
    let mut last_staging_id: i64 = 0;
    let mut total_inserted: i32 = 0;

    loop {
        let mut tx_chunk = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
        let next_max_id: Option<i64> = sqlx::query_scalar(
            r#"
            SELECT MAX(id) FROM (
                SELECT id
                FROM public.import_staging
                WHERE batch_id = $1
                  AND id > $2
                  AND error_msg IS NULL
                  AND ($3::BOOL = true OR is_duplicate = false)
                ORDER BY id ASC
                LIMIT $4
            ) sub
            "#,
        )
        .bind(batch_id)
        .bind(last_staging_id)
        .bind(include_duplicates)
        .bind(IMPORT_CHUNK_SIZE as i64)
        .fetch_one(&mut *tx_chunk)
        .await?;

        let Some(upper_id) = next_max_id else {
            tx_chunk.commit().await?;
            break;
        };

        let chunk_inserted = sqlx::query(
            r#"
            INSERT INTO public.isu (
                tanggal, wilayah_id, sub_kategori_id, isu_utama, ringkasan,
                tokoh, organisasi, sumber, tingkat_ancaman, import_batch_id, row_hash, created_by
            )
            SELECT
                s.tanggal, s.wilayah_id, s.sub_kategori_id, s.isu_utama, s.ringkasan,
                s.tokoh, s.organisasi, s.sumber, s.tingkat_ancaman, $1, s.row_hash, $2
            FROM public.import_staging s
            WHERE s.batch_id = $1
              AND s.id > $3
              AND s.id <= $4
              AND s.error_msg IS NULL
              AND ($5::BOOL = true OR s.is_duplicate = false)
            ORDER BY s.id ASC
            "#,
        )
        .bind(batch_id)
        .bind(user.id)
        .bind(last_staging_id)
        .bind(upper_id)
        .bind(include_duplicates)
        .execute(&mut *tx_chunk)
        .await?
        .rows_affected() as i32;

        total_inserted += chunk_inserted;
        last_staging_id = upper_id;

        sqlx::query("UPDATE public.import_batch SET inserted_count = $2 WHERE id = $1")
            .bind(batch_id)
            .bind(total_inserted)
            .execute(&mut *tx_chunk)
            .await?;

        tx_chunk.commit().await?;
    }

    let mut tx_fin = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
    let date_bounds = sqlx::query(
        "SELECT MIN(tanggal) AS min_tgl, MAX(tanggal) AS max_tgl FROM public.import_staging WHERE batch_id = $1 AND error_msg IS NULL",
    )
    .bind(batch_id)
    .fetch_one(&mut *tx_fin)
    .await?;
    let min_tgl: Option<NaiveDate> = date_bounds.get("min_tgl");
    let max_tgl: Option<NaiveDate> = date_bounds.get("max_tgl");

    let final_status = if error_count > 0 {
        "COMPLETED_WITH_ERRORS"
    } else {
        "COMPLETED"
    };

    sqlx::query(
        r#"
        UPDATE public.import_batch
        SET status = $2,
            inserted_count = $3,
            updated_count = $4,
            finished_at = now()
        WHERE id = $1
        "#,
    )
    .bind(batch_id)
    .bind(final_status)
    .bind(total_inserted)
    .bind(updated_count)
    .execute(&mut *tx_fin)
    .await?;

    catat_audit_akses(
        &mut tx_fin,
        user.id,
        "import_isu_konfirmasi",
        "import_batch",
        Some(&batch_id.to_string()),
        Some(json!({ "inserted": total_inserted, "updated": updated_count })),
    )
    .await?;

    tx_fin.commit().await?;

    if let (Some(dari), Some(sampai)) = (min_tgl, max_tgl) {
        refresh_agregasi_rentang(pool, Some(dari), Some(sampai)).await?;
    }

    Ok(HasilImportIsuDto {
        batch_id,
        status: final_status.into(),
        inserted_count: total_inserted,
        updated_count,
        skipped_count: error_count,
    })
}

pub async fn ekspor_error_report_xlsx(
    pool: &PgPool,
    user: &CurrentUser,
    batch_id: Uuid,
) -> AppResult<Vec<u8>> {
    let mut tx = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
    let rows = sqlx::query(
        r#"
        SELECT row_num, raw_row, error_msg
        FROM public.import_staging
        WHERE batch_id = $1 AND error_msg IS NOT NULL
        ORDER BY row_num ASC
        "#,
    )
    .bind(batch_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let baris: Vec<BarisErrorEkspor> = rows
        .into_iter()
        .map(|r| {
            let raw: serde_json::Value = r.get("raw_row");
            let get_str =
                |k: &str| raw.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            BarisErrorEkspor {
                row_num: r.get("row_num"),
                tanggal: get_str("tanggal"),
                kabupaten_kota: get_str("kabupaten_kota"),
                kategori: get_str("kategori"),
                sub_kategori: get_str("sub_kategori"),
                isu_utama: get_str("isu_utama"),
                ringkasan: get_str("ringkasan"),
                organisasi: get_str("organisasi"),
                tokoh: get_str("tokoh"),
                sumber: get_str("sumber"),
                alasan_error: r.get::<Option<String>, _>("error_msg").unwrap_or_default(),
            }
        })
        .collect();

    buat_laporan_error_xlsx(&baris)
}

pub async fn rollback_import_batch(
    pool: &PgPool,
    admin: &CurrentUser,
    batch_id: Uuid,
) -> AppResult<i64> {
    let mut tx = begin_rls_tx(pool, admin.id, admin.role.as_str()).await?;

    let date_bounds = sqlx::query(
        "SELECT MIN(tanggal) AS min_tgl, MAX(tanggal) AS max_tgl FROM public.isu WHERE import_batch_id = $1 AND deleted_at IS NULL",
    )
    .bind(batch_id)
    .fetch_one(&mut *tx)
    .await?;
    let min_tgl: Option<NaiveDate> = date_bounds.get("min_tgl");
    let max_tgl: Option<NaiveDate> = date_bounds.get("max_tgl");

    let affected = sqlx::query(
        "UPDATE public.isu SET deleted_at = now() WHERE import_batch_id = $1 AND deleted_at IS NULL",
    )
    .bind(batch_id)
    .execute(&mut *tx)
    .await?
    .rows_affected() as i64;

    sqlx::query(
        "UPDATE public.import_batch SET status = 'ROLLED_BACK', rolled_back_at = now(), rolled_back_by = $2 WHERE id = $1",
    )
    .bind(batch_id)
    .bind(admin.id)
    .execute(&mut *tx)
    .await?;

    catat_audit_akses(
        &mut tx,
        admin.id,
        "rollback_import",
        "import_batch",
        Some(&batch_id.to_string()),
        Some(json!({ "soft_deleted": affected })),
    )
    .await?;

    tx.commit().await?;

    if let (Some(dari), Some(sampai)) = (min_tgl, max_tgl) {
        refresh_agregasi_rentang(pool, Some(dari), Some(sampai)).await?;
    }

    Ok(affected)
}
