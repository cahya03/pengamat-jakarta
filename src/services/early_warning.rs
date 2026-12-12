use crate::error::AppResult;
use crate::models::peringatan::{
    AturanPeringatanDto, FilterPeringatanQuery, HasilEvaluasiEarlyWarning, PeringatanDto,
    PeringatanSseEvent, RingkasanEksekutifHarianDto, SkorRisikoItemDto,
};
use chrono::{Duration, NaiveDate};
use sqlx::{PgPool, Postgres, QueryBuilder, Row, Transaction};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
struct SubKatMeta {
    kategori_id: i32,
    kategori_nama: String,
    kode: String,
    nama: String,
    bobot_peringatan: i16,
    prioritas: bool,
    aktif: bool,
}

struct PeringatanBaru<'a> {
    tanggal: NaiveDate,
    level: &'a str,
    skor: i16,
    wilayah_id: Option<i32>,
    sub_kategori_id: Option<i32>,
    aturan_id: i32,
    judul: &'a str,
    penjelasan: &'a str,
    isu_nos: &'a [i64],
}

/// Menghitung rata-rata dan simpangan baku populasi dari volume harian selama 28 hari baseline.
pub fn hitung_statistik_28_hari(harian_counts: &[i64]) -> (f64, f64) {
    let n = 28.0_f64;
    let total: i64 = harian_counts.iter().sum();
    let mean = (total as f64) / n;

    let mut sum_sq = 0.0_f64;
    for &c in harian_counts {
        let diff = (c as f64) - mean;
        sum_sq += diff * diff;
    }
    let missing_days = 28usize.saturating_sub(harian_counts.len());
    if missing_days > 0 {
        sum_sq += (missing_days as f64) * (mean * mean);
    }

    let std_dev = (sum_sq / n).sqrt();
    (mean, std_dev)
}

/// Menghitung z-score efektif terhadap baseline 28 hari (dengan penanganan baseline datar).
pub fn hitung_z_score(volume_hari_ini: i64, mean: f64, std_dev: f64) -> f64 {
    let vol = volume_hari_ini as f64;
    if vol <= mean {
        return 0.0;
    }
    if std_dev > 0.05 {
        (vol - mean) / std_dev
    } else {
        // Jika baseline sangat datar (mis. rata-rata 0), gunakan selisih volume langsung
        vol - mean
    }
}

fn tentukan_level_dan_skor(
    z: f64,
    z_waspada: f64,
    z_siaga: f64,
    z_awas: f64,
    prioritas: bool,
    bobot_sub: i16,
    bobot_aturan: i16,
) -> Option<(&'static str, i16)> {
    // Sub-kategori prioritas memakai ambang 25% lebih sensitif
    let faktor = if prioritas { 0.75 } else { 1.0 };
    let ambang_waspada = (z_waspada * faktor).max(1.0);
    let ambang_siaga = (z_siaga * faktor).max(ambang_waspada + 0.5);
    let ambang_awas = (z_awas * faktor).max(ambang_siaga + 0.5);

    if z < ambang_waspada {
        return None;
    }

    let base_level = if z >= ambang_awas {
        "AWAS"
    } else if z >= ambang_siaga {
        "SIAGA"
    } else {
        "WASPADA"
    };

    let base_score: f64 = match base_level {
        "AWAS" => 80.0 + ((z - ambang_awas) * 4.0).min(15.0),
        "SIAGA" => 60.0 + ((z - ambang_siaga) / (ambang_awas - ambang_siaga) * 18.0).min(18.0),
        _ => 40.0 + ((z - ambang_waspada) / (ambang_siaga - ambang_waspada) * 18.0).min(18.0),
    };

    let bonus_bobot = ((bobot_sub.saturating_sub(1)) as f64) * 3.0 + (bobot_aturan as f64);
    let bonus_prioritas = if prioritas { 5.0 } else { 0.0 };
    let skor = (base_score + bonus_bobot + bonus_prioritas)
        .round()
        .clamp(0.0, 100.0) as i16;

    let final_level = if skor >= 80 || base_level == "AWAS" {
        "AWAS"
    } else if skor >= 60 || base_level == "SIAGA" {
        "SIAGA"
    } else {
        "WASPADA"
    };

    Some((final_level, skor))
}

async fn simpan_atau_perbarui_peringatan(pool: &PgPool, p: &PeringatanBaru<'_>) -> AppResult<i64> {
    let existing_id: Option<i64> = sqlx::query_scalar(
        r#"
        SELECT id
        FROM public.peringatan
        WHERE tanggal = $1
          AND aturan_id = $2
          AND wilayah_id IS NOT DISTINCT FROM $3
          AND sub_kategori_id IS NOT DISTINCT FROM $4
          AND judul = $5
          AND status IN ('baru', 'ditinjau')
        LIMIT 1
        "#,
    )
    .bind(p.tanggal)
    .bind(p.aturan_id)
    .bind(p.wilayah_id)
    .bind(p.sub_kategori_id)
    .bind(p.judul)
    .fetch_optional(pool)
    .await?;

    if let Some(id) = existing_id {
        sqlx::query(
            r#"
            UPDATE public.peringatan
            SET level = $2, skor = $3, penjelasan = $4, isu_nos = $5
            WHERE id = $1
            "#,
        )
        .bind(id)
        .bind(p.level)
        .bind(p.skor)
        .bind(p.penjelasan)
        .bind(p.isu_nos)
        .execute(pool)
        .await?;
        Ok(id)
    } else {
        let id: i64 = sqlx::query_scalar(
            r#"
            INSERT INTO public.peringatan (
                tanggal, level, skor, wilayah_id, sub_kategori_id, aturan_id,
                judul, penjelasan, isu_nos, status
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'baru')
            RETURNING id
            "#,
        )
        .bind(p.tanggal)
        .bind(p.level)
        .bind(p.skor)
        .bind(p.wilayah_id)
        .bind(p.sub_kategori_id)
        .bind(p.aturan_id)
        .bind(p.judul)
        .bind(p.penjelasan)
        .bind(p.isu_nos)
        .fetch_one(pool)
        .await?;
        Ok(id)
    }
}

/// Menjalankan evaluasi seluruh aturan Early Warning aktif pada `tanggal_evaluasi`.
/// Sama sekali tidak menulis kode sub-kategori secara hardcode: semua prioritas, bobot,
/// dan daftar sub-kategori yang dipantau dibaca dinamis dari database.
pub async fn evaluasi_early_warning(
    pool: &PgPool,
    tanggal_evaluasi: NaiveDate,
) -> AppResult<HasilEvaluasiEarlyWarning> {
    // Segarkan agregat 30 hari terakhir agar baseline 28 hari + hari evaluasi akurat
    let awal_baseline = tanggal_evaluasi - Duration::days(28);
    let akhir_baseline = tanggal_evaluasi - Duration::days(1);
    sqlx::query("SELECT public.refresh_agg_harian($1, $2)")
        .bind(awal_baseline)
        .bind(tanggal_evaluasi)
        .execute(pool)
        .await?;

    // Muat referensi wilayah & sub-kategori
    let wil_rows = sqlx::query("SELECT id, nama FROM public.ref_wilayah WHERE aktif = true")
        .fetch_all(pool)
        .await?;
    let wil_map: HashMap<i32, String> = wil_rows
        .into_iter()
        .map(|r| (r.get("id"), r.get("nama")))
        .collect();

    let sub_rows = sqlx::query(
        r#"
        SELECT sk.id, sk.kategori_id, k.nama AS kategori_nama, sk.kode, sk.nama,
               sk.bobot_peringatan, sk.prioritas, (sk.aktif AND k.aktif) AS aktif
        FROM public.ref_sub_kategori sk
        JOIN public.ref_kategori k ON k.id = sk.kategori_id
        "#,
    )
    .fetch_all(pool)
    .await?;

    let mut sub_map: HashMap<i32, SubKatMeta> = HashMap::new();
    for r in sub_rows {
        let id: i32 = r.get("id");
        sub_map.insert(
            id,
            SubKatMeta {
                kategori_id: r.get("kategori_id"),
                kategori_nama: r.get("kategori_nama"),
                kode: r.get("kode"),
                nama: r.get("nama"),
                bobot_peringatan: r.get("bobot_peringatan"),
                prioritas: r.get("prioritas"),
                aktif: r.get("aktif"),
            },
        );
    }

    let aturan_list = sqlx::query_as::<_, AturanPeringatanDto>(
        r#"
        SELECT
            id, nama, jenis, sub_kategori_ids,
            z_waspada::FLOAT8 AS z_waspada,
            z_siaga::FLOAT8 AS z_siaga,
            z_awas::FLOAT8 AS z_awas,
            min_wilayah, jendela_jam, min_kemunculan_tokoh,
            bobot_tambahan, aktif, perlu_ditinjau, catatan_tinjauan, updated_at
        FROM public.aturan_peringatan
        WHERE aktif = true
        ORDER BY id ASC
        "#,
    )
    .fetch_all(pool)
    .await?;

    // Muat data agg_harian 28 hari baseline & hari evaluasi
    let agg_baseline_rows = sqlx::query(
        r#"
        SELECT wilayah_id, sub_kategori_id, jumlah
        FROM public.agg_harian
        WHERE tanggal BETWEEN $1 AND $2
        "#,
    )
    .bind(awal_baseline)
    .bind(akhir_baseline)
    .fetch_all(pool)
    .await?;

    let mut baseline_counts: HashMap<(i32, i32), Vec<i64>> = HashMap::new();
    for r in agg_baseline_rows {
        let w: i32 = r.get("wilayah_id");
        let s: i32 = r.get("sub_kategori_id");
        let j: i32 = r.get("jumlah");
        baseline_counts.entry((w, s)).or_default().push(j as i64);
    }

    let agg_today_rows = sqlx::query(
        r#"
        SELECT wilayah_id, sub_kategori_id, jumlah
        FROM public.agg_harian
        WHERE tanggal = $1
        "#,
    )
    .bind(tanggal_evaluasi)
    .fetch_all(pool)
    .await?;

    let mut today_counts: HashMap<(i32, i32), i64> = HashMap::new();
    for r in agg_today_rows {
        today_counts.insert(
            (r.get("wilayah_id"), r.get("sub_kategori_id")),
            r.get::<i32, _>("jumlah") as i64,
        );
    }

    let mut aturan_dievaluasi = 0usize;
    let mut aturan_perlu_ditinjau = 0usize;
    let mut daftar_event = Vec::new();

    for aturan in &aturan_list {
        // Periksa apakah aturan merujuk ke sub-kategori yang sudah nonaktif
        let nonaktif_codes: Vec<String> = aturan
            .sub_kategori_ids
            .iter()
            .filter_map(|id| match sub_map.get(id) {
                Some(m) if !m.aktif => Some(m.kode.clone()),
                None => Some(format!("ID#{id}")),
                _ => None,
            })
            .collect();

        if !nonaktif_codes.is_empty() {
            aturan_perlu_ditinjau += 1;
            let pesan = format!(
                "Merujuk sub-kategori nonaktif/hilang: {}",
                nonaktif_codes.join(", ")
            );
            sqlx::query(
                "UPDATE public.aturan_peringatan SET perlu_ditinjau = true, catatan_tinjauan = $2 WHERE id = $1",
            )
            .bind(aturan.id)
            .bind(&pesan)
            .execute(pool)
            .await?;

            // Jika seluruh sub-kategori rujukan nonaktif, lewati dengan aman tanpa error diam-diam
            let masih_ada_aktif = aturan
                .sub_kategori_ids
                .iter()
                .any(|id| sub_map.get(id).map(|m| m.aktif).unwrap_or(false));
            if !masih_ada_aktif {
                continue;
            }
        }

        aturan_dievaluasi += 1;
        let filter_sub: Option<HashSet<i32>> = if aturan.sub_kategori_ids.is_empty() {
            None
        } else {
            Some(aturan.sub_kategori_ids.iter().copied().collect())
        };

        match aturan.jenis.as_str() {
            "lonjakan_volume" => {
                for (&(wil_id, sub_id), &vol) in &today_counts {
                    if vol < 2 {
                        continue;
                    }
                    if let Some(ref set) = filter_sub {
                        if !set.contains(&sub_id) {
                            continue;
                        }
                    }
                    let Some(sub_meta) = sub_map.get(&sub_id).filter(|m| m.aktif) else {
                        continue;
                    };
                    let Some(wil_nama) = wil_map.get(&wil_id) else {
                        continue;
                    };

                    let hist = baseline_counts
                        .get(&(wil_id, sub_id))
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let (mean, std_dev) = hitung_statistik_28_hari(hist);
                    let z = hitung_z_score(vol, mean, std_dev);

                    let Some((level, skor)) = tentukan_level_dan_skor(
                        z,
                        aturan.z_waspada,
                        aturan.z_siaga,
                        aturan.z_awas,
                        sub_meta.prioritas,
                        sub_meta.bobot_peringatan,
                        aturan.bobot_tambahan,
                    ) else {
                        continue;
                    };

                    let isu_nos: Vec<i64> = sqlx::query_scalar(
                        r#"
                        SELECT no FROM public.isu
                        WHERE tanggal = $1 AND wilayah_id = $2 AND sub_kategori_id = $3 AND deleted_at IS NULL
                        ORDER BY no DESC LIMIT 100
                        "#,
                    )
                    .bind(tanggal_evaluasi)
                    .bind(wil_id)
                    .bind(sub_id)
                    .fetch_all(pool)
                    .await?;

                    let judul = format!(
                        "Lonjakan {} ({}) di {}",
                        sub_meta.kode, sub_meta.nama, wil_nama
                    );
                    let penjelasan = format!(
                        "Terjadi lonjakan {} isu sub-kategori {} - {} di {} pada {} (rata-rata 28 hari: {:.2}/hari, z-score: {:.2}, bobot: {}, prioritas: {}).",
                        vol,
                        sub_meta.kode,
                        sub_meta.nama,
                        wil_nama,
                        tanggal_evaluasi,
                        mean,
                        z,
                        sub_meta.bobot_peringatan,
                        if sub_meta.prioritas { "Ya" } else { "Tidak" }
                    );

                    let id = simpan_atau_perbarui_peringatan(
                        pool,
                        &PeringatanBaru {
                            tanggal: tanggal_evaluasi,
                            level,
                            skor,
                            wilayah_id: Some(wil_id),
                            sub_kategori_id: Some(sub_id),
                            aturan_id: aturan.id,
                            judul: &judul,
                            penjelasan: &penjelasan,
                            isu_nos: &isu_nos,
                        },
                    )
                    .await?;

                    daftar_event.push(PeringatanSseEvent {
                        id,
                        tanggal: tanggal_evaluasi,
                        level: level.to_string(),
                        skor,
                        judul,
                        wilayah: Some(wil_nama.clone()),
                        sub_kategori_kode: Some(sub_meta.kode.clone()),
                    });
                }
            }
            "konvergensi_wilayah" => {
                let hari_jendela = ((aturan.jendela_jam.max(24) as i64) + 23) / 24;
                let tgl_awal = tanggal_evaluasi - Duration::days(hari_jendela - 1);

                let rows = sqlx::query(
                    r#"
                    SELECT
                        sub_kategori_id,
                        ARRAY_AGG(DISTINCT wilayah_id) AS wilayah_ids,
                        COUNT(*)::BIGINT AS total_isu,
                        (ARRAY_AGG(no ORDER BY no DESC))[1:100] AS isu_nos
                    FROM public.isu
                    WHERE deleted_at IS NULL
                      AND tanggal BETWEEN $1 AND $2
                    GROUP BY sub_kategori_id
                    HAVING COUNT(DISTINCT wilayah_id) >= $3
                    "#,
                )
                .bind(tgl_awal)
                .bind(tanggal_evaluasi)
                .bind(aturan.min_wilayah)
                .fetch_all(pool)
                .await?;

                for r in rows {
                    let sub_id: i32 = r.get("sub_kategori_id");
                    if let Some(ref set) = filter_sub {
                        if !set.contains(&sub_id) {
                            continue;
                        }
                    }
                    let Some(sub_meta) = sub_map.get(&sub_id).filter(|m| m.aktif) else {
                        continue;
                    };
                    let wilayah_ids: Vec<i32> = r.get("wilayah_ids");
                    let total_isu: i64 = r.get("total_isu");
                    let isu_nos: Vec<i64> = r.get("isu_nos");

                    let jml_wil = wilayah_ids.len() as i32;
                    let nama_wilayah: Vec<String> = wilayah_ids
                        .iter()
                        .filter_map(|wid| wil_map.get(wid).cloned())
                        .collect();

                    let mut skor: i16 = 45
                        + ((jml_wil - aturan.min_wilayah) as i16 * 8)
                        + (sub_meta.bobot_peringatan * 4)
                        + aturan.bobot_tambahan
                        + if sub_meta.prioritas { 10 } else { 0 }
                        + ((total_isu / 3) as i16).min(15);
                    skor = skor.clamp(40, 100);

                    let level = if skor >= 80 {
                        "AWAS"
                    } else if skor >= 60 {
                        "SIAGA"
                    } else {
                        "WASPADA"
                    };

                    let judul = format!(
                        "Konvergensi Wilayah {} ({}) di {} Kab/Kota",
                        sub_meta.kode, sub_meta.nama, jml_wil
                    );
                    let penjelasan = format!(
                        "Sub-kategori {} - {} muncul serentak di {} wilayah ({}) dengan total {} isu dalam {} jam terakhir ({} s/d {}).",
                        sub_meta.kode,
                        sub_meta.nama,
                        jml_wil,
                        nama_wilayah.join(", "),
                        total_isu,
                        aturan.jendela_jam,
                        tgl_awal,
                        tanggal_evaluasi
                    );

                    let id = simpan_atau_perbarui_peringatan(
                        pool,
                        &PeringatanBaru {
                            tanggal: tanggal_evaluasi,
                            level,
                            skor,
                            wilayah_id: None,
                            sub_kategori_id: Some(sub_id),
                            aturan_id: aturan.id,
                            judul: &judul,
                            penjelasan: &penjelasan,
                            isu_nos: &isu_nos,
                        },
                    )
                    .await?;

                    daftar_event.push(PeringatanSseEvent {
                        id,
                        tanggal: tanggal_evaluasi,
                        level: level.to_string(),
                        skor,
                        judul,
                        wilayah: None,
                        sub_kategori_kode: Some(sub_meta.kode.clone()),
                    });
                }
            }
            "konvergensi_kategori" => {
                // Memantau lonjakan serentak kombinasi sub-kategori yang dikonfigurasi di aturan_peringatan
                if aturan.sub_kategori_ids.len() < 2 {
                    continue;
                }
                let hari_jendela = ((aturan.jendela_jam.max(24) as i64) + 23) / 24;
                let tgl_awal = tanggal_evaluasi - Duration::days(hari_jendela - 1);

                let rows = sqlx::query(
                    r#"
                    SELECT
                        wilayah_id,
                        ARRAY_AGG(DISTINCT sub_kategori_id) AS sub_ids,
                        COUNT(*)::BIGINT AS total_isu,
                        (ARRAY_AGG(no ORDER BY no DESC))[1:100] AS isu_nos
                    FROM public.isu
                    WHERE deleted_at IS NULL
                      AND tanggal BETWEEN $1 AND $2
                      AND sub_kategori_id = ANY($3)
                    GROUP BY wilayah_id
                    HAVING COUNT(DISTINCT sub_kategori_id) >= 2
                    "#,
                )
                .bind(tgl_awal)
                .bind(tanggal_evaluasi)
                .bind(&aturan.sub_kategori_ids)
                .fetch_all(pool)
                .await?;

                for r in rows {
                    let wil_id: i32 = r.get("wilayah_id");
                    let Some(wil_nama) = wil_map.get(&wil_id) else {
                        continue;
                    };
                    let sub_ids: Vec<i32> = r.get("sub_ids");
                    let total_isu: i64 = r.get("total_isu");
                    if total_isu < 4 {
                        continue;
                    }
                    let isu_nos: Vec<i64> = r.get("isu_nos");

                    let mut kat_set = HashSet::new();
                    let mut label_subs = Vec::new();
                    let mut max_bobot = 1i16;
                    let mut ada_prioritas = false;
                    for sid in &sub_ids {
                        if let Some(m) = sub_map.get(sid).filter(|m| m.aktif) {
                            kat_set.insert(m.kategori_id);
                            label_subs.push(format!("{} ({})", m.kode, m.kategori_nama));
                            max_bobot = max_bobot.max(m.bobot_peringatan);
                            ada_prioritas |= m.prioritas;
                        }
                    }
                    if label_subs.len() < 2 {
                        continue;
                    }

                    let skor = (55
                        + (kat_set.len() as i16 * 8)
                        + (max_bobot * 3)
                        + aturan.bobot_tambahan
                        + if ada_prioritas { 10 } else { 0 })
                    .clamp(45, 100);
                    let level = if skor >= 80 {
                        "AWAS"
                    } else if skor >= 60 {
                        "SIAGA"
                    } else {
                        "WASPADA"
                    };

                    let judul = format!(
                        "Konvergensi Lintas Sub-Kategori di {} ({})",
                        wil_nama, aturan.nama
                    );
                    let penjelasan = format!(
                        "Kenaikan bersamaan pada kombinasi sub-kategori [{}] di {} sebanyak {} isu dalam {} jam terakhir.",
                        label_subs.join(", "),
                        wil_nama,
                        total_isu,
                        aturan.jendela_jam
                    );

                    let id = simpan_atau_perbarui_peringatan(
                        pool,
                        &PeringatanBaru {
                            tanggal: tanggal_evaluasi,
                            level,
                            skor,
                            wilayah_id: Some(wil_id),
                            sub_kategori_id: None,
                            aturan_id: aturan.id,
                            judul: &judul,
                            penjelasan: &penjelasan,
                            isu_nos: &isu_nos,
                        },
                    )
                    .await?;

                    daftar_event.push(PeringatanSseEvent {
                        id,
                        tanggal: tanggal_evaluasi,
                        level: level.to_string(),
                        skor,
                        judul,
                        wilayah: Some(wil_nama.clone()),
                        sub_kategori_kode: None,
                    });
                }
            }
            "tokoh_berulang" => {
                let hari_jendela = ((aturan.jendela_jam.max(24) as i64) + 23) / 24;
                let tgl_awal = tanggal_evaluasi - Duration::days(hari_jendela - 1);

                let rows = sqlx::query(
                    r#"
                    SELECT
                        tk AS nama_tokoh,
                        COUNT(*)::BIGINT AS kemunculan,
                        (ARRAY_AGG(i.no ORDER BY i.no DESC))[1:100] AS isu_nos
                    FROM public.isu i
                    JOIN public.ref_sub_kategori sk ON sk.id = i.sub_kategori_id
                    CROSS JOIN LATERAL UNNEST(i.tokoh) AS tk
                    WHERE i.deleted_at IS NULL
                      AND i.tanggal BETWEEN $1 AND $2
                      AND (COALESCE(i.tingkat_ancaman, 0) >= 3 OR sk.prioritas = true)
                    GROUP BY tk
                    HAVING COUNT(*) >= $3
                    ORDER BY COUNT(*) DESC
                    LIMIT 25
                    "#,
                )
                .bind(tgl_awal)
                .bind(tanggal_evaluasi)
                .bind(aturan.min_kemunculan_tokoh as i64)
                .fetch_all(pool)
                .await?;

                for r in rows {
                    let nama_tokoh: String = r.get("nama_tokoh");
                    let kemunculan: i64 = r.get("kemunculan");
                    let isu_nos: Vec<i64> = r.get("isu_nos");

                    let skor = (50 + (kemunculan as i16 * 6) + aturan.bobot_tambahan).clamp(40, 95);
                    let level = if skor >= 80 {
                        "AWAS"
                    } else if skor >= 60 {
                        "SIAGA"
                    } else {
                        "WASPADA"
                    };

                    let judul = format!(
                        "Tokoh Berulang Intensitas Tinggi: {} ({} isu)",
                        nama_tokoh, kemunculan
                    );
                    let penjelasan = format!(
                        "Tokoh '{}' muncul dalam {} isu berintensitas tinggi / sub-topik prioritas selama {} jam terakhir.",
                        nama_tokoh, kemunculan, aturan.jendela_jam
                    );

                    let id = simpan_atau_perbarui_peringatan(
                        pool,
                        &PeringatanBaru {
                            tanggal: tanggal_evaluasi,
                            level,
                            skor,
                            wilayah_id: None,
                            sub_kategori_id: None,
                            aturan_id: aturan.id,
                            judul: &judul,
                            penjelasan: &penjelasan,
                            isu_nos: &isu_nos,
                        },
                    )
                    .await?;

                    daftar_event.push(PeringatanSseEvent {
                        id,
                        tanggal: tanggal_evaluasi,
                        level: level.to_string(),
                        skor,
                        judul,
                        wilayah: None,
                        sub_kategori_kode: None,
                    });
                }
            }
            "organisasi_berulang" => {
                let hari_jendela = ((aturan.jendela_jam.max(24) as i64) + 23) / 24;
                let tgl_awal = tanggal_evaluasi - Duration::days(hari_jendela - 1);

                let rows = sqlx::query(
                    r#"
                    SELECT
                        og AS nama_org,
                        COUNT(*)::BIGINT AS kemunculan,
                        (ARRAY_AGG(i.no ORDER BY i.no DESC))[1:100] AS isu_nos
                    FROM public.isu i
                    JOIN public.ref_sub_kategori sk ON sk.id = i.sub_kategori_id
                    CROSS JOIN LATERAL UNNEST(i.organisasi) AS og
                    WHERE i.deleted_at IS NULL
                      AND i.tanggal BETWEEN $1 AND $2
                      AND (COALESCE(i.tingkat_ancaman, 0) >= 2 OR sk.prioritas = true)
                    GROUP BY og
                    HAVING COUNT(*) >= $3
                    ORDER BY COUNT(*) DESC
                    LIMIT 25
                    "#,
                )
                .bind(tgl_awal)
                .bind(tanggal_evaluasi)
                .bind(aturan.min_kemunculan_tokoh as i64)
                .fetch_all(pool)
                .await?;

                for r in rows {
                    let nama_org: String = r.get("nama_org");
                    let kemunculan: i64 = r.get("kemunculan");
                    let isu_nos: Vec<i64> = r.get("isu_nos");

                    let skor = (50 + (kemunculan as i16 * 6) + aturan.bobot_tambahan).clamp(40, 95);
                    let level = if skor >= 80 {
                        "AWAS"
                    } else if skor >= 60 {
                        "SIAGA"
                    } else {
                        "WASPADA"
                    };

                    let judul = format!(
                        "Organisasi Berulang Intensitas Tinggi: {} ({} isu)",
                        nama_org, kemunculan
                    );
                    let penjelasan = format!(
                        "Organisasi '{}' tercatat dalam {} isu selama {} jam terakhir.",
                        nama_org, kemunculan, aturan.jendela_jam
                    );

                    let id = simpan_atau_perbarui_peringatan(
                        pool,
                        &PeringatanBaru {
                            tanggal: tanggal_evaluasi,
                            level,
                            skor,
                            wilayah_id: None,
                            sub_kategori_id: None,
                            aturan_id: aturan.id,
                            judul: &judul,
                            penjelasan: &penjelasan,
                            isu_nos: &isu_nos,
                        },
                    )
                    .await?;

                    daftar_event.push(PeringatanSseEvent {
                        id,
                        tanggal: tanggal_evaluasi,
                        level: level.to_string(),
                        skor,
                        judul,
                        wilayah: None,
                        sub_kategori_kode: None,
                    });
                }
            }
            _ => {}
        }
    }

    Ok(HasilEvaluasiEarlyWarning {
        tanggal_evaluasi,
        aturan_dievaluasi,
        aturan_perlu_ditinjau,
        peringatan_baru_atau_diperbarui: daftar_event.len(),
        daftar_event,
    })
}

/// Fast-track: langsung memicu peringatan `AWAS` dan siaran SSE/Telegram ketika masuk isu bertingkat ancaman `4 - Kritis`,
/// tanpa menunggu evaluasi terjadwal per jam.
pub async fn picu_fast_track_isu_kritis(
    state: &crate::state::AppState,
    items: &[crate::models::isu::IsuViewDto],
) {
    let mut events = Vec::new();
    for item in items.iter().filter(|i| i.tingkat_ancaman == Some(4)) {
        let judul = format!(
            "[FAST-TRACK KRITIS] [{}] {} di {}",
            item.sub_kategori_kode, item.isu_utama, item.kabupaten_kota
        );
        let penjelasan = format!(
            "Laporan berstatus Ancaman Level 4 (Kritis) pada {} ({}): {} — {}.",
            item.tanggal,
            item.lokasi_detail
                .as_deref()
                .unwrap_or(&item.kabupaten_kota),
            item.topik,
            item.sub_kategori
        );

        let res = sqlx::query_scalar::<_, i64>(
            r#"
            INSERT INTO public.peringatan (
                tanggal, level, skor, wilayah_id, sub_kategori_id, aturan_id,
                judul, penjelasan, isu_nos, status
            )
            VALUES ($1, 'AWAS', 90, $2, $3, NULL, $4, $5, $6, 'baru')
            RETURNING id
            "#,
        )
        .bind(item.tanggal)
        .bind(item.wilayah_id)
        .bind(item.sub_kategori_id)
        .bind(&judul)
        .bind(&penjelasan)
        .bind(vec![item.no])
        .fetch_one(&state.pool)
        .await;

        if let Ok(id) = res {
            events.push(PeringatanSseEvent {
                id,
                tanggal: item.tanggal,
                level: "AWAS".to_string(),
                skor: 90,
                judul,
                wilayah: Some(item.kabupaten_kota.clone()),
                sub_kategori_kode: Some(item.sub_kategori_kode.clone()),
            });
        }
    }

    if !events.is_empty() {
        crate::services::notifier::siarkan_peringatan(
            &state.alert_tx,
            &state.http_client,
            &state.config,
            &events,
        )
        .await;
    }
}

/// Mengambil daftar peringatan dini dengan filter level, status, wilayah, dan rentang tanggal.
pub async fn list_peringatan(
    tx: &mut Transaction<'_, Postgres>,
    filter: &FilterPeringatanQuery,
) -> AppResult<Vec<PeringatanDto>> {
    let limit = filter.limit.unwrap_or(100).clamp(1, 500);
    let mut qb: QueryBuilder<'_, Postgres> = QueryBuilder::new(
        r#"
        SELECT
            p.id, p.tanggal, p.level, p.skor,
            p.wilayah_id, w.nama AS wilayah_nama,
            p.sub_kategori_id, sk.kode AS sub_kategori_kode, sk.nama AS sub_kategori_nama,
            p.aturan_id, a.nama AS aturan_nama,
            p.judul, p.penjelasan, p.isu_nos, p.status,
            p.catatan_tindak_lanjut, p.ditangani_oleh, p.created_at, p.updated_at
        FROM public.peringatan p
        LEFT JOIN public.ref_wilayah w ON w.id = p.wilayah_id
        LEFT JOIN public.ref_sub_kategori sk ON sk.id = p.sub_kategori_id
        LEFT JOIN public.aturan_peringatan a ON a.id = p.aturan_id
        WHERE 1=1
        "#,
    );

    if let Some(ref lvl) = filter.level {
        if !lvl.trim().is_empty() {
            qb.push(" AND p.level = ").push_bind(lvl.to_uppercase());
        }
    }
    if let Some(ref st) = filter.status {
        if !st.trim().is_empty() {
            qb.push(" AND p.status = ").push_bind(st.to_lowercase());
        }
    }
    if let Some(wid) = filter.wilayah_id {
        qb.push(" AND p.wilayah_id = ").push_bind(wid);
    }
    if let Some(dari) = filter.dari {
        qb.push(" AND p.tanggal >= ").push_bind(dari);
    }
    if let Some(sampai) = filter.sampai {
        qb.push(" AND p.tanggal <= ").push_bind(sampai);
    }

    qb.push(" ORDER BY p.skor DESC, p.created_at DESC LIMIT ")
        .push_bind(limit);

    let rows = qb
        .build_query_as::<PeringatanDto>()
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows)
}

/// Menghitung skor risiko gabungan 0-100 & level (NORMAL/WASPADA/SIAGA/AWAS) per wilayah dan sub-kategori.
pub async fn hitung_matriks_skor_risiko(
    tx: &mut Transaction<'_, Postgres>,
    tanggal: NaiveDate,
) -> AppResult<Vec<SkorRisikoItemDto>> {
    let awal = tanggal - Duration::days(28);
    let akhir = tanggal - Duration::days(1);

    let base_rows = sqlx::query(
        "SELECT wilayah_id, sub_kategori_id, jumlah FROM public.agg_harian WHERE tanggal BETWEEN $1 AND $2",
    )
    .bind(awal)
    .bind(akhir)
    .fetch_all(&mut **tx)
    .await?;

    let mut base_map: HashMap<(i32, i32), Vec<i64>> = HashMap::new();
    for r in base_rows {
        base_map
            .entry((r.get("wilayah_id"), r.get("sub_kategori_id")))
            .or_default()
            .push(r.get::<i32, _>("jumlah") as i64);
    }

    let today_rows = sqlx::query(
        r#"
        SELECT
            a.wilayah_id, w.nama AS wilayah_nama,
            a.sub_kategori_id, sk.kode AS sub_kode, sk.nama AS sub_nama,
            sk.prioritas, sk.bobot_peringatan,
            a.jumlah
        FROM public.agg_harian a
        JOIN public.ref_wilayah w ON w.id = a.wilayah_id
        JOIN public.ref_sub_kategori sk ON sk.id = a.sub_kategori_id
        WHERE a.tanggal = $1 AND a.jumlah > 0
        ORDER BY a.jumlah DESC
        "#,
    )
    .bind(tanggal)
    .fetch_all(&mut **tx)
    .await?;

    let mut out = Vec::with_capacity(today_rows.len());
    for r in today_rows {
        let wid: i32 = r.get("wilayah_id");
        let sid: i32 = r.get("sub_kategori_id");
        let vol = r.get::<i32, _>("jumlah") as i64;
        let prioritas: bool = r.get("prioritas");
        let bobot: i16 = r.get("bobot_peringatan");

        let hist = base_map.get(&(wid, sid)).map(Vec::as_slice).unwrap_or(&[]);
        let (mean, std_dev) = hitung_statistik_28_hari(hist);
        let z = hitung_z_score(vol, mean, std_dev);

        let (level, skor) = if vol >= 2 {
            tentukan_level_dan_skor(z, 2.0, 3.0, 4.0, prioritas, bobot, 0)
                .unwrap_or(("NORMAL", ((z * 15.0).round() as i16).clamp(5, 39)))
        } else {
            ("NORMAL", 10)
        };

        out.push(SkorRisikoItemDto {
            wilayah_id: wid,
            wilayah_nama: r.get("wilayah_nama"),
            sub_kategori_id: sid,
            sub_kategori_kode: r.get("sub_kode"),
            sub_kategori_nama: r.get("sub_nama"),
            volume_hari_ini: vol,
            rata_28_hari: (mean * 100.0).round() / 100.0,
            z_score: (z * 100.0).round() / 100.0,
            skor,
            level: level.to_string(),
        });
    }

    out.sort_by_key(|a| std::cmp::Reverse(a.skor));
    Ok(out)
}

/// Menyusun data Ringkasan Eksekutif Harian siap cetak/PDF bagi pimpinan.
pub async fn ambil_ringkasan_eksekutif_harian(
    tx: &mut Transaction<'_, Postgres>,
    tanggal: NaiveDate,
) -> AppResult<RingkasanEksekutifHarianDto> {
    let t7 = tanggal - Duration::days(6);

    let counts = sqlx::query(
        r#"
        SELECT
            COALESCE(SUM(CASE WHEN tanggal = $1 THEN jumlah ELSE 0 END), 0)::BIGINT AS hari_ini,
            COALESCE(SUM(CASE WHEN tanggal BETWEEN $2 AND $1 THEN jumlah ELSE 0 END), 0)::BIGINT AS tujuh_hari
        FROM public.agg_harian
        "#,
    )
    .bind(tanggal)
    .bind(t7)
    .fetch_one(&mut **tx)
    .await?;

    let alert_counts = sqlx::query(
        r#"
        SELECT
            COALESCE(SUM(CASE WHEN level = 'AWAS' THEN 1 ELSE 0 END), 0)::BIGINT AS awas,
            COALESCE(SUM(CASE WHEN level = 'SIAGA' THEN 1 ELSE 0 END), 0)::BIGINT AS siaga,
            COALESCE(SUM(CASE WHEN level = 'WASPADA' THEN 1 ELSE 0 END), 0)::BIGINT AS waspada
        FROM public.peringatan
        WHERE status IN ('baru', 'ditinjau')
        "#,
    )
    .fetch_one(&mut **tx)
    .await?;

    let utama = list_peringatan(
        tx,
        &FilterPeringatanQuery {
            dari: Some(t7),
            sampai: Some(tanggal),
            limit: Some(15),
            ..Default::default()
        },
    )
    .await?;

    let top_wil_rows = sqlx::query(
        r#"
        SELECT w.nama, COALESCE(SUM(a.jumlah), 0)::BIGINT AS jml
        FROM public.agg_harian a
        JOIN public.ref_wilayah w ON w.id = a.wilayah_id
        WHERE a.tanggal BETWEEN $1 AND $2
        GROUP BY w.nama
        ORDER BY jml DESC
        LIMIT 5
        "#,
    )
    .bind(t7)
    .bind(tanggal)
    .fetch_all(&mut **tx)
    .await?;

    let top_sub_rows = sqlx::query(
        r#"
        SELECT sk.kode, sk.nama, COALESCE(SUM(a.jumlah), 0)::BIGINT AS jml
        FROM public.agg_harian a
        JOIN public.ref_sub_kategori sk ON sk.id = a.sub_kategori_id
        WHERE a.tanggal BETWEEN $1 AND $2
        GROUP BY sk.kode, sk.nama
        ORDER BY jml DESC
        LIMIT 5
        "#,
    )
    .bind(t7)
    .bind(tanggal)
    .fetch_all(&mut **tx)
    .await?;

    Ok(RingkasanEksekutifHarianDto {
        tanggal,
        total_isu_hari_ini: counts.get("hari_ini"),
        total_isu_7_hari: counts.get("tujuh_hari"),
        peringatan_aktif_awas: alert_counts.get("awas"),
        peringatan_aktif_siaga: alert_counts.get("siaga"),
        peringatan_aktif_waspada: alert_counts.get("waspada"),
        daftar_peringatan_utama: utama,
        top_wilayah: top_wil_rows
            .into_iter()
            .map(|r| (r.get("nama"), r.get("jml")))
            .collect(),
        top_sub_kategori: top_sub_rows
            .into_iter()
            .map(|r| (r.get("kode"), r.get("nama"), r.get("jml")))
            .collect(),
    })
}
