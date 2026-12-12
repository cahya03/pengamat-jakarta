pub mod admin;
pub mod auth;
pub mod dashboard;
pub mod import;
pub mod isu;
pub mod kategori;
pub mod pages;
pub mod peringatan;
pub mod wilayah;

use crate::auth::security::security_middleware;
use crate::state::AppState;
use axum::extract::DefaultBodyLimit;
use axum::http::{header, HeaderValue};
use axum::middleware;
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde_json::json;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

async fn health() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok", "service": "pengamat-jakarta" }))
}

/// Membangun router Axum lengkap (SSR + REST API + Static + Security/CSRF/RateLimit).
pub fn buat_router(state: AppState) -> Router {
    let max_body = (state.config.max_upload_mb as usize) * 1024 * 1024 + (1024 * 1024);

    Router::new()
        .route("/health", get(health))
        .nest_service("/static", ServeDir::new("static"))
        // Halaman SSR (Askama + HTMX + Alpine.js + ECharts + Leaflet)
        .route("/login", get(pages::halaman_login))
        .route("/", get(pages::halaman_dashboard))
        .route("/isu", get(pages::halaman_isu))
        .route("/isu/tabel", get(pages::partial_tabel_isu))
        .route("/import", get(pages::halaman_import))
        .route("/peringatan", get(pages::halaman_peringatan))
        .route(
            "/peringatan/ringkasan-harian",
            get(pages::halaman_ringkasan_cetak),
        )
        .route("/admin/kategori", get(pages::halaman_kategori_admin))
        .route("/admin/aturan", get(pages::halaman_aturan_admin))
        // Auth API
        .route("/auth/login", post(auth::login))
        .route("/auth/refresh", post(auth::refresh_session))
        .route("/auth/logout", post(auth::logout))
        .route("/api/me", get(auth::me))
        // Referensi (read untuk semua peran terautentikasi)
        .route("/api/referensi/kategori", get(kategori::list_pohon_kategori))
        .route("/api/referensi/wilayah", get(wilayah::list_wilayah))
        // Admin Manajemen Kategori & Sub-Kategori
        .route("/api/admin/kategori", post(kategori::create_kategori))
        .route(
            "/api/admin/kategori/urutan",
            patch(kategori::reorder_kategori),
        )
        .route(
            "/api/admin/kategori/ekspor",
            get(kategori::ekspor_kategori_handler),
        )
        .route(
            "/api/admin/kategori/import/preview",
            post(kategori::preview_import_kategori_handler),
        )
        .route(
            "/api/admin/kategori/import/konfirmasi",
            post(kategori::konfirmasi_import_kategori_handler),
        )
        .route(
            "/api/admin/kategori/{id}",
            put(kategori::update_kategori).delete(kategori::delete_kategori),
        )
        .route("/api/admin/sub-kategori", post(kategori::create_sub_kategori))
        .route(
            "/api/admin/sub-kategori/urutan",
            patch(kategori::reorder_sub_kategori),
        )
        .route(
            "/api/admin/sub-kategori/{id}",
            put(kategori::update_sub_kategori).delete(kategori::delete_sub_kategori),
        )
        .route(
            "/api/admin/sub-kategori/{id}/pindah",
            post(kategori::pindah_sub_kategori_handler),
        )
        .route(
            "/api/admin/sub-kategori/{id}/merge/estimasi",
            post(kategori::estimasi_merge_handler),
        )
        .route(
            "/api/admin/sub-kategori/{id}/merge",
            post(kategori::eksekusi_merge_handler),
        )
        .route("/api/admin/jobs/{job_id}", get(kategori::status_job_handler))
        .route(
            "/api/admin/referensi/log",
            get(kategori::list_log_perubahan_referensi),
        )
        // Admin Wilayah Alias
        .route(
            "/api/admin/wilayah/{id}/alias",
            post(wilayah::add_alias_wilayah),
        )
        .route(
            "/api/admin/wilayah/alias/{alias_id}",
            delete(wilayah::remove_alias_wilayah),
        )
        // Data Isu (CRUD, Keyset Pagination, Ekspor, Parser Laphar WA)
        .route("/api/isu", get(isu::list_isu).post(isu::create_isu))
        .route("/api/isu/parse-wa", post(isu::parse_wa_isu))
        .route("/api/isu/simpan-batch", post(isu::simpan_batch_isu))
        .route("/api/isu/ekspor", get(isu::ekspor_isu))
        .route(
            "/api/isu/{no}",
            get(isu::get_isu)
                .put(isu::update_isu)
                .delete(isu::delete_isu),
        )
        // Bulk Import Data Isu
        .route("/api/import/template", get(import::unduh_template))
        .route("/api/import/upload", post(import::upload_isu))
        .route("/api/import/riwayat", get(import::riwayat_import))
        .route(
            "/api/import/{batch_id}/progress",
            get(import::progress_import_sse),
        )
        .route(
            "/api/import/{batch_id}/mapping",
            post(import::mapping_import),
        )
        .route("/api/import/{batch_id}/preview", get(import::preview_import))
        .route(
            "/api/import/{batch_id}/konfirmasi",
            post(import::konfirmasi_import),
        )
        .route(
            "/api/import/{batch_id}/error-report",
            get(import::unduh_error_report),
        )
        .route(
            "/api/import/{batch_id}/rollback",
            post(import::rollback_import),
        )
        // Dashboard Analytics (berbasis agg_harian)
        .route("/api/dashboard/analytics", get(dashboard::get_analytics))
        // Pusat Peringatan & Early Warning
        .route("/api/peringatan", get(peringatan::get_daftar_peringatan))
        .route(
            "/api/peringatan/stream",
            get(peringatan::stream_peringatan_sse),
        )
        .route(
            "/api/peringatan/skor-risiko",
            get(peringatan::get_skor_risiko),
        )
        .route(
            "/api/peringatan/ringkasan-harian",
            get(peringatan::get_ringkasan_harian),
        )
        .route("/api/peringatan/{id}", get(peringatan::get_detail_peringatan))
        .route(
            "/api/peringatan/{id}/status",
            patch(peringatan::update_status_peringatan),
        )
        // Admin Aturan Peringatan, Pengguna & Audit Akses
        .route(
            "/api/admin/aturan-peringatan",
            get(peringatan::list_aturan).post(peringatan::create_aturan),
        )
        .route(
            "/api/admin/aturan-peringatan/{id}",
            put(peringatan::update_aturan).delete(peringatan::delete_aturan),
        )
        .route(
            "/api/admin/early-warning/jalankan",
            post(peringatan::jalankan_early_warning_manual),
        )
        .route(
            "/api/admin/pengguna",
            get(admin::list_pengguna).post(admin::simpan_pengguna),
        )
        .route("/api/admin/pengguna/{id}", put(admin::ubah_pengguna))
        .route("/api/admin/audit-akses", get(admin::list_audit_akses))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security_middleware,
        ))
        .layer(DefaultBodyLimit::max(max_body))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("strict-origin-when-cross-origin"),
        ))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
