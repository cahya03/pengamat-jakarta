use crate::error::{AppError, AppResult};
use calamine::{open_workbook_auto_from_rs, Data, Reader};
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::Path;

/// Data satu kategori utama hasil parsing Excel.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ParsedKategori {
    pub kode: String,
    pub nama: String,
    pub urutan: i32,
}

/// Data satu baris Sub Topik (beserta Topik & Bidang induknya) hasil parsing Excel.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ParsedSubKategori {
    pub kategori_kode: String,
    pub topik: String,
    pub kode: String,
    pub nama: String,
    pub ruang_lingkup: String,
    pub urutan: i32,
}

/// Hasil parsing berkas `KATEGORI.xlsx`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ParsedKategoriWorkbook {
    pub kategori: Vec<ParsedKategori>,
    pub sub_kategori: Vec<ParsedSubKategori>,
}

/// Menormalkan teks: trim dan gabungkan spasi berlebih menjadi satu spasi, serta buang karakter kontrol.
pub fn normalisasi_spasi(input: &str) -> String {
    let cleaned: String = input
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Mencegah CSV/Excel formula injection saat ekspor teks.
pub fn amankan_teks_sel_ekspor(input: &str) -> String {
    let trimmed = input.trim_start();
    if trimmed.starts_with('=')
        || trimmed.starts_with('+')
        || trimmed.starts_with('-')
        || trimmed.starts_with('@')
    {
        format!("'{}", input)
    } else {
        input.to_string()
    }
}

/// Memeriksa magic bytes dan menolak berkas bermakro (`.xlsm` / `vbaProject.bin`).
pub fn validasi_berkas_excel_aman(
    nama_file: &str,
    bytes: &[u8],
    max_bytes: usize,
) -> AppResult<()> {
    if bytes.is_empty() {
        return Err(AppError::Validasi("Berkas unggahan kosong".into()));
    }
    if bytes.len() > max_bytes {
        return Err(AppError::Validasi(format!(
            "Ukuran berkas melebihi batas maksimum {} MB",
            max_bytes / (1024 * 1024)
        )));
    }

    let lower_name = nama_file.to_lowercase();
    if lower_name.ends_with(".xlsm") {
        return Err(AppError::Validasi(
            "Berkas bermakro (.xlsm) ditolak demi keamanan".into(),
        ));
    }

    let is_zip_xlsx = bytes.starts_with(&[0x50, 0x4B, 0x03, 0x04]);
    let is_ole_xls = bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    if !is_zip_xlsx && !is_ole_xls {
        return Err(AppError::Validasi(
            "Magic bytes berkas tidak sesuai format Excel (.xlsx/.xls) yang sah".into(),
        ));
    }

    if is_zip_xlsx && bytes.windows(14).any(|w| w == b"vbaProject.bin") {
        return Err(AppError::Validasi(
            "Berkas Excel mengandung proyek makro VBA dan ditolak demi keamanan".into(),
        ));
    }

    Ok(())
}

fn cell_to_string(cell: Option<&Data>) -> String {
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
        _ => String::new(),
    }
}

fn normalisasi_header(h: &str) -> String {
    normalisasi_spasi(h).to_uppercase().replace(' ', "_")
}

/// Membaca berkas kategori Excel dari path di disk.
pub fn parse_kategori_xlsx(path: &Path) -> AppResult<ParsedKategoriWorkbook> {
    if !path.exists() {
        return Err(AppError::Excel(format!(
            "Berkas kategori tidak ditemukan: {}",
            path.display()
        )));
    }
    let bytes = std::fs::read(path)?;
    parse_kategori_xlsx_bytes(&bytes)
}

/// Membaca berkas kategori Excel dari buffer bytes di memori dengan forward-fill sel merge.
pub fn parse_kategori_xlsx_bytes(bytes: &[u8]) -> AppResult<ParsedKategoriWorkbook> {
    let cursor = Cursor::new(bytes);
    let mut workbook = open_workbook_auto_from_rs(cursor)
        .map_err(|e| AppError::Excel(format!("Gagal membuka berkas Excel kategori: {e}")))?;

    let sheet_names = workbook.sheet_names().to_vec();
    let target_sheet = sheet_names
        .iter()
        .find(|n| n.trim().eq_ignore_ascii_case("KATEGORI"))
        .or_else(|| sheet_names.first())
        .cloned()
        .ok_or_else(|| AppError::Excel("Berkas Excel tidak memiliki sheet".into()))?;

    let range = workbook
        .worksheet_range(&target_sheet)
        .map_err(|e| AppError::Excel(format!("Gagal membaca sheet '{target_sheet}': {e}")))?;

    let mut rows_iter = range.rows().enumerate();
    let mut header_map: Option<HashMap<String, usize>> = None;

    for (_idx, row) in &mut rows_iter {
        let mut map = HashMap::new();
        for (col_idx, cell) in row.iter().enumerate() {
            let key = normalisasi_header(&cell_to_string(Some(cell)));
            if !key.is_empty() {
                map.insert(key, col_idx);
            }
        }
        let has_bidang = (map.contains_key("ID_BIDANG") || map.contains_key("ID_KATEGORI"))
            && (map.contains_key("BIDANG") || map.contains_key("KATEGORI"));
        let has_sub = (map.contains_key("ID_SUB_TOPIK")
            || map.contains_key("KODE_SUB_TOPIK")
            || map.contains_key("ID_SUB_KATEGORI"))
            && (map.contains_key("SUB_TOPIK") || map.contains_key("SUB_KATEGORI"));
        if has_bidang && has_sub {
            header_map = Some(map);
            break;
        }
    }

    let cols = header_map.ok_or_else(|| {
        AppError::Excel(
            "Header wajib (ID_BIDANG, BIDANG, TOPIK, ID_SUB_TOPIK, SUB_TOPIK) tidak ditemukan"
                .into(),
        )
    })?;

    let idx_id_kat = cols
        .get("ID_BIDANG")
        .or_else(|| cols.get("ID_KATEGORI"))
        .copied()
        .unwrap();
    let idx_kat = cols
        .get("BIDANG")
        .or_else(|| cols.get("KATEGORI"))
        .copied()
        .unwrap();
    let idx_id_sub = cols
        .get("ID_SUB_TOPIK")
        .or_else(|| cols.get("KODE_SUB_TOPIK"))
        .or_else(|| cols.get("ID_SUB_KATEGORI"))
        .copied()
        .unwrap();
    let has_sub_topik_col = cols.contains_key("SUB_TOPIK");
    let idx_topik = if has_sub_topik_col {
        cols.get("TOPIK").or_else(|| cols.get("SUB_KATEGORI")).copied()
    } else {
        cols.get("TOPIK").copied()
    };
    let idx_sub = cols
        .get("SUB_TOPIK")
        .or_else(|| cols.get("SUB_KATEGORI"))
        .copied()
        .unwrap();
    let idx_ruang = cols
        .get("CONTOH_ORGANISASI")
        .or_else(|| cols.get("RUANG_LINGKUP"))
        .copied();

    let mut last_kat_kode = String::new();
    let mut last_kat_nama = String::new();
    let mut last_topik = String::new();

    let mut kategori_list: Vec<ParsedKategori> = Vec::new();
    let mut kategori_seen: HashMap<String, String> = HashMap::new();
    let mut sub_kategori_list: Vec<ParsedSubKategori> = Vec::new();
    let mut sub_kode_seen: HashSet<String> = HashSet::new();
    let mut sub_urutan_per_kat: HashMap<String, i32> = HashMap::new();

    for (row_idx, row) in rows_iter {
        let row_num = row_idx + 1;

        let raw_kat_kode = cell_to_string(row.get(idx_id_kat));
        let raw_kat_nama = cell_to_string(row.get(idx_kat));
        let raw_topik = idx_topik
            .map(|i| cell_to_string(row.get(i)))
            .unwrap_or_default();
        let sub_kode = cell_to_string(row.get(idx_id_sub)).to_uppercase();
        let sub_nama = cell_to_string(row.get(idx_sub));
        let ruang_lingkup = idx_ruang
            .map(|i| cell_to_string(row.get(i)))
            .unwrap_or_default();

        if raw_kat_kode.is_empty()
            && raw_kat_nama.is_empty()
            && raw_topik.is_empty()
            && sub_kode.is_empty()
            && sub_nama.is_empty()
        {
            continue;
        }

        if !raw_kat_kode.is_empty() {
            let next_kat = raw_kat_kode.to_uppercase();
            if next_kat != last_kat_kode {
                last_topik.clear();
            }
            last_kat_kode = next_kat;
        }
        if !raw_kat_nama.is_empty() {
            last_kat_nama = raw_kat_nama;
        }
        if !raw_topik.is_empty() {
            last_topik = raw_topik;
        }

        if last_kat_kode.is_empty() || last_kat_nama.is_empty() {
            return Err(AppError::Validasi(format!(
                "Baris {row_num}: ID_BIDANG atau BIDANG kosong dan tidak bisa di-forward-fill"
            )));
        }
        if sub_kode.is_empty() || sub_nama.is_empty() {
            return Err(AppError::Validasi(format!(
                "Baris {row_num}: ID_SUB_TOPIK dan SUB_TOPIK tidak boleh kosong"
            )));
        }

        let topik_final = if !last_topik.is_empty() {
            last_topik.clone()
        } else {
            sub_nama.clone()
        };

        if !sub_kode_seen.insert(sub_kode.clone()) {
            return Err(AppError::Validasi(format!(
                "Baris {row_num}: kode sub-topik ganda '{sub_kode}'"
            )));
        }

        if let Some(existing_nama) = kategori_seen.get(&last_kat_kode) {
            if !existing_nama.eq_ignore_ascii_case(&last_kat_nama) {
                return Err(AppError::Validasi(format!(
                    "Baris {row_num}: kode bidang '{last_kat_kode}' memiliki nama berbeda ('{existing_nama}' vs '{last_kat_nama}')"
                )));
            }
        } else {
            let urutan_kat = (kategori_list.len() as i32) + 1;
            kategori_seen.insert(last_kat_kode.clone(), last_kat_nama.clone());
            kategori_list.push(ParsedKategori {
                kode: last_kat_kode.clone(),
                nama: last_kat_nama.clone(),
                urutan: urutan_kat,
            });
        }

        let urutan_sub = sub_urutan_per_kat
            .entry(last_kat_kode.clone())
            .and_modify(|u| *u += 1)
            .or_insert(1);

        sub_kategori_list.push(ParsedSubKategori {
            kategori_kode: last_kat_kode.clone(),
            topik: topik_final,
            kode: sub_kode,
            nama: sub_nama,
            ruang_lingkup,
            urutan: *urutan_sub,
        });
    }

    if kategori_list.is_empty() || sub_kategori_list.is_empty() {
        return Err(AppError::Validasi(
            "Berkas kategori tidak menghasilkan data kategori/sub-kategori".into(),
        ));
    }

    Ok(ParsedKategoriWorkbook {
        kategori: kategori_list,
        sub_kategori: sub_kategori_list,
    })
}
