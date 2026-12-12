use crate::services::excel_kategori::normalisasi_spasi;

/// Definisi wilayah Kabupaten/Kota Jadetabek untuk seed awal.
#[derive(Debug, Clone)]
pub struct SeedWilayah {
    pub kode: &'static str,
    pub nama: &'static str,
    pub tipe: &'static str,
    pub lat: f64,
    pub lng: f64,
    pub aliases: &'static [&'static str],
}

/// Menormalkan teks alias wilayah/sub-kategori (lowercase, spasi tunggal, tanpa titik singkatan).
pub fn normalisasi_alias(input: &str) -> String {
    let cleaned = input.replace('.', " ");
    normalisasi_spasi(&cleaned).to_lowercase()
}

/// Daftar resmi 12 Kabupaten/Kota wilayah Jadetabek (DKI Jakarta, Depok, Tangerang, Bekasi —
/// tanpa Kota Bogor dan Kabupaten Bogor).
pub const WILAYAH_JADETABEK: &[SeedWilayah] = &[
    SeedWilayah {
        kode: "31.01",
        nama: "Kepulauan Seribu",
        tipe: "KAB_ADM",
        lat: -5.6122,
        lng: 106.5661,
        aliases: &[
            "kab kepulauan seribu",
            "kabupaten kepulauan seribu",
            "kab adm kepulauan seribu",
            "kabupaten administrasi kepulauan seribu",
            "kep seribu",
            "pulau seribu",
        ],
    },
    SeedWilayah {
        kode: "31.71",
        nama: "Jakarta Pusat",
        tipe: "KOTA_ADM",
        lat: -6.1865,
        lng: 106.8341,
        aliases: &[
            "kota jakarta pusat",
            "kota adm jakarta pusat",
            "kota administrasi jakarta pusat",
            "jakpus",
        ],
    },
    SeedWilayah {
        kode: "31.72",
        nama: "Jakarta Utara",
        tipe: "KOTA_ADM",
        lat: -6.1384,
        lng: 106.8640,
        aliases: &[
            "kota jakarta utara",
            "kota adm jakarta utara",
            "kota administrasi jakarta utara",
            "jakut",
        ],
    },
    SeedWilayah {
        kode: "31.73",
        nama: "Jakarta Barat",
        tipe: "KOTA_ADM",
        lat: -6.1674,
        lng: 106.7637,
        aliases: &[
            "kota jakarta barat",
            "kota adm jakarta barat",
            "kota administrasi jakarta barat",
            "jakbar",
        ],
    },
    SeedWilayah {
        kode: "31.74",
        nama: "Jakarta Selatan",
        tipe: "KOTA_ADM",
        lat: -6.2615,
        lng: 106.8106,
        aliases: &[
            "kota jakarta selatan",
            "kota adm jakarta selatan",
            "kota administrasi jakarta selatan",
            "jaksel",
        ],
    },
    SeedWilayah {
        kode: "31.75",
        nama: "Jakarta Timur",
        tipe: "KOTA_ADM",
        lat: -6.2250,
        lng: 106.9004,
        aliases: &[
            "kota jakarta timur",
            "kota adm jakarta timur",
            "kota administrasi jakarta timur",
            "jaktim",
        ],
    },
    SeedWilayah {
        kode: "32.75",
        nama: "Kota Bekasi",
        tipe: "KOTA",
        lat: -6.2383,
        lng: 106.9756,
        aliases: &["bekasi", "kotamadya bekasi"],
    },
    SeedWilayah {
        kode: "32.16",
        nama: "Kabupaten Bekasi",
        tipe: "KABUPATEN",
        lat: -6.2474,
        lng: 107.1485,
        aliases: &["kab bekasi", "cikarang"],
    },
    SeedWilayah {
        kode: "32.76",
        nama: "Kota Depok",
        tipe: "KOTA",
        lat: -6.4025,
        lng: 106.7942,
        aliases: &["depok"],
    },
    SeedWilayah {
        kode: "36.71",
        nama: "Kota Tangerang",
        tipe: "KOTA",
        lat: -6.1702,
        lng: 106.6403,
        aliases: &["tangerang"],
    },
    SeedWilayah {
        kode: "36.03",
        nama: "Kabupaten Tangerang",
        tipe: "KABUPATEN",
        lat: -6.2024,
        lng: 106.4847,
        aliases: &["kab tangerang", "tigaraksa"],
    },
    SeedWilayah {
        kode: "36.74",
        nama: "Kota Tangerang Selatan",
        tipe: "KOTA",
        lat: -6.2886,
        lng: 106.7179,
        aliases: &["tangerang selatan", "tangsel", "kota tangsel"],
    },
];
