use pengamat_jakarta::db::{begin_rls_tx, buat_pool, jalankan_migrasi};
use pengamat_jakarta::services::excel_kategori::parse_kategori_xlsx;
use pengamat_jakarta::services::seeder::jalankan_seed;
use pengamat_jakarta::services::wilayah_seed::{normalisasi_alias, WILAYAH_JADETABEK};
use std::collections::HashSet;
use std::path::Path;
use uuid::Uuid;

#[test]
fn test_parse_seed_kategori_xlsx_forward_fill_5_dan_61() {
    let parsed = parse_kategori_xlsx(Path::new("seed/KATEGORI.xlsx"))
        .expect("Gagal membaca seed/KATEGORI.xlsx");

    assert_eq!(parsed.kategori.len(), 5, "Harus ada tepat 5 bidang");
    assert_eq!(
        parsed.sub_kategori.len(),
        61,
        "Harus ada tepat 61 sub-topik"
    );

    let kode_kat: Vec<&str> = parsed.kategori.iter().map(|k| k.kode.as_str()).collect();
    assert_eq!(kode_kat, vec!["ID", "PL", "EK", "SB", "HK"]);

    // Pastikan forward-fill dari sel merge Bidang & Topik bekerja untuk seluruh kelompok
    let count_by_kat = |kode: &str| {
        parsed
            .sub_kategori
            .iter()
            .filter(|s| s.kategori_kode == kode)
            .count()
    };
    assert_eq!(count_by_kat("ID"), 7);
    assert_eq!(count_by_kat("PL"), 12);
    assert_eq!(count_by_kat("EK"), 16);
    assert_eq!(count_by_kat("SB"), 16);
    assert_eq!(count_by_kat("HK"), 10);

    let id06 = parsed
        .sub_kategori
        .iter()
        .find(|s| s.kode == "ID06")
        .expect("ID06 harus ada");
    assert_eq!(id06.kategori_kode, "ID");
    assert_eq!(id06.topik, "RALA");
    assert_eq!(id06.nama, "Pegiat HAM");
    assert!(id06.ruang_lingkup.contains("Kontras"));

    let hk10 = parsed
        .sub_kategori
        .iter()
        .find(|s| s.kode == "HK10")
        .expect("HK10 harus ada");
    assert_eq!(hk10.kategori_kode, "HK");
    assert_eq!(hk10.topik, "HANKAM UMUM");
    assert_eq!(hk10.nama, "Permasalahan Hankam lainnya");
}

#[test]
fn test_wilayah_jadetabek_12_tanpa_bogor_dan_alias_unik() {
    assert_eq!(
        WILAYAH_JADETABEK.len(),
        12,
        "Jadetabek tanpa Bogor harus berisi tepat 12 Kabupaten/Kota"
    );

    let mut seen_aliases = HashSet::new();
    for wil in WILAYAH_JADETABEK {
        assert!(
            !wil.nama.to_lowercase().contains("bogor"),
            "Bogor tidak boleh masuk wilayah Jadetabek: {}",
            wil.nama
        );
        assert!(seen_aliases.insert(normalisasi_alias(wil.nama)));
        for alias in wil.aliases {
            let norm = normalisasi_alias(alias);
            assert!(
                seen_aliases.insert(norm.clone()),
                "Alias ganda terdeteksi: {norm}"
            );
        }
    }

    assert_eq!(normalisasi_alias("Kota  Bekasi"), "kota bekasi");
    assert_eq!(normalisasi_alias("BEKASI"), "bekasi");
    assert_eq!(normalisasi_alias("Kab. Tangerang"), "kab tangerang");
}

#[test]
fn test_parser_menolak_kode_sub_kategori_ganda() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file_path = dir.path().join("duplikat.xlsx");

    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("KATEGORI").expect("set name");
    let headers = [
        "NO",
        "ID_KATEGORI",
        "KATEGORI",
        "ID_SUB_KATEGORI",
        "SUB_KATEGORI",
        "RUANG_LINGKUP",
    ];
    for (col, h) in headers.iter().enumerate() {
        ws.write_string(0, col as u16, *h).expect("header");
    }
    ws.write_string(1, 1, "ID").expect("b2");
    ws.write_string(1, 2, "IDEOLOGI").expect("c2");
    ws.write_string(1, 3, "ID01").expect("d2");
    ws.write_string(1, 4, "Sub A").expect("e2");
    // Baris ke-2: forward-fill ID/IDEOLOGI, tetapi kode sub-kategori ganda ID01
    ws.write_string(2, 3, "ID01").expect("d3");
    ws.write_string(2, 4, "Sub B").expect("e3");
    wb.save(&file_path).expect("save xlsx");

    let err = parse_kategori_xlsx(&file_path).expect_err("Harus gagal karena kode ganda");
    assert!(err.to_string().contains("ganda"));
}

#[tokio::test]
async fn test_integrasi_db_seed_dan_rls_jika_tersedia() {
    let Ok(db_url) = std::env::var("TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("Lewati uji integrasi DB: TEST_DATABASE_URL / DATABASE_URL tidak diset");
        return;
    };

    let pool = buat_pool(&db_url, 5)
        .await
        .expect("Gagal konek ke database uji");
    jalankan_migrasi(&pool)
        .await
        .expect("Gagal menjalankan migrasi");

    let summary = jalankan_seed(&pool, Path::new("seed/KATEGORI.xlsx"))
        .await
        .expect("Gagal menjalankan seed");
    assert_eq!(summary.jumlah_kategori, 5);
    assert_eq!(summary.jumlah_sub_kategori, 61);
    assert_eq!(summary.jumlah_wilayah, 12);

    // Uji RLS: siapkan user admin, analis, pimpinan
    let admin_id = Uuid::new_v4();
    let analis_id = Uuid::new_v4();
    let pimpinan_id = Uuid::new_v4();

    for (uid, email, role) in [
        (admin_id, format!("admin_{admin_id}@test.local"), "admin"),
        (
            analis_id,
            format!("analis_{analis_id}@test.local"),
            "analis",
        ),
        (
            pimpinan_id,
            format!("pimpinan_{pimpinan_id}@test.local"),
            "pimpinan",
        ),
    ] {
        sqlx::query(
            "INSERT INTO public.profil_pengguna (id, email, nama, role) VALUES ($1, $2, $3, $4)",
        )
        .bind(uid)
        .bind(email)
        .bind(role)
        .bind(role)
        .execute(&pool)
        .await
        .expect("insert profil uji");
    }

    let wil_id: i32 = sqlx::query_scalar("SELECT id FROM public.ref_wilayah LIMIT 1")
        .fetch_one(&pool)
        .await
        .expect("wilayah");
    let sub_id: i32 = sqlx::query_scalar("SELECT id FROM public.ref_sub_kategori LIMIT 1")
        .fetch_one(&pool)
        .await
        .expect("sub_kategori");

    // 1. Pimpinan TIDAK BOLEH menulis ke tabel isu
    let mut tx_pimpinan = begin_rls_tx(&pool, pimpinan_id, "pimpinan")
        .await
        .expect("tx pimpinan");
    let res_pimpinan_insert = sqlx::query(
        "INSERT INTO public.isu (tanggal, wilayah_id, sub_kategori_id, isu_utama) VALUES (CURRENT_DATE, $1, $2, 'Tes RLS Pimpinan')",
    )
    .bind(wil_id)
    .bind(sub_id)
    .execute(&mut *tx_pimpinan)
    .await;
    assert!(
        res_pimpinan_insert.is_err(),
        "Pimpinan harus ditolak oleh RLS saat INSERT ke isu"
    );
    let _ = tx_pimpinan.rollback().await;

    // 2. Analis BOLEH menulis ke isu, tetapi TIDAK BOLEH mengubah ref_kategori
    let mut tx_analis = begin_rls_tx(&pool, analis_id, "analis")
        .await
        .expect("tx analis");
    let res_analis_kat = sqlx::query(
        "INSERT INTO public.ref_kategori (kode, nama, urutan) VALUES ('XX', 'Ilegal', 99)",
    )
    .execute(&mut *tx_analis)
    .await;
    assert!(
        res_analis_kat.is_err(),
        "Analis harus ditolak oleh RLS saat mengubah ref_kategori"
    );
    let _ = tx_analis.rollback().await;

    let mut tx_analis_isu = begin_rls_tx(&pool, analis_id, "analis")
        .await
        .expect("tx analis isu");
    sqlx::query(
        "INSERT INTO public.isu (tanggal, wilayah_id, sub_kategori_id, isu_utama, created_by) VALUES (CURRENT_DATE, $1, $2, 'Tes RLS Analis', $3)",
    )
    .bind(wil_id)
    .bind(sub_id)
    .bind(analis_id)
    .execute(&mut *tx_analis_isu)
    .await
    .expect("Analis harus bisa INSERT ke isu");
    tx_analis_isu.rollback().await.expect("rollback test isu");

    // Bersihkan profil uji
    sqlx::query("DELETE FROM public.profil_pengguna WHERE id = ANY($1)")
        .bind(vec![admin_id, analis_id, pimpinan_id])
        .execute(&pool)
        .await
        .expect("cleanup profil uji");
}
