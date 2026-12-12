use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use calamine::{open_workbook_auto_from_rs, Data, Reader};
use chrono::NaiveDate;
use http_body_util::BodyExt;
use jsonwebtoken::{encode, EncodingKey, Header};
use pengamat_jakarta::auth::{CurrentUser, Peran};
use pengamat_jakarta::config::AppConfig;
use pengamat_jakarta::db::{buat_pool, jalankan_migrasi};
use pengamat_jakarta::handlers::buat_router;
use pengamat_jakarta::services::excel_kategori::parse_kategori_xlsx;
use pengamat_jakarta::services::import_isu::{
    konfirmasi_import_isu, rollback_import_batch, upload_dan_validasi_isu, KonfirmasiImportIsuReq,
    OpsiUploadIsu,
};
use pengamat_jakarta::services::seeder::{generate_dummy_isu, jalankan_seed};
use pengamat_jakarta::state::AppState;
use rust_xlsxwriter::{Format, Workbook};
use serde_json::{json, Value};
use std::io::Cursor;
use std::path::Path;
use std::time::Instant;
use tower::ServiceExt;
use uuid::Uuid;

fn buat_test_jwt(secret: &str, user_id: Uuid, email: &str, role: &str) -> String {
    let exp = (chrono::Utc::now() + chrono::Duration::hours(2)).timestamp() as usize;
    let claims = json!({
        "sub": user_id.to_string(),
        "email": email,
        "role": "authenticated",
        "app_metadata": { "sigap_role": role },
        "exp": exp
    });
    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .expect("encode jwt")
}

fn buat_multipart_body(boundary: &str, filename: &str, bytes: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

fn siapkan_fixtures_xlsx(dir: &Path) {
    std::fs::create_dir_all(dir).expect("buat folder tests/fixtures");

    let headers_isu = [
        "NO",
        "TANGGAL",
        "KABUPATEN/KOTA",
        "KATEGORI",
        "SUB_KATEGORI",
        "ISU_UTAMA",
        "RINGKASAN",
        "TOKOH",
        "SUMBER",
    ];

    // 1. valid.xlsx
    {
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name("DATA").unwrap();
        for (c, h) in headers_isu.iter().enumerate() {
            ws.write_string(0, c as u16, *h).unwrap();
        }
        ws.write_number(1, 0, 1.0).unwrap();
        ws.write_string(1, 1, "2026-12-01").unwrap();
        ws.write_string(1, 2, "Jakarta Pusat").unwrap();
        ws.write_string(1, 3, "ID").unwrap();
        ws.write_string(1, 4, "ID01").unwrap();
        ws.write_string(1, 5, "Fixture Valid Baris Pertama").unwrap();
        ws.write_string(1, 6, "Ringkasan fixture valid").unwrap();
        ws.write_string(1, 7, "Tokoh Satu; Tokoh Dua").unwrap();
        ws.write_string(1, 8, "Media Nasional").unwrap();
        wb.save(dir.join("valid.xlsx")).unwrap();
    }

    // 2. banyak_error.xlsx
    {
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name("DATA").unwrap();
        for (c, h) in headers_isu.iter().enumerate() {
            ws.write_string(0, c as u16, *h).unwrap();
        }
        // Error wilayah luar Jadetabek
        ws.write_string(1, 1, "2026-12-02").unwrap();
        ws.write_string(1, 2, "Bandung").unwrap();
        ws.write_string(1, 4, "ID02").unwrap();
        ws.write_string(1, 5, "Fixture Error Wilayah Bandung").unwrap();
        // Error kode sub-kategori tidak ada
        ws.write_string(2, 1, "2026-12-02").unwrap();
        ws.write_string(2, 2, "Kota Bekasi").unwrap();
        ws.write_string(2, 4, "ZZ99").unwrap();
        ws.write_string(2, 5, "Fixture Error Sub Kategori").unwrap();
        wb.save(dir.join("banyak_error.xlsx")).unwrap();
    }

    // 3. sel_merge_kategori.xlsx
    {
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name("KATEGORI").unwrap();
        for (c, h) in [
            "NO",
            "ID_KATEGORI",
            "KATEGORI",
            "ID_SUB_KATEGORI",
            "SUB_KATEGORI",
            "RUANG_LINGKUP",
        ]
        .iter()
        .enumerate()
        {
            ws.write_string(0, c as u16, *h).unwrap();
        }
        let fmt = Format::new();
        ws.write_number(1, 0, 1.0).unwrap();
        ws.write_string(1, 3, "ID01").unwrap();
        ws.write_string(1, 4, "Sub Merge Satu").unwrap();
        ws.write_string(1, 5, "Lingkup 1").unwrap();

        ws.write_number(2, 0, 2.0).unwrap();
        ws.write_string(2, 3, "ID02").unwrap();
        ws.write_string(2, 4, "Sub Merge Dua").unwrap();
        ws.write_string(2, 5, "Lingkup 2").unwrap();

        ws.merge_range(1, 1, 2, 1, "ID", &fmt).unwrap();
        ws.merge_range(1, 2, 2, 2, "IDEOLOGI", &fmt).unwrap();
        wb.save(dir.join("sel_merge_kategori.xlsx")).unwrap();
    }

    // 4. tanggal_campur.xlsx
    {
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name("DATA").unwrap();
        for (c, h) in headers_isu.iter().enumerate() {
            ws.write_string(0, c as u16, *h).unwrap();
        }
        // Serial Excel 46357 = 2026-12-01
        ws.write_number(1, 1, 46357.0).unwrap();
        ws.write_string(1, 2, "Jakarta Selatan").unwrap();
        ws.write_string(1, 4, "PL01").unwrap();
        ws.write_string(1, 5, "Fixture Tanggal Serial Excel").unwrap();
        // dd/mm/yyyy
        ws.write_string(2, 1, "02/12/2026").unwrap();
        ws.write_string(2, 2, "Kota Depok").unwrap();
        ws.write_string(2, 4, "EK01").unwrap();
        ws.write_string(2, 5, "Fixture Tanggal Slash").unwrap();
        // Teks Indonesia
        ws.write_string(3, 1, "3 Desember 2026").unwrap();
        ws.write_string(3, 2, "Tangsel").unwrap();
        ws.write_string(3, 4, "SB01").unwrap();
        ws.write_string(3, 5, "Fixture Tanggal Teks Indonesia").unwrap();
        wb.save(dir.join("tanggal_campur.xlsx")).unwrap();
    }
}

#[test]
fn test_fixture_sel_merge_kategori_xlsx() {
    let fixture_dir = Path::new("tests/fixtures");
    siapkan_fixtures_xlsx(fixture_dir);

    let parsed = parse_kategori_xlsx(&fixture_dir.join("sel_merge_kategori.xlsx"))
        .expect("parse fixture sel merge");
    assert_eq!(parsed.kategori.len(), 1);
    assert_eq!(parsed.sub_kategori.len(), 2);
    assert_eq!(parsed.sub_kategori[0].kategori_kode, "ID");
    assert_eq!(parsed.sub_kategori[1].kategori_kode, "ID");
}

#[tokio::test]
async fn test_fase6_roundtrip_template_perbaikan_error_dummy_50k_import_100k_dan_dashboard_cepat() {
    let Ok(db_url) = std::env::var("TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("Lewati uji Fase 6 DB: TEST_DATABASE_URL / DATABASE_URL tidak diset");
        return;
    };

    let fixture_dir = Path::new("tests/fixtures");
    siapkan_fixtures_xlsx(fixture_dir);

    let jwt_secret = "super-secret-uji-fase6-pengamat-jakarta";
    let pool = buat_pool(&db_url, 10).await.expect("pool");
    jalankan_migrasi(&pool).await.expect("migrasi");
    jalankan_seed(&pool, Path::new("seed/KATEGORI.xlsx"))
        .await
        .expect("seed");

    let admin_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO public.profil_pengguna (id, email, nama, role) VALUES ($1, $2, 'Admin Uji 6', 'admin')",
    )
    .bind(admin_id)
    .bind(format!("adm6_{admin_id}@test.local"))
    .execute(&pool)
    .await
    .unwrap();

    let admin_user = CurrentUser {
        id: admin_id,
        email: "adm6@test.local".into(),
        nama: "Admin Uji 6".into(),
        role: Peran::Admin,
    };
    let admin_tok = buat_test_jwt(jwt_secret, admin_id, "adm6@test.local", "admin");

    let cfg = AppConfig {
        app_host: "127.0.0.1".into(),
        app_port: 8080,
        database_url: db_url.clone(),
        db_max_connections: 10,
        supabase_url: String::new(),
        supabase_publishable_key: String::new(),
        supabase_jwt_secret: Some(jwt_secret.to_string()),
        csrf_secret: "csrf-fase6".into(),
        cookie_secure: false,
        max_upload_mb: 50,
        reject_future_dates: true,
        temp_upload_dir: "./tmp_uploads".into(),
        alert_webhook_url: None,
        telegram_bot_token: None,
        telegram_chat_id: None,
    };
    let app = buat_router(AppState::new(pool.clone(), cfg));
    let boundary = "----FASE6BOUNDARY";

    // A. Uji Roundtrip Template Resmi: unduh template -> baca REFERENSI -> isi DATA -> upload kembali
    let res_tpl = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/import/template")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_tpl.status(), StatusCode::OK);
    let tpl_bytes = res_tpl.into_body().collect().await.unwrap().to_bytes();
    let mut wb_read = open_workbook_auto_from_rs(Cursor::new(&tpl_bytes)).unwrap();
    let ref_range = wb_read.worksheet_range("REFERENSI").unwrap();
    // Baris ke-2 REFERENSI berisi wilayah pertama & sub-kategori pertama aktif
    let sample_wil = match ref_range.get((1, 0)) {
        Some(Data::String(s)) => s.clone(),
        _ => panic!("REFERENSI wilayah kosong"),
    };
    let sample_sub = match ref_range.get((1, 3)) {
        Some(Data::String(s)) => s.clone(),
        _ => panic!("REFERENSI sub-kategori kosong"),
    };

    // Buat berkas terisi sesuai header sheet DATA template
    let mut wb_fill = Workbook::new();
    let ws_fill = wb_fill.add_worksheet();
    ws_fill.set_name("DATA").unwrap();
    for (c, h) in [
        "NO",
        "TANGGAL",
        "KABUPATEN/KOTA",
        "KATEGORI",
        "SUB_KATEGORI",
        "ISU_UTAMA",
        "RINGKASAN",
        "TOKOH",
        "SUMBER",
    ]
    .iter()
    .enumerate()
    {
        ws_fill.write_string(0, c as u16, *h).unwrap();
    }
    ws_fill.write_string(1, 1, "2026-12-04").unwrap();
    ws_fill.write_string(1, 2, &sample_wil).unwrap();
    ws_fill.write_string(1, 4, &sample_sub).unwrap();
    ws_fill
        .write_string(1, 5, "Roundtrip Template Resmi Berhasil")
        .unwrap();
    let filled_bytes = wb_fill.save_to_buffer().unwrap();

    let up_tpl = upload_dan_validasi_isu(
        &pool,
        &admin_user,
        "template_terisi.xlsx",
        filled_bytes,
        OpsiUploadIsu {
            sheet_pilihan: None,
            max_bytes: 10 * 1024 * 1024,
            reject_future_dates: true,
            temp_upload_dir: "./tmp_uploads".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(up_tpl.valid_count, 1);
    assert_eq!(up_tpl.error_count, 0);

    // B. Uji Fixture tanggal_campur.xlsx (3 format tanggal berbeda)
    let campur_bytes = std::fs::read(fixture_dir.join("tanggal_campur.xlsx")).unwrap();
    let up_campur = upload_dan_validasi_isu(
        &pool,
        &admin_user,
        "tanggal_campur.xlsx",
        campur_bytes,
        OpsiUploadIsu {
            sheet_pilihan: None,
            max_bytes: 10 * 1024 * 1024,
            reject_future_dates: true,
            temp_upload_dir: "./tmp_uploads".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(up_campur.valid_count, 3);
    assert_eq!(up_campur.error_count, 0);

    // C. Uji Fixture banyak_error.xlsx -> Unduh Laporan Error .xlsx -> Perbaiki -> Upload Ulang
    let err_fixture_bytes = std::fs::read(fixture_dir.join("banyak_error.xlsx")).unwrap();
    let up_err = upload_dan_validasi_isu(
        &pool,
        &admin_user,
        "banyak_error.xlsx",
        err_fixture_bytes,
        OpsiUploadIsu {
            sheet_pilihan: None,
            max_bytes: 10 * 1024 * 1024,
            reject_future_dates: true,
            temp_upload_dir: "./tmp_uploads".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(up_err.error_count, 2);

    let res_rep = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/import/{}/error-report", up_err.batch_id))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_rep.status(), StatusCode::OK);
    let rep_bytes = res_rep.into_body().collect().await.unwrap().to_bytes();
    let mut wb_rep = open_workbook_auto_from_rs(Cursor::new(&rep_bytes)).unwrap();
    let rep_range = wb_rep.worksheet_range("DATA").unwrap();
    assert_eq!(rep_range.rows().count(), 3); // header + 2 baris error

    // Perbaiki 2 baris dari laporan error lalu upload ulang (kolom ALASAN_ERROR tetap ada dan diabaikan dengan aman)
    let mut wb_fixed = Workbook::new();
    let ws_fixed = wb_fixed.add_worksheet();
    ws_fixed.set_name("DATA").unwrap();
    for (r_idx, row) in rep_range.rows().enumerate() {
        for (c_idx, cell) in row.iter().enumerate() {
            let mut val = match cell {
                Data::String(s) => s.clone(),
                Data::Float(f) => format!("{f:.0}"),
                Data::Int(i) => i.to_string(),
                _ => String::new(),
            };
            if r_idx == 1 && c_idx == 2 {
                val = "Kota Depok".into(); // perbaiki Bandung -> Kota Depok
            }
            if r_idx == 2 && c_idx == 4 {
                val = "ID02".into(); // perbaiki ZZ99 -> ID02
            }
            ws_fixed
                .write_string(r_idx as u32, c_idx as u16, &val)
                .unwrap();
        }
    }
    let fixed_bytes = wb_fixed.save_to_buffer().unwrap();
    let mp_fixed = buat_multipart_body(boundary, "laporan_error_diperbaiki.xlsx", &fixed_bytes);
    let res_reup = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/import/upload")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(mp_fixed))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_reup.status(), StatusCode::OK);
    let reup_json: Value =
        serde_json::from_slice(&res_reup.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(reup_json["valid_count"], 2);
    assert_eq!(reup_json["error_count"], 0);
    let reup_batch_id = Uuid::parse_str(reup_json["batch_id"].as_str().unwrap()).unwrap();

    // D. Uji Generator Data Dummy >= 50.000 baris realistis
    let dummy_batch_id = generate_dummy_isu(
        &pool,
        50_000,
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
    )
    .await
    .expect("generate 50k dummy");

    // E. Benchmark Bulk Import 100.000 baris CSV (< 60 detik) + Rollback + Dashboard (< 2 detik pada >= 150.000 baris)
    let mut csv_buf = String::with_capacity(9_500_000);
    csv_buf.push_str("NO,TANGGAL,KABUPATEN/KOTA,KATEGORI,SUB_KATEGORI,ISU_UTAMA,RINGKASAN,TOKOH,SUMBER\n");
    let kota_sampel = [
        "Jakarta Pusat",
        "Jakarta Selatan",
        "Kota Bekasi",
        "Kota Depok",
        "Kota Tangerang",
        "Tangsel",
    ];
    let sub_sampel = ["ID01", "ID02", "PL01", "EK01", "SB01", "HK01"];
    for i in 0..100_000usize {
        let day = (i % 28) + 1;
        let kota = kota_sampel[i % kota_sampel.len()];
        let sub = sub_sampel[i % sub_sampel.len()];
        csv_buf.push_str(&format!(
            "{},2026-11-{:02},{},,{} ,Isu Benchmark Performa Massal #{},Ringkasan baris {},Tokoh Uji,Posko\n",
            i + 1,
            day,
            kota,
            sub,
            i + 1,
            i + 1
        ));
    }

    let t_import_start = Instant::now();
    let up_100k = upload_dan_validasi_isu(
        &pool,
        &admin_user,
        "benchmark_100k.csv",
        csv_buf.into_bytes(),
        OpsiUploadIsu {
            sheet_pilihan: None,
            max_bytes: 50 * 1024 * 1024,
            reject_future_dates: true,
            temp_upload_dir: "./tmp_uploads".into(),
        },
    )
    .await
    .expect("upload & validasi 100k");
    assert_eq!(up_100k.valid_count, 100_000);
    assert_eq!(up_100k.error_count, 0);

    let hasil_100k = konfirmasi_import_isu(
        &pool,
        &admin_user,
        up_100k.batch_id,
        &KonfirmasiImportIsuReq {
            mode_duplikat: "tetap_masukkan".into(),
            mode_error: "impor_valid".into(),
        },
    )
    .await
    .expect("konfirmasi 100k");
    let durasi_import_100k = t_import_start.elapsed();
    println!(
        ">>> Durasi total validasi + insert + agregasi 100.000 baris: {:.2?}",
        durasi_import_100k
    );
    assert_eq!(hasil_100k.inserted_count, 100_000);
    assert!(
        durasi_import_100k.as_secs_f64() < 60.0,
        "Import 100.000 baris harus selesai < 60 detik, aktual: {:.2?}",
        durasi_import_100k
    );

    // Uji kecepatan Dashboard pada >= 150.000 baris aktif (< 2 detik)
    let t_dash_start = Instant::now();
    let res_dash = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/dashboard/analytics?dari=2026-11-01&sampai=2026-12-10")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let durasi_dash = t_dash_start.elapsed();
    println!(
        ">>> Durasi query penuh Dashboard pada >= 150.000 baris: {:.2?}",
        durasi_dash
    );
    assert_eq!(res_dash.status(), StatusCode::OK);
    assert!(
        durasi_dash.as_secs_f64() < 2.0,
        "Dashboard harus < 2 detik berkat agregasi, aktual: {:.2?}",
        durasi_dash
    );

    // Uji Rollback batch 100.000 baris
    let rolled_back = rollback_import_batch(&pool, &admin_user, up_100k.batch_id)
        .await
        .expect("rollback 100k");
    assert_eq!(rolled_back, 100_000);

    // Cleanup fisik data uji performa agar database tetap rapi
    sqlx::query("DELETE FROM public.isu WHERE import_batch_id = ANY($1)")
        .bind(vec![dummy_batch_id, up_100k.batch_id])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.import_batch WHERE id = ANY($1)")
        .bind(vec![
            up_tpl.batch_id,
            up_campur.batch_id,
            up_err.batch_id,
            reup_batch_id,
            up_100k.batch_id,
        ])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("SELECT public.refresh_agg_harian(NULL, NULL)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.profil_pengguna WHERE id = $1")
        .bind(admin_id)
        .execute(&pool)
        .await
        .unwrap();
}
