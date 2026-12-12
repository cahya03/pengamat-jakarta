use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;
use validator::Validate;

/// DTO Kategori beserta daftar sub-kategorinya untuk tampilan pohon admin.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KategoriTreeDto {
    pub id: i32,
    pub kode: String,
    pub nama: String,
    pub urutan: i32,
    pub aktif: bool,
    pub total_isu: i64,
    pub sub_kategori: Vec<SubKategoriDto>,
}

/// DTO Topik & Sub Topik lengkap dengan bobot peringatan, prioritas, dan jumlah pemakaian isu.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct SubKategoriDto {
    pub id: i32,
    pub kategori_id: i32,
    pub kode: String,
    pub topik: String,
    pub nama: String,
    pub ruang_lingkup: String,
    pub urutan: i32,
    pub bobot_peringatan: i16,
    pub prioritas: bool,
    pub aktif: bool,
    pub jumlah_isu: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct KategoriRow {
    pub id: i32,
    pub kode: String,
    pub nama: String,
    pub urutan: i32,
    pub aktif: bool,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct BuatKategoriReq {
    #[validate(length(min = 1, max = 20, message = "Kode kategori wajib 1-20 karakter"))]
    pub kode: String,
    #[validate(length(min = 1, max = 150, message = "Nama kategori wajib 1-150 karakter"))]
    pub nama: String,
    pub urutan: Option<i32>,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct UbahKategoriReq {
    #[validate(length(min = 1, max = 20, message = "Kode kategori wajib 1-20 karakter"))]
    pub kode: String,
    #[validate(length(min = 1, max = 150, message = "Nama kategori wajib 1-150 karakter"))]
    pub nama: String,
    pub urutan: i32,
    pub aktif: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UrutanKategoriReq {
    pub kategori_ids: Vec<i32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UrutanSubKategoriReq {
    pub kategori_id: i32,
    pub sub_kategori_ids: Vec<i32>,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct BuatSubKategoriReq {
    pub kategori_id: i32,
    #[validate(length(min = 1, max = 20, message = "Kode sub-topik wajib 1-20 karakter"))]
    pub kode: String,
    #[serde(default)]
    pub topik: String,
    #[validate(length(min = 1, max = 200, message = "Nama sub-topik wajib 1-200 karakter"))]
    pub nama: String,
    #[serde(default)]
    pub ruang_lingkup: String,
    pub urutan: Option<i32>,
    #[validate(range(min = 1, max = 10, message = "Bobot peringatan harus 1-10"))]
    pub bobot_peringatan: Option<i16>,
    #[serde(default)]
    pub prioritas: bool,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct UbahSubKategoriReq {
    #[validate(length(min = 1, max = 20, message = "Kode sub-topik wajib 1-20 karakter"))]
    pub kode: String,
    #[serde(default)]
    pub topik: String,
    #[validate(length(min = 1, max = 200, message = "Nama sub-topik wajib 1-200 karakter"))]
    pub nama: String,
    #[serde(default)]
    pub ruang_lingkup: String,
    pub urutan: i32,
    #[validate(range(min = 1, max = 10, message = "Bobot peringatan harus 1-10"))]
    pub bobot_peringatan: i16,
    pub prioritas: bool,
    pub aktif: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PindahSubKategoriReq {
    pub tujuan_kategori_id: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MergeSubKategoriReq {
    pub tujuan_sub_kategori_id: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct EstimasiMergeDto {
    pub sumber_id: i32,
    pub sumber_kode: String,
    pub sumber_nama: String,
    pub tujuan_id: i32,
    pub tujuan_kode: String,
    pub tujuan_nama: String,
    pub estimasi_baris_isu: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct HasilMergeDto {
    pub job_id: Uuid,
    pub sumber_id: i32,
    pub tujuan_id: i32,
    pub total_dipindahkan: i64,
    pub sumber_dinonaktifkan: bool,
}

/// DTO Wilayah Kabupaten/Kota beserta daftar aliasnya.
#[derive(Debug, Clone, Serialize)]
pub struct WilayahDto {
    pub id: i32,
    pub kode: String,
    pub nama: String,
    pub tipe: String,
    pub lat: f64,
    pub lng: f64,
    pub aktif: bool,
    pub jumlah_isu: i64,
    pub aliases: Vec<WilayahAliasDto>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct WilayahAliasDto {
    pub id: i32,
    pub wilayah_id: i32,
    pub alias: String,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct TambahAliasWilayahReq {
    #[validate(length(min = 2, max = 120, message = "Alias wilayah minimal 2 karakter"))]
    pub alias: String,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct PerubahanLogDto {
    pub id: i64,
    pub entitas: String,
    pub entitas_id: i32,
    pub aksi: String,
    pub data_lama: Option<Value>,
    pub data_baru: Option<Value>,
    pub oleh: Option<Uuid>,
    pub waktu: chrono::DateTime<chrono::Utc>,
}
