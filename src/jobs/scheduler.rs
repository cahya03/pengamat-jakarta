use crate::services::early_warning::evaluasi_early_warning;
use crate::services::notifier::siarkan_peringatan;
use crate::state::AppState;
use chrono::Utc;
use std::time::Duration;
use tracing::{error, info};

/// Menjalankan scheduler background tiap 1 jam untuk mengevaluasi Early Warning & menyegarkan agregat.
pub fn mulai_scheduler_early_warning(state: AppState) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3600));
        // Lewati tick pertama instan agar startup server tidak terhambat
        interval.tick().await;

        loop {
            interval.tick().await;
            let today = Utc::now().date_naive();
            match evaluasi_early_warning(&state.pool, today).await {
                Ok(hasil) => {
                    info!(
                        tanggal = %hasil.tanggal_evaluasi,
                        peringatan = hasil.peringatan_baru_atau_diperbarui,
                        "Evaluasi terjadwal Early Warning selesai"
                    );
                    if !hasil.daftar_event.is_empty() {
                        siarkan_peringatan(
                            &state.alert_tx,
                            &state.http_client,
                            &state.config,
                            &hasil.daftar_event,
                        )
                        .await;
                    }
                }
                Err(err) => {
                    error!(error = %err, "Gagal menjalankan evaluasi terjadwal Early Warning");
                }
            }
        }
    });
}
