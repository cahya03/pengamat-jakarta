use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use thiserror::Error;
use tracing::error;

/// Tipe error utama aplikasi PENGAMAT-JAKARTA.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("Konfigurasi tidak valid: {0}")]
    Konfigurasi(String),

    #[error("Kesalahan database: {0}")]
    Database(#[from] sqlx::Error),

    #[error("Kesalahan migrasi database: {0}")]
    Migrasi(#[from] sqlx::migrate::MigrateError),

    #[error("Gagal membaca/menulis berkas Excel/CSV: {0}")]
    Excel(String),

    #[error("Validasi gagal: {0}")]
    Validasi(String),

    #[error("Autentikasi diperlukan: {0}")]
    TidakTerautentikasi(String),

    #[error("Akses ditolak: {0}")]
    AksesDitolak(String),

    #[error("Data tidak ditemukan: {0}")]
    TidakDitemukan(String),

    #[error("Konflik data: {0}")]
    Konflik(String),

    #[error("Kesalahan I/O: {0}")]
    Io(#[from] std::io::Error),
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, pesan) = match &self {
            AppError::Validasi(msg) | AppError::Excel(msg) => (StatusCode::BAD_REQUEST, msg.clone()),
            AppError::TidakTerautentikasi(msg) => (StatusCode::UNAUTHORIZED, msg.clone()),
            AppError::AksesDitolak(msg) => (StatusCode::FORBIDDEN, msg.clone()),
            AppError::TidakDitemukan(msg) => (StatusCode::NOT_FOUND, msg.clone()),
            AppError::Konflik(msg) => (StatusCode::CONFLICT, msg.clone()),
            AppError::Database(err) => {
                if let Some(db_err) = err.as_database_error() {
                    if db_err.code().as_deref() == Some("23505") {
                        return (
                            StatusCode::CONFLICT,
                            Json(json!({ "error": "Data sudah ada (kode/nama duplikat)" })),
                        )
                            .into_response();
                    }
                    if db_err.code().as_deref() == Some("42501") {
                        return (
                            StatusCode::FORBIDDEN,
                            Json(json!({ "error": "Akses ditolak oleh kebijakan keamanan database (RLS)" })),
                        )
                            .into_response();
                    }
                }
                error!(error = %err, "Kesalahan internal database");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Terjadi kesalahan internal database".to_string(),
                )
            }
            AppError::Konfigurasi(msg) => {
                error!(error = %msg, "Kesalahan konfigurasi");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Kesalahan konfigurasi server".to_string(),
                )
            }
            AppError::Migrasi(err) => {
                error!(error = %err, "Kesalahan migrasi");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Kesalahan migrasi database".to_string(),
                )
            }
            AppError::Io(err) => {
                error!(error = %err, "Kesalahan I/O");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Terjadi kesalahan pemrosesan berkas".to_string(),
                )
            }
        };

        (status, Json(json!({ "error": pesan }))).into_response()
    }
}

pub type AppResult<T> = Result<T, AppError>;
