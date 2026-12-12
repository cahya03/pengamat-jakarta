use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use jsonwebtoken::{encode, EncodingKey, Header};
use pengamat_jakarta::config::AppConfig;
use pengamat_jakarta::db::{buat_pool, jalankan_migrasi};
use pengamat_jakarta::handlers::buat_router;
use pengamat_jakarta::services::early_warning::{hitung_statistik_28_hari, hitung_z_score};
use pengamat_jakarta::services::seeder::jalankan_seed;
use pengamat_jakarta::state::AppState;
use serde_json::{json, Value};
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

#[test]
fn test_statistik_28_hari_dan_z_score() {
    let counts = vec![1i64; 28];
    let (mean, std_dev) = hitung_statistik_28_hari(&counts);
    assert!((mean - 1.0).abs() < 1e-6);
    assert!(std_dev < 1e-6);
    // Baseline datar mean=1, hari ini=6 -> z efektif = 5.0
    let z = hitung_z_score(6, mean, std_dev);
    assert!((z - 5.0).abs() < 1e-6);
}

#[tokio::test]
async fn test_fase4_skenario_lonjakan_id02_3_wilayah_konvergensi_dan_dashboard() {
    let Ok(db_url) = std::env::var("TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("Lewati uji Fase 4 DB: TEST_DATABASE_URL / DATABASE_URL tidak diset");
        return;
    };

    let jwt_secret = "super-secret-uji-fase4-pengamat-jakarta";
    let pool = buat_pool(&db_url, 5).await.expect("pool");
    jalankan_migrasi(&pool).await.expect("migrasi");
    jalankan_seed(&pool, Path::new("seed/KATEGORI.xlsx"))
        .await
        .expect("seed");

    let admin_id = Uuid::new_v4();
    let analis_id = Uuid::new_v4();
    let pimpinan_id = Uuid::new_v4();

    for (uid, email, role) in [
        (admin_id, format!("adm4_{admin_id}@test.local"), "admin"),
        (analis_id, format!("anl4_{analis_id}@test.local"), "analis"),
        (
            pimpinan_id,
            format!("pmp4_{pimpinan_id}@test.local"),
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

    let admin_tok = buat_test_jwt(jwt_secret, admin_id, "adm4@test.local", "admin");
    let analis_tok = buat_test_jwt(jwt_secret, analis_id, "anl4@test.local", "analis");
    let pimpinan_tok = buat_test_jwt(jwt_secret, pimpinan_id, "pmp4@test.local", "pimpinan");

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
        temp_upload_dir: "./tmp_uploads".into(),
        alert_webhook_url: None,
        telegram_bot_token: None,
        telegram_chat_id: None,
    };
    let state = AppState::new(pool.clone(), cfg);
    let mut sse_rx = state.alert_tx.subscribe();
    let app = buat_router(state);

    let batch_marker = Uuid::new_v4();

    let sub_id02: i32 =
        sqlx::query_scalar("SELECT id FROM public.ref_sub_kategori WHERE kode = 'ID02'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let sub_pl03: i32 =
        sqlx::query_scalar("SELECT id FROM public.ref_sub_kategori WHERE kode = 'PL03'")
            .fetch_one(&pool)
            .await
            .unwrap();

    let wil_ids: Vec<i32> = sqlx::query_scalar(
        "SELECT id FROM public.ref_wilayah WHERE nama IN ('Jakarta Pusat', 'Kota Bekasi', 'Kota Depok') ORDER BY nama",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(wil_ids.len(), 3);

    // 1. Siapkan data sintetis: lonjakan ID02 di 3 wilayah pada 2026-12-09 (masing-masing 6 isu) + tokoh berulang
    for &wid in &wil_ids {
        for idx in 1..=6 {
            sqlx::query(
                r#"
                INSERT INTO public.isu (
                    tanggal, wilayah_id, sub_kategori_id, isu_utama, tokoh, tingkat_ancaman, import_batch_id
                )
                VALUES ('2026-12-09', $1, $2, $3, $4, 4, $5)
                "#,
            )
            .bind(wid)
            .bind(sub_id02)
            .bind(format!("Skenario Lonjakan Sintetis ID02 #{idx}"))
            .bind(vec!["Aktor Sintetis Utama".to_string()])
            .bind(batch_marker)
            .execute(&pool)
            .await
            .unwrap();
        }
    }

    // Tambahkan isu PL03 di wilayah pertama untuk menguji konvergensi_kategori (ID02 + PL03)
    for idx in 1..=3 {
        sqlx::query(
            "INSERT INTO public.isu (tanggal, wilayah_id, sub_kategori_id, isu_utama, import_batch_id) VALUES ('2026-12-09', $1, $2, $3, $4)",
        )
        .bind(wil_ids[0])
        .bind(sub_pl03)
        .bind(format!("Demonstrasi Sintetis PL03 #{idx}"))
        .bind(batch_marker)
        .execute(&pool)
        .await
        .unwrap();
    }

    // Buat aturan konvergensi_kategori dinamis lewat API admin
    let res_kat_rule = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/aturan-peringatan")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "nama": "Konvergensi Uji ID02 & PL03",
                        "jenis": "konvergensi_kategori",
                        "sub_kategori_ids": [sub_id02, sub_pl03],
                        "z_waspada": 2.0,
                        "z_siaga": 3.0,
                        "z_awas": 4.0,
                        "min_wilayah": 1,
                        "jendela_jam": 72,
                        "min_kemunculan_tokoh": 3,
                        "bobot_tambahan": 5,
                        "aktif": true
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_kat_rule.status(), StatusCode::CREATED);
    let kat_rule_json: Value = serde_json::from_slice(
        &res_kat_rule
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    let kat_rule_id = kat_rule_json["id"].as_i64().unwrap() as i32;

    // 2. Jalankan evaluasi Early Warning untuk tanggal 2026-12-09
    let res_eval = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/early-warning/jalankan")
                .header(header::AUTHORIZATION, format!("Bearer {admin_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"tanggal":"2026-12-09"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_eval.status(), StatusCode::OK);
    let eval_json: Value =
        serde_json::from_slice(&res_eval.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(
        eval_json["peringatan_baru_atau_diperbarui"]
            .as_u64()
            .unwrap()
            >= 5,
        "Harus menghasilkan lonjakan di 3 wilayah + konvergensi wilayah + konvergensi kategori + tokoh"
    );

    // Pastikan broadcast SSE terkirim
    let first_sse = sse_rx.try_recv().expect("SSE event harus tersiar");
    assert!(!first_sse.judul.is_empty());

    // 3. Periksa daftar peringatan sebagai pimpinan
    let res_list = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/peringatan?dari=2026-12-09&sampai=2026-12-09")
                .header(header::AUTHORIZATION, format!("Bearer {pimpinan_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_list.status(), StatusCode::OK);
    let alerts: Vec<Value> =
        serde_json::from_slice(&res_list.into_body().collect().await.unwrap().to_bytes()).unwrap();

    // Cek lonjakan ID02 & konvergensi wilayah memiliki penjelasan alasan dan daftar no isu pemicu
    let konv_wil = alerts
        .iter()
        .find(|a| a["judul"].as_str().unwrap_or("").contains("Konvergensi Wilayah ID02"))
        .expect("Peringatan Konvergensi Wilayah ID02 harus terbentuk");
    assert!(matches!(
        konv_wil["level"].as_str().unwrap(),
        "SIAGA" | "AWAS"
    ));
    assert!(konv_wil["penjelasan"]
        .as_str()
        .unwrap()
        .contains("muncul serentak"));
    assert!(!konv_wil["isu_nos"].as_array().unwrap().is_empty());

    let alert_id = konv_wil["id"].as_i64().unwrap();

    // 4. Drill-down detail peringatan + tindak lanjut oleh pimpinan (analis ditolak 403)
    let res_detail = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/peringatan/{alert_id}"))
                .header(header::AUTHORIZATION, format!("Bearer {pimpinan_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_detail.status(), StatusCode::OK);
    let detail_json: Value = serde_json::from_slice(
        &res_detail.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert!(!detail_json["isu_pemicu"].as_array().unwrap().is_empty());

    let res_anl_patch = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/peringatan/{alert_id}/status"))
                .header(header::AUTHORIZATION, format!("Bearer {analis_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"status":"ditinjau"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_anl_patch.status(), StatusCode::FORBIDDEN);

    let res_pmp_patch = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/peringatan/{alert_id}/status"))
                .header(header::AUTHORIZATION, format!("Bearer {pimpinan_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"status":"ditindaklanjuti","catatan_tindak_lanjut":"Arahan koordinasi lintas wilayah"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_pmp_patch.status(), StatusCode::OK);

    // 5. Cek Skor Risiko, Ringkasan Eksekutif Harian, dan Analitik Dashboard
    let res_skor = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/peringatan/skor-risiko?tanggal=2026-12-09")
                .header(header::AUTHORIZATION, format!("Bearer {pimpinan_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_skor.status(), StatusCode::OK);

    let res_ringkasan = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/peringatan/ringkasan-harian?tanggal=2026-12-09")
                .header(header::AUTHORIZATION, format!("Bearer {pimpinan_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_ringkasan.status(), StatusCode::OK);

    let res_dash = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/dashboard/analytics?dari=2026-12-01&sampai=2026-12-10")
                .header(header::AUTHORIZATION, format!("Bearer {pimpinan_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_dash.status(), StatusCode::OK);
    let dash_json: Value =
        serde_json::from_slice(&res_dash.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(dash_json["peta_wilayah"].as_array().unwrap().len(), 12);
    assert_eq!(
        dash_json["perbandingan_kategori"].as_array().unwrap().len(),
        5
    );

    // Cleanup data sintetis
    sqlx::query("DELETE FROM public.peringatan WHERE tanggal = '2026-12-09'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.aturan_peringatan WHERE id = $1")
        .bind(kat_rule_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.isu WHERE import_batch_id = $1")
        .bind(batch_marker)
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
