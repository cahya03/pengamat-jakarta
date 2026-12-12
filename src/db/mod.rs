pub mod repos;

use crate::error::AppResult;
use serde_json::json;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{PgPool, Postgres, Transaction};
use std::str::FromStr;
use std::time::Duration;
use uuid::Uuid;

/// Membuat connection pool PostgreSQL/Supabase.
pub async fn buat_pool(database_url: &str, max_connections: u32) -> AppResult<PgPool> {
    let connect_options = PgConnectOptions::from_str(database_url)?
        // Nonaktifkan statement cache berlebih bila melalui Transaction Pooler Supabase (PgBouncer)
        .statement_cache_capacity(0);

    let pool = PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(15))
        .connect_with(connect_options)
        .await?;

    Ok(pool)
}

/// Menjalankan seluruh migrasi SQLx tertanam dari folder `migrations/`.
pub async fn jalankan_migrasi(pool: &PgPool) -> AppResult<()> {
    sqlx::migrate!("./migrations").run(pool).await?;
    Ok(())
}

/// Membuka transaksi PostgreSQL dengan konteks RLS pengguna terautentikasi.
/// Menyetel `SET LOCAL ROLE authenticated` dan `request.jwt.claims` sehingga
/// seluruh kebijakan RLS pada tabel & view `v_isu` ditegakkan langsung oleh PostgreSQL.
pub async fn begin_rls_tx<'a>(
    pool: &'a PgPool,
    user_id: Uuid,
    role: &str,
) -> AppResult<Transaction<'a, Postgres>> {
    let mut tx = pool.begin().await?;
    let claims = json!({
        "sub": user_id.to_string(),
        "role": "authenticated",
        "app_metadata": {
            "sigap_role": role
        }
    })
    .to_string();

    sqlx::query("SET LOCAL ROLE authenticated")
        .execute(&mut *tx)
        .await?;

    sqlx::query("SELECT set_config('request.jwt.claims', $1, true)")
        .bind(claims)
        .execute(&mut *tx)
        .await?;

    Ok(tx)
}
