use crate::config::AppConfig;
use crate::models::peringatan::PeringatanSseEvent;
use serde_json::json;
use tokio::sync::broadcast;
use tracing::warn;

/// Menyiarkan daftar peringatan baru ke pelanggan SSE dan kanal webhook/Telegram opsional.
pub async fn siarkan_peringatan(
    alert_tx: &broadcast::Sender<PeringatanSseEvent>,
    http_client: &reqwest::Client,
    config: &AppConfig,
    events: &[PeringatanSseEvent],
) {
    for ev in events {
        let _ = alert_tx.send(ev.clone());

        if let Some(ref webhook_url) = config.alert_webhook_url {
            if let Err(err) = http_client
                .post(webhook_url)
                .json(&json!({
                    "service": "pengamat-jakarta",
                    "event": "early_warning",
                    "data": ev
                }))
                .send()
                .await
            {
                warn!(error = %err, "Gagal mengirim notifikasi webhook early warning");
            }
        }

        if let (Some(ref bot_token), Some(ref chat_id)) =
            (&config.telegram_bot_token, &config.telegram_chat_id)
        {
            let tg_url = format!("https://api.telegram.org/bot{bot_token}/sendMessage");
            let teks = format!(
                "[PENGAMAT-JAKARTA | {} - Skor {}]\n{}\nTanggal: {}",
                ev.level, ev.skor, ev.judul, ev.tanggal
            );
            if let Err(err) = http_client
                .post(&tg_url)
                .json(&json!({
                    "chat_id": chat_id,
                    "text": teks,
                }))
                .send()
                .await
            {
                warn!(error = %err, "Gagal mengirim notifikasi Telegram early warning");
            }
        }
    }
}
