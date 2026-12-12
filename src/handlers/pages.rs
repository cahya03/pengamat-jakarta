use crate::auth::security::buat_csrf_token;
use crate::auth::{verifikasi_jwt_dan_muat_user, CurrentUser, Peran};
use crate::db::begin_rls_tx;
use crate::db::repos::{isu_repo, referensi_repo};
use crate::error::{AppError, AppResult};
use crate::handlers::auth::tukar_refresh_token_supabase;
use crate::models::isu::{FilterIsuQuery, IsuViewDto};
use crate::models::peringatan::RingkasanEksekutifHarianDto;
use crate::models::referensi::{KategoriRow, WilayahDto};
use crate::services::early_warning::ambil_ringkasan_eksekutif_harian;
use crate::state::{AppState, CachedSsrReferensi};
use askama::Template;
use axum::extract::{Query, State};
use axum::http::header::{AUTHORIZATION, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{Html, IntoResponse, Redirect, Response};
use chrono::{Duration, NaiveDate, Utc};
use serde::Deserialize;

#[derive(Template)]
#[template(path = "login.html")]
struct LoginTemplate;

#[derive(Template)]
#[template(path = "dashboard.html")]
struct DashboardTemplate {
    page_title: String,
    active_nav: String,
    csrf_token: String,
    user_nama: String,
    user_role: String,
    can_edit_isu: bool,
    is_admin: bool,
    default_dari: String,
    default_sampai: String,
    wilayah_list: Vec<WilayahDto>,
    kategori_list: Vec<KategoriRow>,
}

#[derive(Template)]
#[template(path = "partials/isu_rows.html")]
struct IsuRowsPartialTemplate {
    items: Vec<IsuViewDto>,
    can_edit_isu: bool,
    has_more: bool,
    next_query: String,
}

#[derive(Template)]
#[template(path = "isu.html")]
struct IsuPageTemplate {
    page_title: String,
    active_nav: String,
    csrf_token: String,
    user_nama: String,
    user_role: String,
    can_edit_isu: bool,
    is_admin: bool,
    default_sampai: String,
    wilayah_list: Vec<WilayahDto>,
    q_dari: String,
    q_sampai: String,
    q_wilayah_id: i32,
    q_tokoh: String,
    q_organisasi: String,
    q_keyword: String,
    initial_rows_html: String,
}

#[derive(Template)]
#[template(path = "import.html")]
struct ImportPageTemplate {
    page_title: String,
    active_nav: String,
    csrf_token: String,
    user_nama: String,
    user_role: String,
    can_edit_isu: bool,
    is_admin: bool,
    max_upload_mb: u64,
}

#[derive(Template)]
#[template(path = "kategori_admin.html")]
struct KategoriAdminTemplate {
    page_title: String,
    active_nav: String,
    csrf_token: String,
    user_nama: String,
    user_role: String,
    can_edit_isu: bool,
    is_admin: bool,
}

#[derive(Template)]
#[template(path = "peringatan.html")]
struct PeringatanPageTemplate {
    page_title: String,
    active_nav: String,
    csrf_token: String,
    user_nama: String,
    user_role: String,
    can_edit_isu: bool,
    is_admin: bool,
    can_tindak_lanjut: bool,
    wilayah_list: Vec<WilayahDto>,
}

#[derive(Template)]
#[template(path = "ringkasan_cetak.html")]
struct RingkasanCetakTemplate {
    page_title: String,
    active_nav: String,
    csrf_token: String,
    user_nama: String,
    user_role: String,
    can_edit_isu: bool,
    is_admin: bool,
    ringkasan: RingkasanEksekutifHarianDto,
}

#[derive(Template)]
#[template(path = "aturan_admin.html")]
struct AturanAdminTemplate {
    page_title: String,
    active_nav: String,
    csrf_token: String,
    user_nama: String,
    user_role: String,
    can_edit_isu: bool,
    is_admin: bool,
}

#[derive(Debug, Deserialize, Default)]
pub struct TanggalOptQuery {
    pub tanggal: Option<NaiveDate>,
}

fn ekstrak_token_headers(headers: &HeaderMap) -> Option<String> {
    if let Some(auth_val) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some(t) = auth_val
            .trim()
            .strip_prefix("Bearer ")
            .or_else(|| auth_val.trim().strip_prefix("bearer "))
        {
            if !t.trim().is_empty() {
                return Some(t.trim().to_string());
            }
        }
    }
    if let Some(cookie_str) = headers.get(COOKIE).and_then(|v| v.to_str().ok()) {
        for part in cookie_str.split(';') {
            let mut kv = part.trim().splitn(2, '=');
            if let (Some(k), Some(v)) = (kv.next(), kv.next()) {
                if k.trim() == "sb_access_token" && !v.trim().is_empty() {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

fn ekstrak_cookie_val_headers(headers: &HeaderMap, key: &str) -> Option<String> {
    let cookie_str = headers.get(COOKIE).and_then(|v| v.to_str().ok())?;
    for part in cookie_str.split(';') {
        let mut kv = part.trim().splitn(2, '=');
        if let (Some(k), Some(v)) = (kv.next(), kv.next()) {
            if k.trim() == key && !v.trim().is_empty() {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

async fn coba_muat_user(state: &AppState, headers: &HeaderMap) -> Option<CurrentUser> {
    if let Some(token) = ekstrak_token_headers(headers) {
        if let Ok(u) = verifikasi_jwt_dan_muat_user(state, &token).await {
            return Some(u);
        }
    }
    // Fallback auto-refresh via sb_refresh_token jika access_token hilang/kedaluwarsa
    let rt = ekstrak_cookie_val_headers(headers, "sb_refresh_token")?;
    tukar_refresh_token_supabase(state, &rt)
        .await
        .ok()
        .map(|(u, _, _, _)| u)
}

async fn ambil_ssr_referensi_cached(
    state: &AppState,
    user: &CurrentUser,
) -> AppResult<(Vec<KategoriRow>, Vec<WilayahDto>)> {
    const SSR_REF_TTL: std::time::Duration = std::time::Duration::from_secs(60);
    {
        let guard = state.ssr_ref_cache.read().await;
        if let Some(cached) = guard.as_ref() {
            if cached.cached_at.elapsed() < SSR_REF_TTL {
                return Ok((cached.kategori_aktif.clone(), cached.wilayah_list.clone()));
            }
        }
    }

    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let wilayah_list = referensi_repo::ambil_daftar_wilayah(&mut tx).await?;
    let kategori_aktif = sqlx::query_as::<_, KategoriRow>(
        "SELECT id, kode, nama, urutan, aktif FROM public.ref_kategori WHERE aktif = true ORDER BY urutan ASC",
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut guard = state.ssr_ref_cache.write().await;
    *guard = Some(CachedSsrReferensi {
        kategori_aktif: kategori_aktif.clone(),
        wilayah_list: wilayah_list.clone(),
        cached_at: std::time::Instant::now(),
    });

    Ok((kategori_aktif, wilayah_list))
}

fn render_dengan_csrf<T: Template>(
    tmpl: &T,
    csrf_token: &str,
    cookie_secure: bool,
) -> AppResult<Response> {
    let html = tmpl
        .render()
        .map_err(|e| AppError::Konfigurasi(format!("Gagal merender template SSR: {e}")))?;
    let mut resp = Html(html).into_response();
    let secure_attr = if cookie_secure { "; Secure" } else { "" };
    let cookie_val = format!(
        "csrf_token={csrf_token}; SameSite=Lax; Path=/; Max-Age=86400{secure_attr}"
    );
    if let Ok(hv) = HeaderValue::from_str(&cookie_val) {
        resp.headers_mut().append(SET_COOKIE, hv);
    }
    Ok(resp)
}

pub async fn halaman_login(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Response> {
    if coba_muat_user(&state, &headers).await.is_some() {
        return Ok(Redirect::to("/").into_response());
    }
    let html = LoginTemplate
        .render()
        .map_err(|e| AppError::Konfigurasi(e.to_string()))?;
    Ok(Html(html).into_response())
}

pub async fn halaman_dashboard(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let Some(user) = coba_muat_user(&state, &headers).await else {
        return Ok(Redirect::to("/login").into_response());
    };
    let csrf = buat_csrf_token(user.id, &state.config.csrf_secret);
    let today = Utc::now().date_naive();
    let dari = today - Duration::days(29);

    let (kategori_list, wilayah_list) = ambil_ssr_referensi_cached(&state, &user).await?;

    let tmpl = DashboardTemplate {
        page_title: "Dashboard".into(),
        active_nav: "dashboard".into(),
        csrf_token: csrf.clone(),
        user_nama: user.nama,
        user_role: user.role.as_str().into(),
        can_edit_isu: matches!(user.role, Peran::Admin | Peran::Analis),
        is_admin: user.role == Peran::Admin,
        default_dari: dari.to_string(),
        default_sampai: today.to_string(),
        wilayah_list,
        kategori_list,
    };
    render_dengan_csrf(&tmpl, &csrf, state.config.cookie_secure)
}

fn bangun_next_query(
    filter: &FilterIsuQuery,
    next_tgl: Option<NaiveDate>,
    next_no: Option<i64>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(d) = filter.dari {
        parts.push(format!("dari={d}"));
    }
    if let Some(s) = filter.sampai {
        parts.push(format!("sampai={s}"));
    }
    if let Some(w) = filter.wilayah_id {
        parts.push(format!("wilayah_id={w}"));
    }
    if let Some(k) = filter.kategori_id {
        parts.push(format!("kategori_id={k}"));
    }
    if let Some(ref tp) = filter.topik {
        if !tp.is_empty() {
            parts.push(format!("topik={tp}"));
        }
    }
    if let Some(sk) = filter.sub_kategori_id {
        parts.push(format!("sub_kategori_id={sk}"));
    }
    if let Some(ref tk) = filter.tokoh {
        if !tk.is_empty() {
            parts.push(format!("tokoh={tk}"));
        }
    }
    if let Some(ref org) = filter.organisasi {
        if !org.is_empty() {
            parts.push(format!("organisasi={org}"));
        }
    }
    if let Some(ref q) = filter.q {
        if !q.is_empty() {
            parts.push(format!("q={q}"));
        }
    }
    if let (Some(ct), Some(cn)) = (next_tgl, next_no) {
        parts.push(format!("cursor_tanggal={ct}"));
        parts.push(format!("cursor_no={cn}"));
    }
    parts.join("&")
}

pub async fn partial_tabel_isu(
    user: CurrentUser,
    State(state): State<AppState>,
    Query(filter): Query<FilterIsuQuery>,
) -> AppResult<Response> {
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let list = isu_repo::list_isu_keyset(&mut tx, &filter).await?;
    tx.commit().await?;

    let next_query = bangun_next_query(&filter, list.next_cursor_tanggal, list.next_cursor_no);
    let partial = IsuRowsPartialTemplate {
        items: list.items,
        can_edit_isu: matches!(user.role, Peran::Admin | Peran::Analis),
        has_more: list.has_more,
        next_query,
    };
    let html = partial
        .render()
        .map_err(|e| AppError::Konfigurasi(e.to_string()))?;
    Ok(Html(html).into_response())
}

pub async fn halaman_isu(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(filter): Query<FilterIsuQuery>,
) -> AppResult<Response> {
    let Some(user) = coba_muat_user(&state, &headers).await else {
        return Ok(Redirect::to("/login").into_response());
    };
    let csrf = buat_csrf_token(user.id, &state.config.csrf_secret);
    let today = Utc::now().date_naive();

    let (_, wilayah_list) = ambil_ssr_referensi_cached(&state, &user).await?;
    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let list = isu_repo::list_isu_keyset(&mut tx, &filter).await?;
    tx.commit().await?;

    let can_edit_isu = matches!(user.role, Peran::Admin | Peran::Analis);
    let next_query = bangun_next_query(&filter, list.next_cursor_tanggal, list.next_cursor_no);
    let rows_html = IsuRowsPartialTemplate {
        items: list.items,
        can_edit_isu,
        has_more: list.has_more,
        next_query,
    }
    .render()
    .map_err(|e| AppError::Konfigurasi(e.to_string()))?;

    let tmpl = IsuPageTemplate {
        page_title: "Data Isu".into(),
        active_nav: "isu".into(),
        csrf_token: csrf.clone(),
        user_nama: user.nama,
        user_role: user.role.as_str().into(),
        can_edit_isu,
        is_admin: user.role == Peran::Admin,
        default_sampai: today.to_string(),
        wilayah_list,
        q_dari: filter.dari.map(|d| d.to_string()).unwrap_or_default(),
        q_sampai: filter.sampai.map(|d| d.to_string()).unwrap_or_default(),
        q_wilayah_id: filter.wilayah_id.unwrap_or(0),
        q_tokoh: filter.tokoh.unwrap_or_default(),
        q_organisasi: filter.organisasi.unwrap_or_default(),
        q_keyword: filter.q.unwrap_or_default(),
        initial_rows_html: rows_html,
    };
    render_dengan_csrf(&tmpl, &csrf, state.config.cookie_secure)
}

pub async fn halaman_import(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let Some(user) = coba_muat_user(&state, &headers).await else {
        return Ok(Redirect::to("/login").into_response());
    };
    if !matches!(user.role, Peran::Admin | Peran::Analis) {
        return Err(AppError::AksesDitolak(
            "Halaman Import Data hanya untuk analis dan administrator".into(),
        ));
    }
    let csrf = buat_csrf_token(user.id, &state.config.csrf_secret);
    let tmpl = ImportPageTemplate {
        page_title: "Import Data".into(),
        active_nav: "import".into(),
        csrf_token: csrf.clone(),
        user_nama: user.nama,
        user_role: user.role.as_str().into(),
        can_edit_isu: true,
        is_admin: user.role == Peran::Admin,
        max_upload_mb: state.config.max_upload_mb,
    };
    render_dengan_csrf(&tmpl, &csrf, state.config.cookie_secure)
}

pub async fn halaman_kategori_admin(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let Some(user) = coba_muat_user(&state, &headers).await else {
        return Ok(Redirect::to("/login").into_response());
    };
    if user.role != Peran::Admin {
        return Err(AppError::AksesDitolak(
            "Halaman Kelola Kategori hanya untuk administrator".into(),
        ));
    }
    let csrf = buat_csrf_token(user.id, &state.config.csrf_secret);
    let tmpl = KategoriAdminTemplate {
        page_title: "Kelola Kategori".into(),
        active_nav: "kategori".into(),
        csrf_token: csrf.clone(),
        user_nama: user.nama,
        user_role: user.role.as_str().into(),
        can_edit_isu: true,
        is_admin: true,
    };
    render_dengan_csrf(&tmpl, &csrf, state.config.cookie_secure)
}

pub async fn halaman_peringatan(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let Some(user) = coba_muat_user(&state, &headers).await else {
        return Ok(Redirect::to("/login").into_response());
    };
    let csrf = buat_csrf_token(user.id, &state.config.csrf_secret);
    let (_, wilayah_list) = ambil_ssr_referensi_cached(&state, &user).await?;

    let tmpl = PeringatanPageTemplate {
        page_title: "Pusat Peringatan".into(),
        active_nav: "peringatan".into(),
        csrf_token: csrf.clone(),
        user_nama: user.nama,
        user_role: user.role.as_str().into(),
        can_edit_isu: matches!(user.role, Peran::Admin | Peran::Analis),
        is_admin: user.role == Peran::Admin,
        can_tindak_lanjut: matches!(user.role, Peran::Admin | Peran::Pimpinan),
        wilayah_list,
    };
    render_dengan_csrf(&tmpl, &csrf, state.config.cookie_secure)
}

pub async fn halaman_ringkasan_cetak(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<TanggalOptQuery>,
) -> AppResult<Response> {
    let Some(user) = coba_muat_user(&state, &headers).await else {
        return Ok(Redirect::to("/login").into_response());
    };
    let csrf = buat_csrf_token(user.id, &state.config.csrf_secret);
    let tgl = q.tanggal.unwrap_or_else(|| Utc::now().date_naive());

    let mut tx = begin_rls_tx(&state.pool, user.id, user.role.as_str()).await?;
    let ringkasan = ambil_ringkasan_eksekutif_harian(&mut tx, tgl).await?;
    tx.commit().await?;

    let tmpl = RingkasanCetakTemplate {
        page_title: "Ringkasan Eksekutif Harian".into(),
        active_nav: "peringatan".into(),
        csrf_token: csrf.clone(),
        user_nama: user.nama,
        user_role: user.role.as_str().into(),
        can_edit_isu: matches!(user.role, Peran::Admin | Peran::Analis),
        is_admin: user.role == Peran::Admin,
        ringkasan,
    };
    render_dengan_csrf(&tmpl, &csrf, state.config.cookie_secure)
}

pub async fn halaman_aturan_admin(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let Some(user) = coba_muat_user(&state, &headers).await else {
        return Ok(Redirect::to("/login").into_response());
    };
    if user.role != Peran::Admin {
        return Err(AppError::AksesDitolak(
            "Halaman Pengaturan hanya untuk administrator".into(),
        ));
    }
    let csrf = buat_csrf_token(user.id, &state.config.csrf_secret);
    let tmpl = AturanAdminTemplate {
        page_title: "Aturan & Pengguna".into(),
        active_nav: "aturan".into(),
        csrf_token: csrf.clone(),
        user_nama: user.nama,
        user_role: user.role.as_str().into(),
        can_edit_isu: true,
        is_admin: true,
    };
    render_dengan_csrf(&tmpl, &csrf, state.config.cookie_secure)
}
