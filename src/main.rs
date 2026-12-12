use anyhow::{Context, Result};
use pengamat_jakarta::config::AppConfig;
use pengamat_jakarta::db::{buat_pool, jalankan_migrasi};
use pengamat_jakarta::handlers::buat_router;
use pengamat_jakarta::jobs::scheduler::mulai_scheduler_early_warning;
use pengamat_jakarta::services::excel_kategori::parse_kategori_xlsx;
use pengamat_jakarta::services::seeder::{
    generate_dummy_isu, jalankan_seed, tulis_seed_kategori_xlsx_default,
};
use pengamat_jakarta::state::AppState;
use std::net::SocketAddr;
use std::path::Path;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let args: Vec<String> = std::env::args().collect();
    let command = args.get(1).map(String::as_str).unwrap_or("serve");

    match command {
        "write-seed-file" => {
            let path = Path::new("seed/KATEGORI.xlsx");
            tulis_seed_kategori_xlsx_default(path)
                .context("Gagal menulis berkas seed/KATEGORI.xlsx")?;
            let parsed = parse_kategori_xlsx(path)
                .context("Gagal memverifikasi berkas seed/KATEGORI.xlsx yang baru ditulis")?;
            info!(
                kategori = parsed.kategori.len(),
                sub_kategori = parsed.sub_kategori.len(),
                "Berkas seed/KATEGORI.xlsx berhasil diperbarui dan diverifikasi"
            );
            Ok(())
        }
        "verify-seed-file" => {
            let path = Path::new("seed/KATEGORI.xlsx");
            let parsed = parse_kategori_xlsx(path)
                .context("Gagal memverifikasi berkas seed/KATEGORI.xlsx")?;
            info!(
                kategori = parsed.kategori.len(),
                sub_kategori = parsed.sub_kategori.len(),
                "Berkas seed/KATEGORI.xlsx valid"
            );
            Ok(())
        }
        "migrate" => {
            let cfg = AppConfig::from_env()?;
            let pool = buat_pool(&cfg.database_url, cfg.db_max_connections).await?;
            jalankan_migrasi(&pool).await?;
            info!("Seluruh migrasi database berhasil diterapkan");
            Ok(())
        }
        "seed" => {
            let cfg = AppConfig::from_env()?;
            let pool = buat_pool(&cfg.database_url, cfg.db_max_connections).await?;
            jalankan_migrasi(&pool).await?;
            let summary = jalankan_seed(&pool, Path::new("seed/KATEGORI.xlsx")).await?;
            info!(
                kategori = summary.jumlah_kategori,
                sub_kategori = summary.jumlah_sub_kategori,
                wilayah = summary.jumlah_wilayah,
                alias_wilayah = summary.jumlah_alias_wilayah,
                "Migrasi dan seed database selesai"
            );
            Ok(())
        }
        "register-profil" => {
            let uuid_str = args
                .get(2)
                .context("Gunakan: register-profil <uuid> <email> <nama> <admin|analis|pimpinan>")?;
            let email = args.get(3).context("Email wajib diisi")?;
            let nama = args.get(4).context("Nama wajib diisi")?;
            let role = args.get(5).context("Role wajib diisi (admin/analis/pimpinan)")?;
            let uid = uuid::Uuid::parse_str(uuid_str).context("Format UUID tidak valid")?;

            let cfg = AppConfig::from_env()?;
            let pool = buat_pool(&cfg.database_url, cfg.db_max_connections).await?;
            sqlx::query(
                r#"
                INSERT INTO public.profil_pengguna (id, email, nama, role, aktif)
                VALUES ($1, $2, $3, $4, true)
                ON CONFLICT (id) DO UPDATE SET email = EXCLUDED.email, nama = EXCLUDED.nama, role = EXCLUDED.role, aktif = true
                "#,
            )
            .bind(uid)
            .bind(email)
            .bind(nama)
            .bind(role)
            .execute(&pool)
            .await?;
            info!(%uid, email, role, "Profil pengguna berhasil didaftarkan");
            Ok(())
        }
        "generate-dummy" => {
            let jumlah: usize = args
                .get(2)
                .and_then(|s| s.parse().ok())
                .unwrap_or(50_000);
            let cfg = AppConfig::from_env()?;
            let pool = buat_pool(&cfg.database_url, cfg.db_max_connections).await?;
            jalankan_migrasi(&pool).await?;
            let _ = jalankan_seed(&pool, Path::new("seed/KATEGORI.xlsx")).await?;
            let today = chrono::Utc::now().date_naive();
            let batch_id = generate_dummy_isu(&pool, jumlah, today).await?;
            info!(jumlah, %batch_id, "Data dummy berhasil dibuat dan agregat diperbarui");
            Ok(())
        }
        "serve" => {
            let cfg = AppConfig::from_env()?;
            let pool = buat_pool(&cfg.database_url, cfg.db_max_connections).await?;
            jalankan_migrasi(&pool).await?;
            let addr: SocketAddr = format!("{}:{}", cfg.app_host, cfg.app_port)
                .parse()
                .context("APP_HOST / APP_PORT tidak valid")?;
            let state = AppState::new(pool, cfg);
            mulai_scheduler_early_warning(state.clone());
            let app = buat_router(state);
            let listener = tokio::net::TcpListener::bind(addr).await?;
            info!(%addr, "Server PENGAMAT-JAKARTA berjalan");
            axum::serve(listener, app).await?;
            Ok(())
        }
        _ => {
            println!("PENGAMAT-JAKARTA CLI");
            println!("Penggunaan:");
            println!("  cargo run -- serve              Jalankan server HTTP Axum (default)");
            println!("  cargo run -- verify-seed-file   Validasi parsing seed/KATEGORI.xlsx");
            println!("  cargo run -- migrate            Jalankan migrasi SQLx ke DATABASE_URL");
            println!("  cargo run -- seed               Jalankan migrasi + seed kategori & 12 wilayah Jadetabek");
            println!("  cargo run -- register-profil <uuid> <email> <nama> <role>");
            println!("  cargo run -- generate-dummy [jumlah]   Buat data dummy realistis (default 50000)");
            Ok(())
        }
    }
}
