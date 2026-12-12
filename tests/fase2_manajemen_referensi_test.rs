use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use jsonwebtoken::{encode, EncodingKey, Header};
use serde_json::{json, Value};
use pengamat_jakarta::config::AppConfig;
use pengamat_jakarta::db::{buat_pool, jalankan_migrasi};
use pengamat_jakarta::handlers::buat_router;
use pengamat_jakarta::services::excel_kategori::parse_kategori_xlsx_bytes;
use pengamat_jakarta::services::kategori_merge::jalankan_merge;
use pengamat_jakarta::services::seeder::jalankan_seed;
use pengamat_jakarta::state::AppState;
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

fn buat_test_config(db_url: &str, jwt_secret: &str) -> AppConfig {
    AppConfig {
        app_host: "127.0.0.1".into(),
        app_port: 8080,
        database_url: db_url.to_string(),
        db_max_connections: 5,
        supabase_url: String::new(),
        supabase_publishable_key: String::new(),
        supabase_jwt_secret: Some(jwt_secret.to_string()),
        csrf_secret: "test-csrf".into(),
        cookie_secure: false,
        max_upload_mb: 10,
        reject_future_dates: true,
        temp_upload_dir: "./tmp_uploads".into(),
        alert_webhook_url: None,
        telegram_bot_token: None,
        telegram_chat_id: None,
    }
}

fn buat_multipart_body(boundary: &str, filename: &str, bytes: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/vnd.openxmlformats-officedocument.spreadsheetml.sheet\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

#[tokio::test]
async fn test_fase2_rbac_kategori_view_merge_dan_import_diff() {
    let Ok(db_url) = std::env::var("TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("Lewati uji Fase 2 DB: TEST_DATABASE_URL / DATABASE_URL tidak diset");
        return;
    };

    let jwt_secret = "super-secret-uji-fase2-sigap-intel";
    let pool = buat_pool(&db_url, 5).await.expect("pool");
    jalankan_migrasi(&pool).await.expect("migrasi");
    jalankan_seed(&pool, Path::new("seed/KATEGORI.xlsx"))
        .await
        .expect("seed");

    let admin_id = Uuid::new_v4();
    let analis_id = Uuid::new_v4();
    let pimpinan_id = Uuid::new_v4();

    for (uid, email, role) in [
        (admin_id, format!("adm_{admin_id}@test.local"), "admin"),
        (analis_id, format!("anl_{analis_id}@test.local"), "analis"),
        (
            pimpinan_id,
            format!("pmp_{pimpinan_id}@test.local"),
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
        .expect("insert profil");
    }

    let admin_tok = buat_test_jwt(jwt_secret, admin_id, "adm@test.local", "admin");
    let analis_tok = buat_test_jwt(jwt_secret, analis_id, "anl@test.local", "analis");
    let pimpinan_tok = buat_test_jwt(jwt_secret, pimpinan_id, "pmp@test.local", "pimpinan");

    let app = buat_router(AppState::new(
        pool.clone(),
        buat_test_config(&db_url, jwt_secret),
    ));

    // 1. Cek RBAC: tanpa token -> 401; analis/pimpinan mutasi kategori -> 403; baca -> 200
    let res_no_auth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/referensi/kategori")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_no_auth.status(), StatusCode::UNAUTHORIZED);

    let res_analis_post = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/kategori")
                .header(header::AUTHORIZATION, format!("Bearer {analis_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"kode":"ZZ","nama":"Test"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_analis_post.status(), StatusCode::FORBIDDEN);

    let res_pimpinan_read = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/referensi/wilayah")
                .header(header::AUTHORIZATION, format!("Bearer {pimpinan_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_pimpinan_read.status(), StatusCode::OK);
    let wil_body = res_pimpinan_read
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let wil_json: Vec<Value> = serde_json::from_slice(&wil_body).unwrap();
    assert_eq!(wil_json.len(), 12);

    // 2. Uji ubah nama/kode sub-kategori langsung tercermin di v_isu tanpa update baris isu
    let wil_id: i32 = sqlx::query_scalar("SELECT id FROM public.ref_wilayah LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    let id02_row: (i32, i32, String, String, i32) = sqlx::query_as(
        "SELECT id, kategori_id, kode, nama, urutan FROM public.ref_sub_kategori WHERE kode = 'ID02'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let isu_no: i64 = sqlx::query_scalar(
        "INSERT INTO public.isu (tanggal, wilayah_id, sub_kategori_id, isu_utama) VALUES ('2026-12-01', $1, $2, 'Uji Ref Dinamis') RETURNING no",
    )
    .bind(wil_id)
    .bind(id02_row.0)
    .fetch_one(&pool)
    .await
    .unwrap();

    // Update kode & nama ID02 lewat API
    let res_upd = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/admin/sub-kategori/{}", id02_row.0))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "kode": "ID02-REV",
                        "nama": "RADIKALISME TERBARU",
                        "ruang_lingkup": "Uji dinamis",
                        "urutan": id02_row.4,
                        "bobot_peringatan": 4,
                        "prioritas": true,
                        "aktif": true
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_upd.status(), StatusCode::OK);

    let view_vals: (String, String) = sqlx::query_as(
        "SELECT sub_kategori_kode, sub_kategori FROM public.v_isu WHERE no = $1",
    )
    .bind(isu_no)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(view_vals.0, "ID02-REV");
    assert_eq!(view_vals.1, "RADIKALISME TERBARU");

    // Tolak hapus permanen sub-kategori yang sudah dipakai isu
    let res_del_used = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/admin/sub-kategori/{}", id02_row.0))
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_del_used.status(), StatusCode::CONFLICT);

    // Kembalikan ID02 ke kondisi awal
    sqlx::query("UPDATE public.ref_sub_kategori SET kode = $2, nama = $3 WHERE id = $1")
        .bind(id02_row.0)
        .bind(&id02_row.2)
        .bind(&id02_row.3)
        .execute(&pool)
        .await
        .unwrap();

    // 3. Uji Merge Sub-Kategori bertahap (chunk_size = 2 untuk 5 isu)
    let mrg_src_id: i32 = sqlx::query_scalar(
        "INSERT INTO public.ref_sub_kategori (kategori_id, kode, nama, urutan) VALUES ($1, 'MRG_UJI', 'Sumber Merge Uji', 99) RETURNING id",
    )
    .bind(id02_row.1)
    .fetch_one(&pool)
    .await
    .unwrap();

    let aturan_id: i32 = sqlx::query_scalar(
        "INSERT INTO public.aturan_peringatan (nama, jenis, sub_kategori_ids) VALUES ('Aturan Uji Merge', 'lonjakan_volume', $1) RETURNING id",
    )
    .bind(vec![mrg_src_id])
    .fetch_one(&pool)
    .await
    .unwrap();

    for idx in 1..=5 {
        sqlx::query(
            "INSERT INTO public.isu (tanggal, wilayah_id, sub_kategori_id, isu_utama) VALUES ('2026-12-02', $1, $2, $3)",
        )
        .bind(wil_id)
        .bind(mrg_src_id)
        .bind(format!("Isu merge #{idx}"))
        .execute(&pool)
        .await
        .unwrap();
    }

    let hasil_merge = jalankan_merge(&pool, admin_id, mrg_src_id, id02_row.0, 2)
        .await
        .expect("jalankan_merge");
    assert_eq!(hasil_merge.total_dipindahkan, 5);
    assert!(hasil_merge.sumber_dinonaktifkan);

    let sisa_sumber: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM public.isu WHERE sub_kategori_id = $1")
            .bind(mrg_src_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(sisa_sumber, 0);

    let sumber_aktif: bool =
        sqlx::query_scalar("SELECT aktif FROM public.ref_sub_kategori WHERE id = $1")
            .bind(mrg_src_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!sumber_aktif);

    let perlu_tinjau: bool =
        sqlx::query_scalar("SELECT perlu_ditinjau FROM public.aturan_peringatan WHERE id = $1")
            .bind(aturan_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(perlu_tinjau);

    // 4. Uji Ekspor Kategori -> Format identik dengan KATEGORI.xlsx
    let res_exp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/admin/kategori/ekspor?hanya_aktif=true")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_exp.status(), StatusCode::OK);
    let exp_bytes = res_exp.into_body().collect().await.unwrap().to_bytes();
    let parsed_exp = parse_kategori_xlsx_bytes(&exp_bytes).expect("parse hasil ekspor");
    assert_eq!(parsed_exp.kategori.len(), 5);
    assert_eq!(parsed_exp.sub_kategori.len(), 61);

    // 5. Uji Upload Import Kategori (tambah 1, ubah 1, hilang 1) -> Preview -> Konfirmasi
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("KATEGORI").unwrap();
    for (c, h) in [
        "NO",
        "ID_BIDANG",
        "BIDANG",
        "TOPIK",
        "ID_SUB_TOPIK",
        "SUB_TOPIK",
        "CONTOH_ORGANISASI",
    ]
    .iter()
    .enumerate()
    {
        ws.write_string(0, c as u16, *h).unwrap();
    }
    let mut row_i = 1u32;
    let mut no = 1u32;
    for sub in &parsed_exp.sub_kategori {
        if sub.kode == "HK10" {
            // Hilangkan 1 sub-topik untuk uji diff HilangDiFile
            continue;
        }
        let kat_nama = parsed_exp
            .kategori
            .iter()
            .find(|k| k.kode == sub.kategori_kode)
            .unwrap()
            .nama
            .clone();
        let sub_nama = if sub.kode == "PL01" {
            "Giat Parpol Revisi Uji".to_string()
        } else {
            sub.nama.clone()
        };
        ws.write_number(row_i, 0, no as f64).unwrap();
        ws.write_string(row_i, 1, &sub.kategori_kode).unwrap();
        ws.write_string(row_i, 2, &kat_nama).unwrap();
        ws.write_string(row_i, 3, &sub.topik).unwrap();
        ws.write_string(row_i, 4, &sub.kode).unwrap();
        ws.write_string(row_i, 5, &sub_nama).unwrap();
        ws.write_string(row_i, 6, &sub.ruang_lingkup).unwrap();
        row_i += 1;
        no += 1;
    }
    // Tambah 1 sub-topik baru EK99
    ws.write_number(row_i, 0, no as f64).unwrap();
    ws.write_string(row_i, 1, "EK").unwrap();
    ws.write_string(row_i, 2, "EKONOMI").unwrap();
    ws.write_string(row_i, 3, "MIKRO").unwrap();
    ws.write_string(row_i, 4, "EK99").unwrap();
    ws.write_string(row_i, 5, "Aset Kripto Ilegal Uji").unwrap();
    ws.write_string(row_i, 6, "").unwrap();
    let mod_bytes = wb.save_to_buffer().unwrap();

    let boundary = "----SIGAPTESTBOUNDARY";
    let mp_body = buat_multipart_body(boundary, "KATEGORI_EDIT.xlsx", &mod_bytes);
    let res_prev = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/kategori/import/preview")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_prev.status(), StatusCode::OK);
    let prev_bytes = res_prev.into_body().collect().await.unwrap().to_bytes();
    let prev_json: Value = serde_json::from_slice(&prev_bytes).unwrap();
    assert_eq!(prev_json["jumlah_baru"], 1);
    assert_eq!(prev_json["jumlah_berubah"], 1);
    assert!(prev_json["jumlah_hilang_di_file"].as_u64().unwrap() >= 1);

    // Sebelum konfirmasi, EK99 belum boleh ada di DB
    let ek99_before: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM public.ref_sub_kategori WHERE kode = 'EK99')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!ek99_before);

    let batch_id = prev_json["batch_id"].as_str().unwrap();
    let res_conf = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/kategori/import/konfirmasi")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "batch_id": batch_id,
                        "aksi_hilang": "nonaktifkan"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_conf.status(), StatusCode::OK);

    let ek99_after: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM public.ref_sub_kategori WHERE kode = 'EK99' AND aktif = true)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(ek99_after);

    let hk10_aktif: bool =
        sqlx::query_scalar("SELECT aktif FROM public.ref_sub_kategori WHERE kode = 'HK10'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!hk10_aktif);

    // 6. Tolak file bermakro (.xlsm)
    let mp_xlsm = buat_multipart_body(boundary, "bahaya.xlsm", b"bukan-excel-asli");
    let res_xlsm = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/kategori/import/preview")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(mp_xlsm))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_xlsm.status(), StatusCode::BAD_REQUEST);

    // Cleanup data uji agar DB kembali bersih ke 5 bidang & 61 sub-topik aktif
    sqlx::query("DELETE FROM public.isu WHERE sub_kategori_id = $1 AND tanggal IN ('2026-12-01', '2026-12-02')")
        .bind(id02_row.0)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.aturan_peringatan WHERE id = $1")
        .bind(aturan_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.ref_sub_kategori WHERE kode IN ('MRG_UJI', 'EK99')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE public.ref_sub_kategori SET aktif = true WHERE kode = 'HK10'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE public.ref_sub_kategori SET nama = 'Giat Parpol' WHERE kode = 'PL01'",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("SELECT public.refresh_agg_harian(NULL, NULL)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.import_batch WHERE id = $1")
        .bind(Uuid::parse_str(batch_id).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.profil_pengguna WHERE id = ANY($1)")
        .bind(vec![admin_id, analis_id, pimpinan_id])
        .execute(&pool)
        .await
        .unwrap();
}
