use crate::config::AppConfig;
use crate::models::peringatan::PeringatanSseEvent;
use crate::models::referensi::{KategoriRow, KategoriTreeDto, WilayahDto};
use jsonwebtoken::jwk::JwkSet;
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{broadcast, Mutex, RwLock};
use uuid::Uuid;

/// Cache JWKS Supabase di memori agar tidak melakukan request jaringan di setiap permintaan.
#[derive(Debug, Clone)]
pub struct CachedJwks {
    pub jwks: JwkSet,
    pub fetched_at: Instant,
}

/// Cache profil RBAC pengguna (TTL 60 detik) untuk memangkas query auth per request.
#[derive(Debug, Clone)]
pub struct CachedProfil {
    pub email: String,
    pub nama: String,
    pub role: String,
    pub aktif: bool,
    pub cached_at: Instant,
}

/// Cache daftar Bidang & Wilayah untuk halaman SSR (TTL 60 detik).
#[derive(Debug, Clone)]
pub struct CachedSsrReferensi {
    pub kategori_aktif: Vec<KategoriRow>,
    pub wilayah_list: Vec<WilayahDto>,
    pub pohon_kategori: Vec<KategoriTreeDto>,
    pub pohon_kategori_aktif: Vec<KategoriTreeDto>,
    pub cached_at: Instant,
}

/// State bersama seluruh handler Axum.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: Arc<AppConfig>,
    pub http_client: reqwest::Client,
    pub jwks_cache: Arc<RwLock<Option<CachedJwks>>>,
    pub profil_cache: Arc<RwLock<HashMap<Uuid, CachedProfil>>>,
    pub ssr_ref_cache: Arc<RwLock<Option<CachedSsrReferensi>>>,
    pub alert_tx: broadcast::Sender<PeringatanSseEvent>,
    pub rate_limiter: Arc<Mutex<HashMap<String, (Instant, u32)>>>,
}

impl AppState {
    pub fn new(pool: PgPool, config: AppConfig) -> Self {
        let http_client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let (alert_tx, _) = broadcast::channel(256);

        Self {
            pool,
            config: Arc::new(config),
            http_client,
            jwks_cache: Arc::new(RwLock::new(None)),
            profil_cache: Arc::new(RwLock::new(HashMap::new())),
            ssr_ref_cache: Arc::new(RwLock::new(None)),
            alert_tx,
            rate_limiter: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn invalidate_profil(&self, user_id: Option<Uuid>) {
        let mut guard = self.profil_cache.write().await;
        match user_id {
            Some(id) => {
                guard.remove(&id);
            }
            None => guard.clear(),
        }
    }

    pub async fn invalidate_ssr_referensi(&self) {
        *self.ssr_ref_cache.write().await = None;
    }
}
