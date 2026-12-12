use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use jsonwebtoken::{encode, EncodingKey, Header};
use pengamat_jakarta::auth::security::buat_csrf_token;
use pengamat_jakarta::config::AppConfig;
use pengamat_jakarta::db::{buat_pool, jalankan_migrasi};
use pengamat_jakarta::handlers::buat_router;
use pengamat_jakarta::services::seeder::jalankan_seed;
use pengamat_jakarta::state::AppState;
use serde_json::json;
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

#[tokio::test]
async fn test_fase5_ssr_halaman_rbac_anti_xss_dan_csrf() {
    let Ok(db_url) = std::env::var("TEST_DATABASE_URL").or_else(|_| std::env::var("DATABASE_URL"))
    else {
        eprintln!("Lewati uji Fase 5 DB: TEST_DATABASE_URL / DATABASE_URL tidak diset");
        return;
    };

    let jwt_secret = "super-secret-uji-fase5-pengamat-jakarta";
    let csrf_secret = "csrf-secret-uji-fase5";
    let pool = buat_pool(&db_url, 5).await.expect("pool");
    jalankan_migrasi(&pool).await.expect("migrasi");
    jalankan_seed(&pool, Path::new("seed/KATEGORI.xlsx"))
        .await
        .expect("seed");

    let admin_id = Uuid::new_v4();
    let analis_id = Uuid::new_v4();
    let pimpinan_id = Uuid::new_v4();

    for (uid, email, role) in [
        (admin_id, format!("adm5_{admin_id}@test.local"), "admin"),
        (analis_id, format!("anl5_{analis_id}@test.local"), "analis"),
        (
            pimpinan_id,
            format!("pmp5_{pimpinan_id}@test.local"),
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

    let admin_tok = buat_test_jwt(jwt_secret, admin_id, "adm5@test.local", "admin");
    let analis_tok = buat_test_jwt(jwt_secret, analis_id, "anl5@test.local", "analis");
    let pimpinan_tok = buat_test_jwt(jwt_secret, pimpinan_id, "pmp5@test.local", "pimpinan");

    let cfg = AppConfig {
        app_host: "127.0.0.1".into(),
        app_port: 8080,
        database_url: db_url.clone(),
        db_max_connections: 5,
        supabase_url: String::new(),
        supabase_publishable_key: String::new(),
        supabase_jwt_secret: Some(jwt_secret.to_string()),
        csrf_secret: csrf_secret.to_string(),
        cookie_secure: false,
        max_upload_mb: 10,
        reject_future_dates: true,
        temp_upload_dir: "./tmp_uploads".into(),
        alert_webhook_url: None,
        telegram_bot_token: None,
        telegram_chat_id: None,
    };
    let app = buat_router(AppState::new(pool.clone(), cfg));

    // 1. Tanpa login: GET / redirect ke /login; GET /login -> 200 OK
    let res_unauth = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res_unauth.status(), StatusCode::SEE_OTHER);
    assert_eq!(res_unauth.headers().get(header::LOCATION).unwrap(), "/login");

    let res_login = app
        .clone()
        .oneshot(Request::builder().uri("/login").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res_login.status(), StatusCode::OK);
    let login_html = String::from_utf8(
        res_login.into_body().collect().await.unwrap().to_bytes().to_vec(),
    )
    .unwrap();
    assert!(login_html.contains("PENGAMAT-JAKARTA"));

    // 2. Render seluruh halaman SSR utama & cek RBAC halaman
    for uri in [
        "/",
        "/isu",
        "/import",
        "/peringatan",
        "/peringatan/ringkasan-harian",
        "/admin/kategori",
        "/admin/aturan",
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header(header::COOKIE, format!("sb_access_token={admin_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "Admin gagal membuka {uri}");
        assert_eq!(
            res.headers().get(header::X_FRAME_OPTIONS).unwrap(),
            "DENY"
        );
    }

    // Pimpinan ditolak di /import & /admin/kategori; Analis ditolak di /admin/kategori
    for (tok, uri) in [
        (&pimpinan_tok, "/import"),
        (&pimpinan_tok, "/admin/kategori"),
        (&analis_tok, "/admin/kategori"),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header(header::COOKIE, format!("sb_access_token={tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    // 3. Uji Perlindungan CSRF pada sesi Cookie + Anti-XSS pada Askama SSR partial
    let wil_id: i32 = sqlx::query_scalar("SELECT id FROM public.ref_wilayah LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    let sub_id: i32 = sqlx::query_scalar("SELECT id FROM public.ref_sub_kategori LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();

    // Mutasi dengan Cookie TANPA X-CSRF-Token harus ditolak 403
    let res_no_csrf = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/isu")
                .header(header::COOKIE, format!("sb_access_token={analis_tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "tanggal": "2026-12-08",
                        "wilayah_id": wil_id,
                        "sub_kategori_id": sub_id,
                        "isu_utama": "<script>alert('xss')</script> Uji XSS"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_no_csrf.status(), StatusCode::FORBIDDEN);

    // Mutasi dengan Cookie + X-CSRF-Token valid harus berhasil 201
    let csrf_tok = buat_csrf_token(analis_id, csrf_secret);
    let res_with_csrf = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/isu")
                .header(
                    header::COOKIE,
                    format!("sb_access_token={analis_tok}; csrf_token={csrf_tok}"),
                )
                .header("x-csrf-token", &csrf_tok)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "tanggal": "2026-12-08",
                        "wilayah_id": wil_id,
                        "sub_kategori_id": sub_id,
                        "isu_utama": "<script>alert('xss')</script> Uji XSS"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_with_csrf.status(), StatusCode::CREATED);
    let created: serde_json::Value = serde_json::from_slice(
        &res_with_csrf.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    let isu_no = created["no"].as_i64().unwrap();

    // Partial HTMX /isu/tabel harus melakukan HTML-escape pada tag <script>
    let res_partial = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/isu/tabel?q=XSS")
                .header(header::COOKIE, format!("sb_access_token={pimpinan_tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_partial.status(), StatusCode::OK);
    let partial_html = String::from_utf8(
        res_partial
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(!partial_html.contains("<script>alert('xss')</script>"));
    assert!(partial_html.contains("&lt;script&gt;"));

    // 4. Cek aset statis /static/app.css
    let res_css = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/static/app.css")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_css.status(), StatusCode::OK);

    // Cleanup
    sqlx::query("DELETE FROM public.isu WHERE no = $1")
        .bind(isu_no)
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
