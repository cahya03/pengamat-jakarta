use crate::error::{AppError, AppResult};
use crate::services::excel_kategori::parse_kategori_xlsx;
use crate::services::wilayah_seed::{normalisasi_alias, WILAYAH_JADETABEK};
use sqlx::{PgPool, Row};
use std::collections::HashMap;
use std::path::Path;
use tracing::info;

/// Sub-topik awal yang bertanda prioritas = true (atensi tinggi Satgas).
const PRIORITAS_AWAL: &[&str] = &[
    "ID01", "ID02", "ID03", "PL11", "SB04", "SB07", "SB08", "SB14", "SB16", "HK01", "HK07", "HK08",
    "HK09",
];

/// Definisi baku 5 Bidang -> Topik -> 61 Sub Topik IPOLEKSOSBUD HANKAM Satgas.
/// Tuple: `(id_bidang, bidang, &[(id_sub_topik, topik, sub_topik, contoh_organisasi)])`.
pub const TAKSONOMI_SATGAS_DEFAULT: &[(&str, &str, &[(&str, &str, &str, &str)])] = &[
    (
        "ID",
        "IDEOLOGI",
        &[
            ("ID01", "RAKA", "Pok Idpol", "FPI, GNPF Ulama, Persada 212, HTI, FUI, API, DSKS"),
            ("ID02", "RAKA", "Pok Teror", "JAD, JAS, JAT, NII, MMI"),
            ("ID03", "RAKI", "Pok eks PKI", "YPKP 65, Sekber 65"),
            ("ID04", "RAKI", "Soskom", "PRD, LMND"),
            ("ID05", "RALA", "LSM / NGO", "YLBHI, Walhi, LBH, ICW, Celios, Elsam, Lokataru"),
            ("ID06", "RALA", "Pegiat HAM", "Kontras, Imparsial, KASUM, Amnesty, Komnas HAM, SETARA Institute, Yayasan Bung Hatta, Komunitas Pegiat HAM"),
            ("ID07", "RALA", "Koalisi Masyarakat Sipil", "Koalisi Masyarakat Sipil, Aliansi Ekstra-Parlementer"),
        ],
    ),
    (
        "PL",
        "POLITIK",
        &[
            ("PL01", "ORPOL", "Giat Parpol", ""),
            ("PL02", "ORPOL", "Sengketa/dualisme pimpinan parpol", ""),
            ("PL03", "ORPOL", "Manuver parpol terhadap pemerintahan", ""),
            ("PL04", "ORMAS/LSM", "Data Ormas/LSM/NGO", ""),
            ("PL05", "ORMAS/LSM", "Manuver Ormas terhadap pemerintah", ""),
            ("PL06", "ORMAS/LSM", "Sengketa Ormas/LSM", ""),
            ("PL07", "PEMERINTAHAN", "Legislatif", ""),
            ("PL08", "PEMERINTAHAN", "Eksekutif", ""),
            ("PL09", "PEMERINTAHAN", "Yudikatif", ""),
            ("PL10", "PEMERINTAHAN", "Kebijakan pemerintah terhadap masyarakat", ""),
            ("PL11", "PEMERINTAHAN", "Pemilu & Pilkada", ""),
            ("PL12", "PEMERINTAHAN", "Manuver politik", ""),
        ],
    ),
    (
        "EK",
        "EKONOMI",
        &[
            ("EK01", "MAKRO", "Terkait APBN", ""),
            ("EK02", "MAKRO", "Utang pemerintah", ""),
            ("EK03", "MAKRO", "Cadangan devisa", ""),
            ("EK04", "MAKRO", "Perdagangan nasional/Neraca Perdagangan", ""),
            ("EK05", "MAKRO", "Nilai rupiah", ""),
            ("EK06", "MAKRO", "Inflasi", ""),
            ("EK07", "MAKRO", "Harga minyak dunia", ""),
            ("EK08", "MAKRO", "IHSG", ""),
            ("EK09", "MIKRO", "Industri", ""),
            ("EK10", "MIKRO", "Peternakan", ""),
            ("EK11", "MIKRO", "Koperasi", ""),
            ("EK12", "MIKRO", "UMKM", ""),
            ("EK13", "MIKRO", "Ritel", ""),
            ("EK14", "MIKRO", "Waralaba/Franchise", ""),
            ("EK15", "MIKRO", "Pasar tradisional", ""),
            ("EK16", "MIKRO", "Investasi ilegal dan pinjaman online ilegal", ""),
        ],
    ),
    (
        "SB",
        "SOSBUD",
        &[
            ("SB01", "SDM", "Ketenagakerjaan", ""),
            ("SB02", "SDM", "PMI", ""),
            ("SB03", "SDM", "TKA", ""),
            ("SB04", "SDM", "Bencana alam", ""),
            ("SB05", "SDM", "Transportasi", ""),
            ("SB06", "SDM", "Lahan/Tambang", ""),
            ("SB07", "SDM", "Bentrok", ""),
            ("SB08", "SDM", "Unjuk rasa", ""),
            ("SB09", "SDM", "Media Massa", ""),
            ("SB10", "SDM", "Pendidikan", ""),
            ("SB11", "HUKUM", "Narkoba", ""),
            ("SB12", "HUKUM", "Korupsi", ""),
            ("SB13", "HUKUM", "Hukum", ""),
            ("SB14", "SARA", "Bentrok antar suku, agama, ras, golongan, kelompok", ""),
            ("SB15", "SARA", "Pendirian Rumah Ibadah", ""),
            ("SB16", "SARA", "Penistaan Agama", ""),
        ],
    ),
    (
        "HK",
        "HANKAM",
        &[
            ("HK01", "SEPARATIS PAPUA (KEB)", "Front Bersenjata", "KEB, KKB, OPM, TPNPB"),
            ("HK02", "SEPARATIS PAPUA (KEB)", "Front Politik", "KEB, KKB, OPM, TPNPB"),
            ("HK03", "SEPARATIS PAPUA (KEB)", "Front Clandestine", "KEB, KKB, OPM, TPNPB"),
            ("HK04", "SEPARATIS ACEH (GAM)", "Giat eks GAM", "GAM, KPA"),
            ("HK05", "SEPARATIS ACEH (GAM)", "Parpol simpatisan eks GAM", "GAM, KPA"),
            ("HK06", "SEPARATIS MALUKU", "Giat simpatisan RMS/FKM", "RMS, FKM"),
            ("HK07", "HANKAM UMUM", "Terorisme", ""),
            ("HK08", "HANKAM UMUM", "Senpi dan Muhandak", ""),
            ("HK09", "HANKAM UMUM", "Permasalahan TNI-Polri", ""),
            ("HK10", "HANKAM UMUM", "Permasalahan Hankam lainnya", ""),
        ],
    ),
];

/// Menulis berkas `KATEGORI.xlsx` baku (Bidang & Topik ter-merge) ke path tujuan.
pub fn tulis_seed_kategori_xlsx_default(path: &Path) -> AppResult<()> {
    use rust_xlsxwriter::{Format, Workbook};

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

    for (kat_kode, kat_nama, subs) in TAKSONOMI_SATGAS_DEFAULT {
        let start_row = row_idx;
        let end_row = row_idx + (subs.len() as u32) - 1;

        let mut topik_start = row_idx;
        let mut current_topik = subs[0].1;

        for (idx, (sub_kode, topik, sub_topik, contoh_org)) in subs.iter().enumerate() {
            ws.write_number(row_idx, 0, no_urut as f64)
                .map_err(|e| AppError::Excel(e.to_string()))?;
            if idx == 0 {
                ws.write_string(row_idx, 1, *kat_kode)
                    .map_err(|e| AppError::Excel(e.to_string()))?;
                ws.write_string(row_idx, 2, *kat_nama)
                    .map_err(|e| AppError::Excel(e.to_string()))?;
            }
            if idx == 0 || *topik != current_topik {
                if idx > 0 && (row_idx - 1) > topik_start {
                    ws.merge_range(topik_start, 3, row_idx - 1, 3, current_topik, &fmt)
                        .map_err(|e| AppError::Excel(e.to_string()))?;
                }
                current_topik = *topik;
                topik_start = row_idx;
                ws.write_string(row_idx, 3, *topik)
                    .map_err(|e| AppError::Excel(e.to_string()))?;
            }
            ws.write_string(row_idx, 4, *sub_kode)
                .map_err(|e| AppError::Excel(e.to_string()))?;
            ws.write_string(row_idx, 5, *sub_topik)
                .map_err(|e| AppError::Excel(e.to_string()))?;
            ws.write_string(row_idx, 6, *contoh_org)
                .map_err(|e| AppError::Excel(e.to_string()))?;

            row_idx += 1;
            no_urut += 1;
        }

        if end_row > topik_start {
            ws.merge_range(topik_start, 3, end_row, 3, current_topik, &fmt)
                .map_err(|e| AppError::Excel(e.to_string()))?;
        }
        if end_row > start_row {
            ws.merge_range(start_row, 1, end_row, 1, *kat_kode, &fmt)
                .map_err(|e| AppError::Excel(e.to_string()))?;
            ws.merge_range(start_row, 2, end_row, 2, *kat_nama, &fmt)
                .map_err(|e| AppError::Excel(e.to_string()))?;
        }
    }

    ws.autofit();
    wb.save(path)
        .map_err(|e| AppError::Excel(format!("Gagal menyimpan berkas Excel kategori: {e}")))?;
    Ok(())
}

/// Ringkasan hasil proses seeding database.
#[derive(Debug, Clone)]
pub struct SeedSummary {
    pub jumlah_kategori: i64,
    pub jumlah_sub_kategori: i64,
    pub jumlah_wilayah: i64,
    pub jumlah_alias_wilayah: i64,
}

/// Menjalankan seed referensi dari `seed/KATEGORI.xlsx` dan daftar 12 wilayah Jadetabek.
/// Proses bersifat idempoten: aman dijalankan berulang tanpa menimpa edit admin yang sudah ada.
pub async fn jalankan_seed(pool: &PgPool, kategori_xlsx_path: &Path) -> AppResult<SeedSummary> {
    let parsed = parse_kategori_xlsx(kategori_xlsx_path)?;

    if parsed.kategori.len() != 5 || parsed.sub_kategori.len() != 61 {
        return Err(AppError::Validasi(format!(
            "Seed KATEGORI.xlsx harus berisi tepat 5 bidang dan 61 sub-topik, terbaca {} bidang dan {} sub-topik",
            parsed.kategori.len(),
            parsed.sub_kategori.len()
        )));
    }

    let mut tx = pool.begin().await?;

    // 1. Bulk upsert ref_kategori
    let kat_kodes: Vec<&str> = parsed.kategori.iter().map(|k| k.kode.as_str()).collect();
    let kat_namas: Vec<&str> = parsed.kategori.iter().map(|k| k.nama.as_str()).collect();
    let kat_urutans: Vec<i32> = parsed.kategori.iter().map(|k| k.urutan).collect();

    let kat_rows = sqlx::query(
        r#"
        INSERT INTO public.ref_kategori (kode, nama, urutan)
        SELECT u.kode, u.nama, u.urutan
        FROM UNNEST($1::TEXT[], $2::TEXT[], $3::INT[]) AS u(kode, nama, urutan)
        ON CONFLICT (kode) DO UPDATE SET kode = EXCLUDED.kode
        RETURNING id, kode
        "#,
    )
    .bind(&kat_kodes)
    .bind(&kat_namas)
    .bind(&kat_urutans)
    .fetch_all(&mut *tx)
    .await?;

    let mut kat_ids: HashMap<String, i32> = HashMap::with_capacity(kat_rows.len());
    for r in kat_rows {
        kat_ids.insert(r.get::<String, _>("kode"), r.get::<i32, _>("id"));
    }

    // 2. Bulk insert ref_sub_kategori
    let mut sub_kat_ids: Vec<i32> = Vec::with_capacity(parsed.sub_kategori.len());
    let mut sub_kodes: Vec<&str> = Vec::with_capacity(parsed.sub_kategori.len());
    let mut sub_topiks: Vec<&str> = Vec::with_capacity(parsed.sub_kategori.len());
    let mut sub_namas: Vec<&str> = Vec::with_capacity(parsed.sub_kategori.len());
    let mut sub_ruangs: Vec<&str> = Vec::with_capacity(parsed.sub_kategori.len());
    let mut sub_urutans: Vec<i32> = Vec::with_capacity(parsed.sub_kategori.len());
    let mut sub_bobots: Vec<i16> = Vec::with_capacity(parsed.sub_kategori.len());
    let mut sub_prioritas: Vec<bool> = Vec::with_capacity(parsed.sub_kategori.len());

    for sub in &parsed.sub_kategori {
        let kat_id = kat_ids.get(&sub.kategori_kode).copied().ok_or_else(|| {
            AppError::Validasi(format!(
                "Kategori induk '{}' untuk sub-kategori '{}' tidak ditemukan",
                sub.kategori_kode, sub.kode
            ))
        })?;
        let is_prioritas = PRIORITAS_AWAL.contains(&sub.kode.as_str());
        let bobot: i16 = if is_prioritas { 3 } else { 1 };

        sub_kat_ids.push(kat_id);
        sub_kodes.push(sub.kode.as_str());
        sub_topiks.push(sub.topik.as_str());
        sub_namas.push(sub.nama.as_str());
        sub_ruangs.push(sub.ruang_lingkup.as_str());
        sub_urutans.push(sub.urutan);
        sub_bobots.push(bobot);
        sub_prioritas.push(is_prioritas);
    }

    sqlx::query(
        r#"
        INSERT INTO public.ref_sub_kategori (
            kategori_id, kode, topik, nama, ruang_lingkup, urutan, bobot_peringatan, prioritas
        )
        SELECT u.kat_id, u.kode, u.topik, u.nama, u.ruang_lingkup, u.urutan, u.bobot, u.prioritas
        FROM UNNEST(
            $1::INT[], $2::TEXT[], $3::TEXT[], $4::TEXT[],
            $5::TEXT[], $6::INT[], $7::SMALLINT[], $8::BOOL[]
        ) AS u(kat_id, kode, topik, nama, ruang_lingkup, urutan, bobot, prioritas)
        ON CONFLICT (kode) DO NOTHING
        "#,
    )
    .bind(&sub_kat_ids)
    .bind(&sub_kodes)
    .bind(&sub_topiks)
    .bind(&sub_namas)
    .bind(&sub_ruangs)
    .bind(&sub_urutans)
    .bind(&sub_bobots)
    .bind(&sub_prioritas)
    .execute(&mut *tx)
    .await?;

    // 3. Bulk upsert ref_wilayah
    let wil_kodes: Vec<&str> = WILAYAH_JADETABEK.iter().map(|w| w.kode).collect();
    let wil_namas: Vec<&str> = WILAYAH_JADETABEK.iter().map(|w| w.nama).collect();
    let wil_tipes: Vec<&str> = WILAYAH_JADETABEK.iter().map(|w| w.tipe).collect();
    let wil_lats: Vec<f64> = WILAYAH_JADETABEK.iter().map(|w| w.lat).collect();
    let wil_lngs: Vec<f64> = WILAYAH_JADETABEK.iter().map(|w| w.lng).collect();

    let wil_rows = sqlx::query(
        r#"
        INSERT INTO public.ref_wilayah (kode, nama, tipe, lat, lng)
        SELECT u.kode, u.nama, u.tipe, u.lat, u.lng
        FROM UNNEST(
            $1::TEXT[], $2::TEXT[], $3::TEXT[], $4::FLOAT8[], $5::FLOAT8[]
        ) AS u(kode, nama, tipe, lat, lng)
        ON CONFLICT (kode) DO UPDATE SET
            lat = EXCLUDED.lat,
            lng = EXCLUDED.lng
        RETURNING id, kode
        "#,
    )
    .bind(&wil_kodes)
    .bind(&wil_namas)
    .bind(&wil_tipes)
    .bind(&wil_lats)
    .bind(&wil_lngs)
    .fetch_all(&mut *tx)
    .await?;

    let mut wil_id_map: HashMap<String, i32> = HashMap::with_capacity(wil_rows.len());
    for r in wil_rows {
        wil_id_map.insert(r.get::<String, _>("kode"), r.get::<i32, _>("id"));
    }

    // 4. Bulk insert ref_wilayah_alias (dideduplikasi dulu di memori)
    let mut alias_seen = std::collections::HashSet::new();
    let mut alias_strs: Vec<String> = Vec::new();
    let mut alias_wil_ids: Vec<i32> = Vec::new();
    for wil in WILAYAH_JADETABEK {
        if let Some(&wilayah_id) = wil_id_map.get(wil.kode) {
            let nama_norm = normalisasi_alias(wil.nama);
            if alias_seen.insert(nama_norm.clone()) {
                alias_strs.push(nama_norm);
                alias_wil_ids.push(wilayah_id);
            }
            for alias in wil.aliases {
                let alias_norm = normalisasi_alias(alias);
                if alias_seen.insert(alias_norm.clone()) {
                    alias_strs.push(alias_norm);
                    alias_wil_ids.push(wilayah_id);
                }
            }
        }
    }

    sqlx::query(
        r#"
        INSERT INTO public.ref_wilayah_alias (alias, wilayah_id)
        SELECT u.alias, u.wilayah_id
        FROM UNNEST($1::TEXT[], $2::INT[]) AS u(alias, wilayah_id)
        ON CONFLICT (alias) DO NOTHING
        "#,
    )
    .bind(&alias_strs)
    .bind(&alias_wil_ids)
    .execute(&mut *tx)
    .await?;

    // Buat aturan early warning default bila tabel aturan masih kosong (berbasis prioritas DB)
    let aturan_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM public.aturan_peringatan")
        .fetch_one(&mut *tx)
        .await?;

    if aturan_count == 0 {
        sqlx::query(
            r#"
            INSERT INTO public.aturan_peringatan (
                nama, jenis, sub_kategori_ids, z_waspada, z_siaga, z_awas, min_wilayah, jendela_jam, bobot_tambahan, aktif
            )
            VALUES
                ('Lonjakan Volume Harian Semua Sub-Topik', 'lonjakan_volume', '{}', 2.0, 3.0, 4.0, 1, 24, 0, true),
                ('Konvergensi Lintas Wilayah Jadetabek (72 Jam)', 'konvergensi_wilayah', '{}', 2.0, 3.0, 4.0, 3, 72, 10, true),
                ('Tokoh Berulang Intensitas Tinggi', 'tokoh_berulang', '{}', 2.0, 3.0, 4.0, 1, 168, 5, true),
                ('Organisasi Berulang Intensitas Tinggi', 'organisasi_berulang', '{}', 2.0, 3.0, 4.0, 1, 168, 5, true)
            "#,
        )
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    let counts_row = sqlx::query(
        r#"
        SELECT
            (SELECT COUNT(*) FROM public.ref_kategori WHERE aktif = true) AS jml_kat,
            (SELECT COUNT(*) FROM public.ref_sub_kategori WHERE aktif = true) AS jml_sub,
            (SELECT COUNT(*) FROM public.ref_wilayah) AS jml_wil,
            (SELECT COUNT(*) FROM public.ref_wilayah_alias) AS jml_alias
        "#,
    )
    .fetch_one(pool)
    .await?;

    let jumlah_kategori: i64 = counts_row.get("jml_kat");
    let jumlah_sub_kategori: i64 = counts_row.get("jml_sub");
    let jumlah_wilayah: i64 = counts_row.get("jml_wil");
    let jumlah_alias_wilayah: i64 = counts_row.get("jml_alias");

    info!(
        jumlah_kategori,
        jumlah_sub_kategori, jumlah_wilayah, jumlah_alias_wilayah, "Seed PENGAMAT-JAKARTA selesai"
    );

    Ok(SeedSummary {
        jumlah_kategori,
        jumlah_sub_kategori,
        jumlah_wilayah,
        jumlah_alias_wilayah,
    })
}

/// Menghasilkan data dummy isu realistis (default >= 50.000 baris) untuk demo & uji performa,
/// dilengkapi pola lonjakan pada hari terakhir agar Early Warning dapat langsung didemokan.
pub async fn generate_dummy_isu(
    pool: &PgPool,
    jumlah_baris: usize,
    hari_acuan: chrono::NaiveDate,
) -> AppResult<uuid::Uuid> {
    let wil_rows = sqlx::query("SELECT id, nama FROM public.ref_wilayah WHERE aktif = true ORDER BY id")
        .fetch_all(pool)
        .await?;
    let sub_rows = sqlx::query("SELECT id, kode, nama FROM public.ref_sub_kategori WHERE aktif = true ORDER BY id")
        .fetch_all(pool)
        .await?;

    if wil_rows.is_empty() || sub_rows.is_empty() {
        return Err(AppError::Validasi(
            "Jalankan seed referensi terlebih dahulu sebelum membuat data dummy".into(),
        ));
    }

    let wil_vec: Vec<(i32, String)> = wil_rows
        .into_iter()
        .map(|r| (r.get("id"), r.get("nama")))
        .collect();
    let sub_vec: Vec<(i32, String, String)> = sub_rows
        .into_iter()
        .map(|r| (r.get("id"), r.get("kode"), r.get("nama")))
        .collect();

    let tema_list = [
        "Pemantauan dinamika aspirasi warga terkait kebijakan layanan publik",
        "Laporan kerawanan ketertiban umum dan mobilisasi komunitas lokal",
        "Evaluasi distribusi bahan pokok serta fluktuasi harga pasar induk",
        "Koordinasi pengamanan objek vital strategis dan transportasi komuter",
        "Diseminasi narasi media sosial yang memicu polarisasi warga",
        "Aksi penyampaian pendapat di sekitar kawasan perkantoran pemerintah",
        "Penanganan dampak genangan banjir dan kesiapsiagaan logistik darurat",
        "Pengawasan aktivitas organisasi kemasyarakatan lintas wilayah",
    ];
    let tokoh_pool = [
        "Hendra Wijaya",
        "Siti Rahmawati",
        "Bambang Prasetyo",
        "Dewi Kartika",
        "Rizky Pratama",
        "Agus Setiawan",
        "Lestari Putri",
        "Fajar Nugroho",
    ];
    let organisasi_pool = [
        "Forum Warga Lokal",
        "Aliansi Pekerja Komuter",
        "Koalisi Pemuda Wilayah",
        "Paguyuban Pedagang Pasar",
        "Serikat Pekerja Mandiri",
        "Jaringan Masyarakat Sipil",
    ];
    let sumber_pool = [
        "Laporan Lapangan Kewilayahan",
        "Pemantauan Media Daring",
        "Media Cetak Regional",
        "Posko Pemantauan Terpadu",
        "Kanal Pengaduan Masyarakat",
    ];

    let batch_id = uuid::Uuid::new_v4();
    let chunk_size = 5_000usize;
    let mut dibuat = 0usize;

    while dibuat < jumlah_baris {
        let sisa = (jumlah_baris - dibuat).min(chunk_size);
        let mut tanggals = Vec::with_capacity(sisa);
        let mut wilayahs = Vec::with_capacity(sisa);
        let mut subs = Vec::with_capacity(sisa);
        let mut isus = Vec::with_capacity(sisa);
        let mut ringkasans = Vec::with_capacity(sisa);
        let mut tokohs = Vec::with_capacity(sisa);
        let mut organisasis = Vec::with_capacity(sisa);
        let mut sumbers = Vec::with_capacity(sisa);
        let mut ancamans = Vec::with_capacity(sisa);

        for idx in 0..sisa {
            let n = dibuat + idx;
            // Sebar selama 180 hari terakhir, dengan konsentrasi ekstra di hari_acuan untuk demo EW
            let offset_hari = if n.is_multiple_of(45) {
                0
            } else {
                ((n * 37 + 11) % 180) as i64
            };
            let tgl = hari_acuan - chrono::Duration::days(offset_hari);
            let (wil_id, ref wil_nama) = wil_vec[(n * 7 + 3) % wil_vec.len()];
            let (sub_id, ref sub_kode, ref sub_nama) = sub_vec[(n * 13 + 5) % sub_vec.len()];
            let tema = tema_list[n % tema_list.len()];
            let tk1 = tokoh_pool[n % tokoh_pool.len()];
            let tk2 = tokoh_pool[(n + 3) % tokoh_pool.len()];
            let org = organisasi_pool[n % organisasi_pool.len()];
            let sumber = sumber_pool[n % sumber_pool.len()];

            tanggals.push(tgl);
            wilayahs.push(wil_id);
            subs.push(sub_id);
            isus.push(format!("[{sub_kode}] {tema} di {wil_nama} (#{n})"));
            ringkasans.push(format!(
                "Pemantauan berkala sub-topik {sub_nama} pada wilayah {wil_nama}."
            ));
            tokohs.push(format!("{tk1};{tk2}"));
            organisasis.push(org.to_string());
            sumbers.push(sumber.to_string());
            ancamans.push(((n % 4) + 1) as i16);
        }

        sqlx::query(
            r#"
            INSERT INTO public.isu (
                tanggal, wilayah_id, sub_kategori_id, isu_utama, ringkasan,
                tokoh, organisasi, sumber, tingkat_ancaman, import_batch_id
            )
            SELECT
                u.tanggal, u.wilayah_id, u.sub_kategori_id, u.isu_utama, u.ringkasan,
                string_to_array(u.tokoh_str, ';'), string_to_array(u.org_str, ';'),
                u.sumber, u.ancaman, $1
            FROM UNNEST(
                $2::DATE[], $3::INT[], $4::INT[], $5::TEXT[],
                $6::TEXT[], $7::TEXT[], $8::TEXT[], $9::TEXT[], $10::SMALLINT[]
            ) AS u(
                tanggal, wilayah_id, sub_kategori_id, isu_utama,
                ringkasan, tokoh_str, org_str, sumber, ancaman
            )
            "#,
        )
        .bind(batch_id)
        .bind(&tanggals)
        .bind(&wilayahs)
        .bind(&subs)
        .bind(&isus)
        .bind(&ringkasans)
        .bind(&tokohs)
        .bind(&organisasis)
        .bind(&sumbers)
        .bind(&ancamans)
        .execute(pool)
        .await?;

        dibuat += sisa;
    }

    sqlx::query("SELECT public.refresh_agg_harian(NULL, NULL)")
        .execute(pool)
        .await?;

    info!(jumlah_baris, %batch_id, "Data dummy realistis selesai dibuat");
    Ok(batch_id)
}
