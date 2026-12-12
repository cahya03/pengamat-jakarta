use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use calamine::{open_workbook_auto_from_rs, Data, Reader};
use chrono::NaiveDate;
use http_body_util::BodyExt;
use jsonwebtoken::{encode, EncodingKey, Header};
use pengamat_jakarta::config::AppConfig;
use pengamat_jakarta::db::{buat_pool, jalankan_migrasi};
use pengamat_jakarta::handlers::buat_router;
use pengamat_jakarta::services::agregasi::ambil_ringkasan_dashboard;
use pengamat_jakarta::services::import_isu::{parse_tanggal_toleran, parse_tokoh_toleran};
use pengamat_jakarta::services::seeder::jalankan_seed;
use pengamat_jakarta::state::AppState;
use serde_json::{json, Value};
use std::io::Cursor;
use std::path::Path;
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

#[test]
fn test_parse_tanggal_campur_dan_tokoh_toleran() {
    let today = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();

    // Serial Excel 46366 = 2026-12-10
    assert_eq!(
        parse_tanggal_toleran(Some(&Data::Float(46366.0)), "", true, today).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap()
    );
    // dd/mm/yyyy
    assert_eq!(
        parse_tanggal_toleran(None, "05/12/2026", true, today).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 5).unwrap()
    );
    // yyyy-mm-dd
    assert_eq!(
        parse_tanggal_toleran(None, "2026-11-28", true, today).unwrap(),
        NaiveDate::from_ymd_opt(2026, 11, 28).unwrap()
    );
    // Teks Indonesia penuh & singkatan
    assert_eq!(
        parse_tanggal_toleran(None, "10 Desember 2026", true, today).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap()
    );
    assert_eq!(
        parse_tanggal_toleran(None, "1 Des 2026", true, today).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()
    );
    // Tolak tanggal masa depan
    assert!(parse_tanggal_toleran(None, "11/12/2026", true, today).is_err());

    // Tokoh: pemisah campur & deduplikasi
    let tokoh = parse_tokoh_toleran("Budi Santoso; Ani, budi santoso \n Citra Dewi");
    assert_eq!(tokoh, vec!["Budi Santoso", "Ani", "Citra Dewi"]);
}

#[tokio::test]
async fn test_fase3_crud_isu_template_import_error_report_mapping_dan_rollback() {
    let Ok(db_url) = std::env::var("TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("Lewati uji Fase 3 DB: TEST_DATABASE_URL / DATABASE_URL tidak diset");
        return;
    };

    let temp_dir = tempfile::tempdir().unwrap();
    let jwt_secret = "super-secret-uji-fase3-pengamat-jakarta";
    let pool = buat_pool(&db_url, 5).await.expect("pool");
    jalankan_migrasi(&pool).await.expect("migrasi");
    jalankan_seed(&pool, Path::new("seed/KATEGORI.xlsx"))
        .await
        .expect("seed");

    let admin_id = Uuid::new_v4();
    let analis_id = Uuid::new_v4();
    let pimpinan_id = Uuid::new_v4();

    for (uid, email, role) in [
        (admin_id, format!("adm3_{admin_id}@test.local"), "admin"),
        (analis_id, format!("anl3_{analis_id}@test.local"), "analis"),
        (
            pimpinan_id,
            format!("pmp3_{pimpinan_id}@test.local"),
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
        .unwrap();
    }

    let admin_tok = buat_test_jwt(jwt_secret, admin_id, "adm3@test.local", "admin");
    let analis_tok = buat_test_jwt(jwt_secret, analis_id, "anl3@test.local", "analis");
    let pimpinan_tok = buat_test_jwt(jwt_secret, pimpinan_id, "pmp3@test.local", "pimpinan");

    let cfg = AppConfig {
        app_host: "127.0.0.1".into(),
        app_port: 8080,
        database_url: db_url.clone(),
        db_max_connections: 5,
        supabase_url: String::new(),
        supabase_publishable_key: String::new(),
        supabase_jwt_secret: Some(jwt_secret.to_string()),
        csrf_secret: "csrf".into(),
        cookie_secure: false,
        max_upload_mb: 10,
        reject_future_dates: true,
        temp_upload_dir: temp_dir.path().to_string_lossy().to_string(),
        alert_webhook_url: None,
        telegram_bot_token: None,
        telegram_chat_id: None,
    };
    let app = buat_router(AppState::new(pool.clone(), cfg));

    let wil_jakpus: i32 =
        sqlx::query_scalar("SELECT id FROM public.ref_wilayah WHERE nama = 'Jakarta Pusat'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let sub_id02: i32 =
        sqlx::query_scalar("SELECT id FROM public.ref_sub_kategori WHERE kode = 'ID02'")
            .fetch_one(&pool)
            .await
            .unwrap();

    // 1. Pimpinan tidak boleh POST /api/isu (403); Analis boleh POST /api/isu (201)
    let res_pmp_post = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/isu")
                .header(header::AUTHORIZATION, format!("Bearer {pimpinan_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "tanggal": "2026-12-01",
                        "wilayah_id": wil_jakpus,
                        "sub_kategori_id": sub_id02,
                        "isu_utama": "Percobaan tulis oleh pimpinan"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_pmp_post.status(), StatusCode::FORBIDDEN);

    let res_anl_post = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/isu")
                .header(header::AUTHORIZATION, format!("Bearer {analis_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "tanggal": "2026-12-03",
                        "wilayah_id": wil_jakpus,
                        "sub_kategori_id": sub_id02,
                        "isu_utama": "=ISU FORMULA INJECTION UJI",
                        "tokoh": ["Ahmad", "ahmad", "Budi"],
                        "organisasi": ["Kontras", "kontras", "Walhi"],
                        "sumber": "Laporan Lapangan"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_anl_post.status(), StatusCode::CREATED);
    let created_isu: Value = serde_json::from_slice(
        &res_anl_post
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    let created_no = created_isu["no"].as_i64().unwrap();
    assert_eq!(created_isu["tokoh"].as_array().unwrap().len(), 2);
    assert_eq!(created_isu["organisasi"].as_array().unwrap().len(), 2);

    // Ekspor CSV mensterilkan awalan '=' dengan tanda petik tunggal
    let res_csv = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/isu/ekspor?format=csv")
                .header(header::AUTHORIZATION, format!("Bearer {pimpinan_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_csv.status(), StatusCode::OK);
    let csv_text = String::from_utf8(
        res_csv.into_body().collect().await.unwrap().to_bytes().to_vec(),
    )
    .unwrap();
    assert!(csv_text.contains("'=ISU FORMULA INJECTION UJI"));

    // 2. Unduh Template Resmi (.xlsx) & verifikasi 3 sheet (DATA, PETUNJUK, REFERENSI)
    let res_tpl = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/import/template")
                .header(header::AUTHORIZATION, format!("Bearer {analis_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_tpl.status(), StatusCode::OK);
    let tpl_bytes = res_tpl.into_body().collect().await.unwrap().to_bytes();
    let wb_tpl = open_workbook_auto_from_rs(Cursor::new(&tpl_bytes)).unwrap();
    assert_eq!(wb_tpl.sheet_names(), &["DATA", "PETUNJUK", "REFERENSI"]);

    // 3. Buat berkas Excel import dengan tanggal campur (serial, dd/mm/yyyy, teks ID) + 3 baris error
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("DATA").unwrap();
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
        ws.write_string(0, c as u16, *h).unwrap();
    }
    // Baris 2 (valid): serial Excel 46360 = 2026-12-04, alias "Kota  Bekasi", kategori kosong -> diturunkan dari ID02
    ws.write_number(1, 0, 1.0).unwrap();
    ws.write_number(1, 1, 46360.0).unwrap();
    ws.write_string(1, 2, "Kota  Bekasi").unwrap();
    ws.write_string(1, 4, "ID02").unwrap();
    ws.write_string(1, 5, "Isu Valid Serial Excel Bekasi").unwrap();
    ws.write_string(1, 7, "Tokoh A; Tokoh B, tokoh a").unwrap();
    ws.write_string(1, 8, "Media Lokal").unwrap();

    // Baris 3 (valid): teks Indonesia "05 Des 2026", alias "BEKASI", nama sub-kategori
    ws.write_number(2, 0, 2.0).unwrap();
    ws.write_string(2, 1, "05 Des 2026").unwrap();
    ws.write_string(2, 2, "BEKASI").unwrap();
    ws.write_string(2, 3, "POLITIK").unwrap();
    ws.write_string(2, 4, "Giat Parpol").unwrap();
    ws.write_string(2, 5, "Isu Valid Teks Indonesia Bekasi").unwrap();

    // Baris 4 (error 1): sub-kategori ID99 tidak ada
    ws.write_string(3, 1, "05/12/2026").unwrap();
    ws.write_string(3, 2, "Jakpus").unwrap();
    ws.write_string(3, 4, "ID99").unwrap();
    ws.write_string(3, 5, "Isu Sub Kategori Salah").unwrap();

    // Baris 5 (error 2): Kota Bogor di luar Jadetabek
    ws.write_string(4, 1, "2026-12-05").unwrap();
    ws.write_string(4, 2, "Kota Bogor").unwrap();
    ws.write_string(4, 4, "PL01").unwrap();
    ws.write_string(4, 5, "Isu Wilayah Luar Jadetabek").unwrap();

    // Baris 6 (error 3): Kategori PL tidak cocok dengan sub-kategori ID02
    ws.write_string(5, 1, "2026-12-05").unwrap();
    ws.write_string(5, 2, "Depok").unwrap();
    ws.write_string(5, 3, "PL").unwrap();
    ws.write_string(5, 4, "ID02").unwrap();
    ws.write_string(5, 5, "Isu Kategori Tidak Cocok").unwrap();

    let import_bytes = wb.save_to_buffer().unwrap();
    let boundary = "----PENGAMATBOUNDARY";
    let mp = buat_multipart_body(boundary, "batch_uji.xlsx", &import_bytes);

    let res_up = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/import/upload")
                .header(header::AUTHORIZATION, format!("Bearer {analis_tok}"))
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(mp))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_up.status(), StatusCode::OK);
    let up_json: Value =
        serde_json::from_slice(&res_up.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(up_json["status"], "READY_FOR_REVIEW");
    assert_eq!(up_json["total_baris"], 5);
    assert_eq!(up_json["valid_count"], 2);
    assert_eq!(up_json["error_count"], 3);
    let batch_id = up_json["batch_id"].as_str().unwrap();

    // Cek Preview
    let res_prev = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/import/{batch_id}/preview"))
                .header(header::AUTHORIZATION, format!("Bearer {analis_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_prev.status(), StatusCode::OK);
    let prev_json: Value =
        serde_json::from_slice(&res_prev.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(prev_json["sampel_valid"].as_array().unwrap().len(), 2);
    assert_eq!(prev_json["daftar_error"].as_array().unwrap().len(), 3);

    // Konfirmasi impor baris valid saja
    let res_konf = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/import/{batch_id}/konfirmasi"))
                .header(header::AUTHORIZATION, format!("Bearer {analis_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "mode_duplikat": "lewati",
                        "mode_error": "impor_valid"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_konf.status(), StatusCode::OK);
    let konf_json: Value =
        serde_json::from_slice(&res_konf.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(konf_json["inserted_count"], 2);
    assert_eq!(konf_json["status"], "COMPLETED_WITH_ERRORS");

    // Unduh Laporan Error (.xlsx) -> periksa berisi 3 baris gagal + kolom ALASAN_ERROR
    let res_err_xlsx = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/import/{batch_id}/error-report"))
                .header(header::AUTHORIZATION, format!("Bearer {analis_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_err_xlsx.status(), StatusCode::OK);
    let err_xlsx_bytes = res_err_xlsx
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let mut wb_err = open_workbook_auto_from_rs(Cursor::new(&err_xlsx_bytes)).unwrap();
    let err_range = wb_err.worksheet_range("DATA").unwrap();
    assert_eq!(err_range.rows().count(), 4); // 1 header + 3 baris error

    // 4. Uji Pemetaan Kolom Manual (CSV dengan header non-standar) + pastikan berkas temp terhapus
    let csv_custom = b"WAKTU_LAPOR,LOKASI_KOTA,KODE_SUB,POKOK_PERKARA\n2026-12-06,Tangsel,SB01,Isu Pemetaan Kolom Manual\n";
    let mp_csv = buat_multipart_body(boundary, "custom_header.csv", csv_custom);
    let res_up_map = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/import/upload")
                .header(header::AUTHORIZATION, format!("Bearer {analis_tok}"))
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(mp_csv))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_up_map.status(), StatusCode::OK);
    let map_json: Value = serde_json::from_slice(
        &res_up_map.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(map_json["status"], "NEEDS_MAPPING");
    let map_batch_id = map_json["batch_id"].as_str().unwrap();

    let res_apply_map = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/import/{map_batch_id}/mapping"))
                .header(header::AUTHORIZATION, format!("Bearer {analis_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "tanggal": 0,
                        "kabupaten_kota": 1,
                        "sub_kategori": 2,
                        "isu_utama": 3
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_apply_map.status(), StatusCode::OK);
    let mapped_json: Value = serde_json::from_slice(
        &res_apply_map
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    assert_eq!(mapped_json["status"], "READY_FOR_REVIEW");
    assert_eq!(mapped_json["valid_count"], 1);
    assert!(
        !temp_dir.path().join(format!("{map_batch_id}.csv")).exists(),
        "Berkas sementara harus sudah dihapus setelah mapping selesai"
    );

    // 5. Analis TIDAK BOLEH rollback batch (403); Admin BOLEH rollback -> soft delete & refresh agg_harian
    let res_anl_rb = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/import/{batch_id}/rollback"))
                .header(header::AUTHORIZATION, format!("Bearer {analis_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_anl_rb.status(), StatusCode::FORBIDDEN);

    let res_adm_rb = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/import/{batch_id}/rollback"))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_adm_rb.status(), StatusCode::OK);
    let rb_json: Value =
        serde_json::from_slice(&res_adm_rb.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    assert_eq!(rb_json["soft_deleted"], 2);

    // Pastikan agg_harian konsisten (hanya tersisa 1 isu aktif dari langkah 1)
    let mut tx_dash = pengamat_jakarta::db::begin_rls_tx(&pool, pimpinan_id, "pimpinan")
        .await
        .unwrap();
    let ringkasan = ambil_ringkasan_dashboard(
        &mut tx_dash,
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
        None,
        None,
    )
    .await
    .unwrap();
    tx_dash.commit().await.unwrap();
    assert!(ringkasan.total_isu >= 1);

    // Hapus (soft delete) isu langkah 1 lewat endpoint DELETE /api/isu/{no}
    let res_del_isu = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/isu/{created_no}"))
                .header(header::AUTHORIZATION, format!("Bearer {analis_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_del_isu.status(), StatusCode::OK);

    // Cleanup fisik baris uji
    // 5. Uji Parser Laphar WhatsApp & Simpan Batch via API
    let laphar_contoh = "Diskusi Publik “Momentum Peringatan Hari Pembela HAM Internasional dan Hari HAM Internasional”.  Pada tanggal 10 Desember 2026 pukul 13.40 s.d. 15.55 WIB, di Resto Siang Malam, Tebet, Jaksel berlangsung diskusi publik tentang penguatan ruang sipil dan perlindungan pembela HAM, dihadiri 70 orang dengan narasumber Husein Ahmad (Imparsial), Teo Reffelsen (Komite Aksi Solidaritas untuk Munir/KASUM), Sunu Dyantoro (Aliansi Jurnalis Independen/AJI Indonesia), Media Askar Wahyudi (Celios Indonesia) dan Gustika Jusuf (Yayasan Bung Hatta).";
    let res_parse_wa = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/isu/parse-wa")
                .header(header::AUTHORIZATION, format!("Bearer {analis_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "teks": laphar_contoh }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_parse_wa.status(), StatusCode::OK);
    let parse_json: Value =
        serde_json::from_slice(&res_parse_wa.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    let parsed_item = &parse_json["items"][0];
    assert_eq!(parsed_item["sub_kategori_kode"], "ID06");

    let res_batch = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/isu/simpan-batch")
                .header(header::AUTHORIZATION, format!("Bearer {analis_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "items": [{
                            "tanggal": parsed_item["tanggal"],
                            "waktu_kejadian": parsed_item["waktu_kejadian"],
                            "wilayah_id": parsed_item["wilayah_id"],
                            "lokasi_detail": parsed_item["lokasi_detail"],
                            "jumlah_peserta": parsed_item["jumlah_peserta"],
                            "sub_kategori_id": parsed_item["sub_kategori_id"],
                            "isu_utama": parsed_item["isu_utama"],
                            "ringkasan": parsed_item["ringkasan"],
                            "organisasi": parsed_item["organisasi"],
                            "tokoh": parsed_item["tokoh"],
                            "sumber": parsed_item["sumber"],
                            "tingkat_ancaman": parsed_item["tingkat_ancaman"]
                        }]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_batch.status(), StatusCode::CREATED);
    let batch_saved: Value =
        serde_json::from_slice(&res_batch.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    assert_eq!(batch_saved["saved_count"], 1);
    let wa_saved_no = batch_saved["items"][0]["no"].as_i64().unwrap();

    sqlx::query("DELETE FROM public.isu WHERE no = ANY($1) OR import_batch_id = $2")
        .bind(vec![created_no, wa_saved_no])
        .bind(Uuid::parse_str(batch_id).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.import_batch WHERE id = ANY($1)")
        .bind(vec![
            Uuid::parse_str(batch_id).unwrap(),
            Uuid::parse_str(map_batch_id).unwrap(),
        ])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("SELECT public.refresh_agg_harian(NULL, NULL)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.profil_pengguna WHERE id = ANY($1)")
        .bind(vec![admin_id, analis_id, pimpinan_id])
        .execute(&pool)
        .await
        .unwrap();
}

fn buat_referensi_wa_test() -> pengamat_jakarta::services::wa_parser::ReferensiWaParser {
    use pengamat_jakarta::models::referensi::{KategoriTreeDto, SubKategoriDto, WilayahAliasDto, WilayahDto};
    use pengamat_jakarta::services::seeder::TAKSONOMI_SATGAS_DEFAULT;
    use pengamat_jakarta::services::wa_parser::ReferensiWaParser;
    use pengamat_jakarta::services::wilayah_seed::{normalisasi_alias, WILAYAH_JADETABEK};

    let mut pohon_kategori = Vec::new();
    let mut sub_id_seq = 1i32;
    for (k_idx, (kat_kode, kat_nama, subs)) in TAKSONOMI_SATGAS_DEFAULT.iter().enumerate() {
        let kat_id = (k_idx + 1) as i32;
        let mut sub_dtos = Vec::new();
        for (s_idx, (sub_kode, topik, sub_nama, ruang)) in subs.iter().enumerate() {
            sub_dtos.push(SubKategoriDto {
                id: sub_id_seq,
                kategori_id: kat_id,
                kode: (*sub_kode).to_string(),
                topik: (*topik).to_string(),
                nama: (*sub_nama).to_string(),
                ruang_lingkup: (*ruang).to_string(),
                urutan: (s_idx + 1) as i32,
                bobot_peringatan: 1,
                prioritas: false,
                aktif: true,
                jumlah_isu: 0,
            });
            sub_id_seq += 1;
        }
        pohon_kategori.push(KategoriTreeDto {
            id: kat_id,
            kode: (*kat_kode).to_string(),
            nama: (*kat_nama).to_string(),
            urutan: kat_id,
            aktif: true,
            total_isu: 0,
            sub_kategori: sub_dtos,
        });
    }

    let wilayah: Vec<WilayahDto> = WILAYAH_JADETABEK
        .iter()
        .enumerate()
        .map(|(idx, w)| {
            let wid = (idx + 1) as i32;
            WilayahDto {
                id: wid,
                kode: w.kode.to_string(),
                nama: w.nama.to_string(),
                tipe: w.tipe.to_string(),
                lat: w.lat,
                lng: w.lng,
                aktif: true,
                jumlah_isu: 0,
                aliases: w
                    .aliases
                    .iter()
                    .enumerate()
                    .map(|(a_idx, al)| WilayahAliasDto {
                        id: (a_idx + 1) as i32,
                        wilayah_id: wid,
                        alias: normalisasi_alias(al),
                    })
                    .collect(),
            }
        })
        .collect();

    ReferensiWaParser {
        pohon_kategori,
        wilayah,
    }
}

#[test]
fn test_parse_laphar_whatsapp_contoh_nyata_ham_jaksel() {
    use pengamat_jakarta::services::wa_parser::parse_teks_laphar_dengan_referensi;

    let ref_data = buat_referensi_wa_test();

    let teks = "Diskusi Publik “Momentum Peringatan Hari Pembela HAM Internasional dan Hari HAM Internasional”.  Pada tanggal 10 Desember 2026 pukul 13.40 s.d. 15.55 WIB, di Resto Siang Malam, Tebet, Jaksel berlangsung diskusi publik tentang penguatan ruang sipil dan perlindungan pembela HAM, dihadiri 70 orang dengan narasumber Husein Ahmad (Imparsial), Teo Reffelsen (Komite Aksi Solidaritas untuk Munir/KASUM), Sunu Dyantoro (Aliansi Jurnalis Independen/AJI Indonesia), Media Askar Wahyudi (Celios Indonesia) dan Gustika Jusuf (Yayasan Bung Hatta).  Inti penyampaian para narasumber menekankan bahwa penguatan ruang sipil dan perlindungan pembela HAM di Indonesia masih menghadapi ancaman berupa intimidasi dan kekerasan terhadap aktivis, belum tuntasnya kasus pelanggaran HAM, militerisasi ranah sipil, tekanan terhadap kebebasan pers, serta menguatnya dominasi elite politik dan dinasti kekuasaan. Oleh karena itu, diperlukan penegakan hukum yang transparan, pengungkapan kasus HAM secara menyeluruh, pembatasan keterlibatan militer dalam urusan sipil, serta jaminan keamanan dan kebasan berekspresi bagi aktivis, jurnalis, dan masyarakat kritis guna menjaga demokrasi dan ruang sipil.";
    let today = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
    let items = parse_teks_laphar_dengan_referensi(teks, today, &ref_data);

    assert_eq!(items.len(), 1);
    let it = &items[0];
    assert_eq!(
        it.isu_utama,
        "Diskusi Publik “Momentum Peringatan Hari Pembela HAM Internasional dan Hari HAM Internasional”"
    );
    assert_eq!(it.tanggal, NaiveDate::from_ymd_opt(2026, 12, 10).unwrap());
    assert!(it.tanggal_terdeteksi);
    assert_eq!(it.waktu_kejadian.as_deref(), Some("13.40 s.d. 15.55 WIB"));
    assert_eq!(it.wilayah_nama.as_deref(), Some("Jakarta Selatan"));
    assert_eq!(
        it.lokasi_detail.as_deref(),
        Some("Resto Siang Malam, Tebet, Jaksel")
    );
    assert_eq!(it.jumlah_peserta, Some(70));
    assert_eq!(it.kategori_kode.as_deref(), Some("ID"));
    assert_eq!(it.topik.as_deref(), Some("RALA"));
    assert_eq!(it.sub_kategori_kode.as_deref(), Some("ID06"));
    assert_eq!(
        it.tokoh,
        vec![
            "Husein Ahmad",
            "Teo Reffelsen",
            "Sunu Dyantoro",
            "Media Askar Wahyudi",
            "Gustika Jusuf"
        ]
    );
    assert_eq!(
        it.organisasi,
        vec![
            "Imparsial",
            "Komite Aksi Solidaritas untuk Munir/KASUM",
            "Aliansi Jurnalis Independen/AJI Indonesia",
            "Celios Indonesia",
            "Yayasan Bung Hatta"
        ]
    );
    assert_eq!(it.unsur.skor_kelengkapan, 6);
    assert!(it.peringatan_non_strategis.is_none());
    assert!(it.peringatan_duplikat.is_none());

    // Uji deteksi duplikat dalam 1 pesan WA yang ditempel ganda
    let teks_ganda = format!("{teks}\n---\n{teks}");
    let dup_items = parse_teks_laphar_dengan_referensi(&teks_ganda, today, &ref_data);
    assert_eq!(dup_items.len(), 2);
    assert!(dup_items[0].peringatan_duplikat.is_none());
    assert!(dup_items[1].peringatan_duplikat.is_some());
}

#[test]
fn test_parse_laphar_unjuk_rasa_ocr_monas_jakpus() {
    use pengamat_jakarta::services::wa_parser::parse_teks_laphar_dengan_referensi;

    let ref_data = buat_referensi_wa_test();
    let teks = "Unjuk rasa Aliansi Aktivis Jawa Barat di Jakpus. Pada\ntanggal 3 Desember 2026, di Silang Selatan Monas, JI. Medan\nMerdeka Selatan, Kec. Gambir/ Jakpus, dilaksanakan unjuk\nrasa oleh ‡100 orang dari Aliansi Aktivis Jawa Barat, dipimpin\nWanda Vindi Athoriq. Tuntutan: Meminta pengusutan dugaan\npraktik ijon proyek APBD/Indramayú, jual beli jabatan, serta\npenyimpangan dana BQS sebesar Rp56 miliar.";
    let today = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
    let items = parse_teks_laphar_dengan_referensi(teks, today, &ref_data);

    assert_eq!(items.len(), 1);
    let it = &items[0];
    assert_eq!(
        it.isu_utama,
        "Unjuk rasa Aliansi Aktivis Jawa Barat di Jakpus"
    );
    assert_eq!(it.tanggal, NaiveDate::from_ymd_opt(2026, 12, 3).unwrap());
    assert!(it.tanggal_terdeteksi);
    assert_eq!(it.wilayah_nama.as_deref(), Some("Jakarta Pusat"));
    assert_eq!(
        it.lokasi_detail.as_deref(),
        Some("Silang Selatan Monas, JI. Medan Merdeka Selatan, Kec. Gambir/ Jakpus")
    );
    assert_eq!(it.jumlah_peserta, Some(100));
    assert_eq!(it.organisasi, vec!["Aliansi Aktivis Jawa Barat"]);
    assert_eq!(it.tokoh, vec!["Wanda Vindi Athoriq"]);
    assert_eq!(it.kategori_kode.as_deref(), Some("SB"));
    assert_eq!(it.topik.as_deref(), Some("SDM"));
    assert_eq!(it.sub_kategori_kode.as_deref(), Some("SB08"));
    assert_eq!(it.unsur.skor_kelengkapan, 6);
}
