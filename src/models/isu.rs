use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use validator::Validate;

/// Representasi baris dari view `v_isu` (selalu mencerminkan nama kategori/wilayah terbaru).
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct IsuViewDto {
    pub no: i64,
    pub tanggal: NaiveDate,
    pub kabupaten_kota: String,
    pub kategori_kode: String,
    pub kategori: String,
    pub sub_kategori_kode: String,
    pub topik: String,
    pub sub_kategori: String,
    pub isu_utama: String,
    pub ringkasan: Option<String>,
    pub tokoh: Vec<String>,
    pub organisasi: Vec<String>,
    pub sumber: Option<String>,
    pub tingkat_ancaman: Option<i16>,
    pub waktu_kejadian: Option<String>,
    pub lokasi_detail: Option<String>,
    pub jumlah_peserta: Option<i32>,
    pub wilayah_id: i32,
    pub kategori_id: i32,
    pub sub_kategori_id: i32,
    pub import_batch_id: Option<Uuid>,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct BuatIsuReq {
    pub tanggal: NaiveDate,
    pub wilayah_id: i32,
    pub sub_kategori_id: i32,
    #[validate(length(min = 3, max = 1000, message = "Isu utama wajib 3-1000 karakter"))]
    pub isu_utama: String,
    pub ringkasan: Option<String>,
    #[serde(default)]
    pub tokoh: Vec<String>,
    #[serde(default)]
    pub organisasi: Vec<String>,
    pub sumber: Option<String>,
    #[validate(range(min = 1, max = 4, message = "Tingkat ancaman harus 1-4"))]
    pub tingkat_ancaman: Option<i16>,
    #[serde(default)]
    pub waktu_kejadian: Option<String>,
    #[serde(default)]
    pub lokasi_detail: Option<String>,
    #[serde(default)]
    #[validate(range(min = 0, max = 10_000_000, message = "Jumlah peserta tidak valid"))]
    pub jumlah_peserta: Option<i32>,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct UbahIsuReq {
    pub tanggal: NaiveDate,
    pub wilayah_id: i32,
    pub sub_kategori_id: i32,
    #[validate(length(min = 3, max = 1000, message = "Isu utama wajib 3-1000 karakter"))]
    pub isu_utama: String,
    pub ringkasan: Option<String>,
    #[serde(default)]
    pub tokoh: Vec<String>,
    #[serde(default)]
    pub organisasi: Vec<String>,
    pub sumber: Option<String>,
    #[validate(range(min = 1, max = 4, message = "Tingkat ancaman harus 1-4"))]
    pub tingkat_ancaman: Option<i16>,
    #[serde(default)]
    pub waktu_kejadian: Option<String>,
    #[serde(default)]
    pub lokasi_detail: Option<String>,
    #[serde(default)]
    #[validate(range(min = 0, max = 10_000_000, message = "Jumlah peserta tidak valid"))]
    pub jumlah_peserta: Option<i32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SimpanBatchIsuReq {
    pub items: Vec<BuatIsuReq>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct FilterIsuQuery {
    pub dari: Option<NaiveDate>,
    pub sampai: Option<NaiveDate>,
    pub wilayah_id: Option<i32>,
    pub kategori_id: Option<i32>,
    pub topik: Option<String>,
    pub sub_kategori_id: Option<i32>,
    pub tokoh: Option<String>,
    pub organisasi: Option<String>,
    pub q: Option<String>,
    pub cursor_tanggal: Option<NaiveDate>,
    pub cursor_no: Option<i64>,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct IsuListResp {
    pub items: Vec<IsuViewDto>,
    pub next_cursor_tanggal: Option<NaiveDate>,
    pub next_cursor_no: Option<i64>,
    pub has_more: bool,
}
