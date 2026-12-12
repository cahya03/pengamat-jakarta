use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use validator::Validate;

/// Payload ringkas peringatan dini untuk siaran SSE real-time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeringatanSseEvent {
    pub id: i64,
    pub tanggal: NaiveDate,
    pub level: String,
    pub skor: i16,
    pub judul: String,
    pub wilayah: Option<String>,
    pub sub_kategori_kode: Option<String>,
}

/// DTO Peringatan Dini lengkap dengan nama wilayah & sub-kategori terbaru.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct PeringatanDto {
    pub id: i64,
    pub tanggal: NaiveDate,
    pub level: String,
    pub skor: i16,
    pub wilayah_id: Option<i32>,
    pub wilayah_nama: Option<String>,
    pub sub_kategori_id: Option<i32>,
    pub sub_kategori_kode: Option<String>,
    pub sub_kategori_nama: Option<String>,
    pub aturan_id: Option<i32>,
    pub aturan_nama: Option<String>,
    pub judul: String,
    pub penjelasan: String,
    pub isu_nos: Vec<i64>,
    pub status: String,
    pub catatan_tindak_lanjut: Option<String>,
    pub ditangani_oleh: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct FilterPeringatanQuery {
    pub level: Option<String>,
    pub status: Option<String>,
    pub wilayah_id: Option<i32>,
    pub dari: Option<NaiveDate>,
    pub sampai: Option<NaiveDate>,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct TindakLanjutPeringatanReq {
    pub status: String,
    pub catatan_tindak_lanjut: Option<String>,
}

/// DTO Aturan Peringatan Dini yang dikelola admin dari UI.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct AturanPeringatanDto {
    pub id: i32,
    pub nama: String,
    pub jenis: String,
    pub sub_kategori_ids: Vec<i32>,
    pub z_waspada: f64,
    pub z_siaga: f64,
    pub z_awas: f64,
    pub min_wilayah: i32,
    pub jendela_jam: i32,
    pub min_kemunculan_tokoh: i32,
    pub bobot_tambahan: i16,
    pub aktif: bool,
    pub perlu_ditinjau: bool,
    pub catatan_tinjauan: Option<String>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct SimpanAturanPeringatanReq {
    #[validate(length(min = 3, max = 150, message = "Nama aturan wajib 3-150 karakter"))]
    pub nama: String,
    pub jenis: String,
    #[serde(default)]
    pub sub_kategori_ids: Vec<i32>,
    pub z_waspada: f64,
    pub z_siaga: f64,
    pub z_awas: f64,
    pub min_wilayah: i32,
    pub jendela_jam: i32,
    pub min_kemunculan_tokoh: i32,
    #[serde(default)]
    pub bobot_tambahan: i16,
    #[serde(default = "default_true")]
    pub aktif: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct JalankanEarlyWarningReq {
    pub tanggal: Option<NaiveDate>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HasilEvaluasiEarlyWarning {
    pub tanggal_evaluasi: NaiveDate,
    pub aturan_dievaluasi: usize,
    pub aturan_perlu_ditinjau: usize,
    pub peringatan_baru_atau_diperbarui: usize,
    pub daftar_event: Vec<PeringatanSseEvent>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkorRisikoItemDto {
    pub wilayah_id: i32,
    pub wilayah_nama: String,
    pub sub_kategori_id: i32,
    pub sub_kategori_kode: String,
    pub sub_kategori_nama: String,
    pub volume_hari_ini: i64,
    pub rata_28_hari: f64,
    pub z_score: f64,
    pub skor: i16,
    pub level: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RingkasanEksekutifHarianDto {
    pub tanggal: NaiveDate,
    pub total_isu_hari_ini: i64,
    pub total_isu_7_hari: i64,
    pub peringatan_aktif_awas: i64,
    pub peringatan_aktif_siaga: i64,
    pub peringatan_aktif_waspada: i64,
    pub daftar_peringatan_utama: Vec<PeringatanDto>,
    pub top_wilayah: Vec<(String, i64)>,
    pub top_sub_kategori: Vec<(String, String, i64)>,
}
