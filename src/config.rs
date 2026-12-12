use crate::error::{AppError, AppResult};
use std::env;

/// Konfigurasi aplikasi yang dimuat dari environment / berkas `.env`.
#[derive(Debug, Clone)]
pub struct AppConfig {
    pub app_host: String,
    pub app_port: u16,
    pub database_url: String,
    pub db_max_connections: u32,
    pub supabase_url: String,
    pub supabase_publishable_key: String,
    pub supabase_jwt_secret: Option<String>,
    pub csrf_secret: String,
    pub cookie_secure: bool,
    pub max_upload_mb: u64,
    pub reject_future_dates: bool,
    pub temp_upload_dir: String,
    pub alert_webhook_url: Option<String>,
    pub telegram_bot_token: Option<String>,
    pub telegram_chat_id: Option<String>,
}

impl AppConfig {
    /// Memuat konfigurasi dari `.env` (jika ada) dan variabel lingkungan sistem.
    pub fn from_env() -> AppResult<Self> {
        let _ = dotenvy::dotenv();

        let database_url = env::var("DATABASE_URL")
            .map_err(|_| AppError::Konfigurasi("DATABASE_URL wajib diisi di .env".into()))?;

        let app_host = env::var("APP_HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
        let app_port = env::var("APP_PORT")
            .unwrap_or_else(|_| "8080".to_string())
            .parse::<u16>()
            .map_err(|_| AppError::Konfigurasi("APP_PORT harus berupa angka port valid".into()))?;

        let db_max_connections = env::var("DB_MAX_CONNECTIONS")
            .unwrap_or_else(|_| "20".to_string())
            .parse::<u32>()
            .map_err(|_| AppError::Konfigurasi("DB_MAX_CONNECTIONS harus berupa angka".into()))?;

        let supabase_url = env::var("SUPABASE_URL").unwrap_or_default();
        let supabase_publishable_key = env::var("SUPABASE_PUBLISHABLE_KEY").unwrap_or_default();
        let supabase_jwt_secret = env::var("SUPABASE_JWT_SECRET")
            .ok()
            .filter(|s| !s.trim().is_empty());

        let csrf_secret = env::var("CSRF_SECRET")
            .unwrap_or_else(|_| "pengamat-jakarta-dev-csrf-secret-ganti-di-produksi".to_string());

        let cookie_secure = env::var("COOKIE_SECURE")
            .map(|v| matches!(v.to_lowercase().as_str(), "true" | "1" | "yes"))
            .unwrap_or(false);

        let max_upload_mb = env::var("MAX_UPLOAD_MB")
            .unwrap_or_else(|_| "50".to_string())
            .parse::<u64>()
            .unwrap_or(50);

        let reject_future_dates = env::var("REJECT_FUTURE_DATES")
            .map(|v| !matches!(v.to_lowercase().as_str(), "false" | "0" | "no"))
            .unwrap_or(true);

        let temp_upload_dir =
            env::var("TEMP_UPLOAD_DIR").unwrap_or_else(|_| "./tmp_uploads".to_string());

        let opt_env = |key: &str| {
            env::var(key)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };

        Ok(Self {
            app_host,
            app_port,
            database_url,
            db_max_connections,
            supabase_url,
            supabase_publishable_key,
            supabase_jwt_secret,
            csrf_secret,
            cookie_secure,
            max_upload_mb,
            reject_future_dates,
            temp_upload_dir,
            alert_webhook_url: opt_env("ALERT_WEBHOOK_URL"),
            telegram_bot_token: opt_env("TELEGRAM_BOT_TOKEN"),
            telegram_chat_id: opt_env("TELEGRAM_CHAT_ID"),
        })
    }
}
