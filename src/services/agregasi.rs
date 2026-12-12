use crate::error::AppResult;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Row, Transaction};

#[derive(Debug, Clone, Serialize)]
pub struct RingkasanDashboardDto {
    pub total_isu: i64,
    pub isu_7_hari_terakhir: i64,
    pub isu_7_hari_sebelumnya: i64,
    pub peringatan_aktif: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct FilterDashboardQuery {
    pub dari: Option<NaiveDate>,
    pub sampai: Option<NaiveDate>,
    pub wilayah_id: Option<i32>,
    pub kategori_id: Option<i32>,
    /// `"harian"`, `"mingguan"`, atau `"bulanan"`
    pub interval: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TitikTrenKategori {
    pub periode: String,
    pub kategori_kode: String,
    pub kategori_nama: String,
    pub jumlah: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemPerbandinganKategori {
    pub kategori_id: i32,
    pub kode: String,
    pub nama: String,
    pub jumlah: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemTopSubKategori {
    pub sub_kategori_id: i32,
    pub kode: String,
    pub nama: String,
    pub kategori_kode: String,
    pub jumlah: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemPetaWilayah {
    pub wilayah_id: i32,
    pub kode: String,
    pub nama: String,
    pub lat: f64,
    pub lng: f64,
    pub jumlah: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelMatriksWilayahKategori {
    pub wilayah_nama: String,
    pub kategori_kode: String,
    pub kategori_nama: String,
    pub jumlah: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemFrekuensi {
    pub label: String,
    pub jumlah: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnalitikDashboardDto {
    pub ringkasan: RingkasanDashboardDto,
    pub tren_kategori: Vec<TitikTrenKategori>,
    pub perbandingan_kategori: Vec<ItemPerbandinganKategori>,
    pub top_sub_kategori: Vec<ItemTopSubKategori>,
    pub peta_wilayah: Vec<ItemPetaWilayah>,
    pub matriks_wilayah_kategori: Vec<SelMatriksWilayahKategori>,
    pub top_tokoh: Vec<ItemFrekuensi>,
    pub top_organisasi: Vec<ItemFrekuensi>,
    pub kata_kunci_populer: Vec<ItemFrekuensi>,
}

/// Menyegarkan tabel `agg_harian` untuk rentang tanggal tertentu (atau penuh jika `None`).
pub async fn refresh_agregasi_rentang(
    pool: &PgPool,
    dari: Option<NaiveDate>,
    sampai: Option<NaiveDate>,
) -> AppResult<()> {
    sqlx::query("SELECT public.refresh_agg_harian($1, $2)")
        .bind(dari)
        .bind(sampai)
        .execute(pool)
        .await?;
    Ok(())
}

/// Mengambil kartu ringkasan dashboard secara cepat dari `agg_harian`.
pub async fn ambil_ringkasan_dashboard(
    tx: &mut Transaction<'_, Postgres>,
    hari_ini: NaiveDate,
    wilayah_id: Option<i32>,
    kategori_id: Option<i32>,
) -> AppResult<RingkasanDashboardDto> {
    let t7_awal = hari_ini - chrono::Duration::days(6);
    let t14_awal = hari_ini - chrono::Duration::days(13);
    let t14_akhir = hari_ini - chrono::Duration::days(7);

    let row = sqlx::query(
        r#"
        SELECT
            COALESCE(SUM(a.jumlah), 0)::BIGINT AS total_isu,
            COALESCE(SUM(CASE WHEN a.tanggal BETWEEN $1 AND $2 THEN a.jumlah ELSE 0 END), 0)::BIGINT AS isu_7_hari,
            COALESCE(SUM(CASE WHEN a.tanggal BETWEEN $3 AND $4 THEN a.jumlah ELSE 0 END), 0)::BIGINT AS isu_7_sebelumnya
        FROM public.agg_harian a
        JOIN public.ref_sub_kategori sk ON sk.id = a.sub_kategori_id
        WHERE ($5::INT IS NULL OR a.wilayah_id = $5)
          AND ($6::INT IS NULL OR sk.kategori_id = $6)
        "#,
    )
    .bind(t7_awal)
    .bind(hari_ini)
    .bind(t14_awal)
    .bind(t14_akhir)
    .bind(wilayah_id)
    .bind(kategori_id)
    .fetch_one(&mut **tx)
    .await?;

    let peringatan_aktif: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM public.peringatan WHERE status IN ('baru', 'ditinjau')",
    )
    .fetch_one(&mut **tx)
    .await?;

    Ok(RingkasanDashboardDto {
        total_isu: row.get("total_isu"),
        isu_7_hari_terakhir: row.get("isu_7_hari"),
        isu_7_hari_sebelumnya: row.get("isu_7_sebelumnya"),
        peringatan_aktif,
    })
}

/// Mengambil seluruh data visualisasi dashboard dalam 1 CTE query terpadu + 1 ts_stat query
/// agar latensi ke Supabase tetap minimal (< 2 round-trip jaringan).
pub async fn ambil_analitik_dashboard(
    tx: &mut Transaction<'_, Postgres>,
    hari_ini: NaiveDate,
    filter: &FilterDashboardQuery,
) -> AppResult<AnalitikDashboardDto> {
    let sampai = filter.sampai.unwrap_or(hari_ini);
    let dari = filter
        .dari
        .unwrap_or_else(|| sampai - chrono::Duration::days(29));
    let t7_awal = sampai - chrono::Duration::days(6);
    let t14_awal = sampai - chrono::Duration::days(13);
    let t14_akhir = sampai - chrono::Duration::days(7);

    let trunc_unit = match filter.interval.as_deref().unwrap_or("harian") {
        "mingguan" => "week",
        "bulanan" => "month",
        _ => "day",
    };

    let cte_sql = format!(
        r#"
        WITH kpi AS (
            SELECT
                COALESCE(SUM(a.jumlah), 0)::BIGINT AS total_isu,
                COALESCE(SUM(CASE WHEN a.tanggal BETWEEN $3 AND $2 THEN a.jumlah ELSE 0 END), 0)::BIGINT AS isu_7_hari,
                COALESCE(SUM(CASE WHEN a.tanggal BETWEEN $4 AND $5 THEN a.jumlah ELSE 0 END), 0)::BIGINT AS isu_7_sebelumnya,
                (SELECT COUNT(*)::BIGINT FROM public.peringatan WHERE status IN ('baru', 'ditinjau')) AS peringatan_aktif
            FROM public.agg_harian a
            JOIN public.ref_sub_kategori sk ON sk.id = a.sub_kategori_id
            WHERE ($6::INT IS NULL OR a.wilayah_id = $6)
              AND ($7::INT IS NULL OR sk.kategori_id = $7)
        ),
        tren_raw AS (
            SELECT
                TO_CHAR(DATE_TRUNC('{trunc_unit}', a.tanggal), 'YYYY-MM-DD') AS periode,
                k.urutan,
                k.kode AS kategori_kode,
                k.nama AS kategori_nama,
                COALESCE(SUM(a.jumlah), 0)::BIGINT AS jumlah
            FROM public.agg_harian a
            JOIN public.ref_sub_kategori sk ON sk.id = a.sub_kategori_id
            JOIN public.ref_kategori k ON k.id = sk.kategori_id
            WHERE a.tanggal BETWEEN $1 AND $2
              AND ($6::INT IS NULL OR a.wilayah_id = $6)
              AND ($7::INT IS NULL OR k.id = $7)
            GROUP BY 1, k.urutan, k.kode, k.nama
        ),
        perb_raw AS (
            SELECT
                k.id AS kategori_id, k.kode, k.nama, k.urutan,
                COALESCE(SUM(a.jumlah), 0)::BIGINT AS jumlah
            FROM public.ref_kategori k
            LEFT JOIN public.ref_sub_kategori sk ON sk.kategori_id = k.id
            LEFT JOIN public.agg_harian a
              ON a.sub_kategori_id = sk.id
             AND a.tanggal BETWEEN $1 AND $2
             AND ($6::INT IS NULL OR a.wilayah_id = $6)
            WHERE k.aktif = true
              AND ($7::INT IS NULL OR k.id = $7)
            GROUP BY k.id, k.kode, k.nama, k.urutan
        ),
        top_sub_raw AS (
            SELECT
                sk.id AS sub_kategori_id, sk.kode, sk.nama, k.kode AS kategori_kode,
                COALESCE(SUM(a.jumlah), 0)::BIGINT AS jumlah
            FROM public.agg_harian a
            JOIN public.ref_sub_kategori sk ON sk.id = a.sub_kategori_id
            JOIN public.ref_kategori k ON k.id = sk.kategori_id
            WHERE a.tanggal BETWEEN $1 AND $2
              AND ($6::INT IS NULL OR a.wilayah_id = $6)
              AND ($7::INT IS NULL OR k.id = $7)
            GROUP BY sk.id, sk.kode, sk.nama, k.kode
            ORDER BY jumlah DESC
            LIMIT 10
        ),
        peta_raw AS (
            SELECT
                w.id AS wilayah_id, w.kode, w.nama, w.lat, w.lng,
                COALESCE(SUM(a.jumlah), 0)::BIGINT AS jumlah
            FROM public.ref_wilayah w
            LEFT JOIN (
                SELECT ag.wilayah_id, ag.jumlah
                FROM public.agg_harian ag
                JOIN public.ref_sub_kategori sk ON sk.id = ag.sub_kategori_id
                WHERE ag.tanggal BETWEEN $1 AND $2
                  AND ($7::INT IS NULL OR sk.kategori_id = $7)
            ) a ON a.wilayah_id = w.id
            WHERE w.aktif = true
              AND ($6::INT IS NULL OR w.id = $6)
            GROUP BY w.id, w.kode, w.nama, w.lat, w.lng
        ),
        matriks_raw AS (
            SELECT
                w.kode AS w_kode,
                w.nama AS wilayah_nama,
                k.urutan AS k_urutan,
                k.kode AS kategori_kode,
                k.nama AS kategori_nama,
                COALESCE(SUM(a.jumlah), 0)::BIGINT AS jumlah
            FROM public.ref_wilayah w
            CROSS JOIN public.ref_kategori k
            LEFT JOIN public.ref_sub_kategori sk ON sk.kategori_id = k.id
            LEFT JOIN public.agg_harian a
              ON a.wilayah_id = w.id
             AND a.sub_kategori_id = sk.id
             AND a.tanggal BETWEEN $1 AND $2
            WHERE w.aktif = true AND k.aktif = true
              AND ($6::INT IS NULL OR w.id = $6)
              AND ($7::INT IS NULL OR k.id = $7)
            GROUP BY w.kode, w.nama, k.urutan, k.kode, k.nama
        ),
        sample_isu AS (
            SELECT i.tokoh, i.organisasi
            FROM public.isu i
            WHERE i.deleted_at IS NULL
              AND i.tanggal BETWEEN $1 AND $2
              AND ($6::INT IS NULL OR i.wilayah_id = $6)
              AND (
                $7::INT IS NULL
                OR i.sub_kategori_id = ANY(
                    ARRAY(SELECT id FROM public.ref_sub_kategori WHERE kategori_id = $7)
                )
              )
            ORDER BY i.tanggal DESC, i.no DESC
            LIMIT 5000
        ),
        tokoh_raw AS (
            SELECT tk AS label, COUNT(*)::BIGINT AS jumlah
            FROM sample_isu s
            CROSS JOIN LATERAL UNNEST(s.tokoh) AS tk
            GROUP BY tk
            ORDER BY jumlah DESC
            LIMIT 10
        ),
        org_raw AS (
            SELECT og AS label, COUNT(*)::BIGINT AS jumlah
            FROM sample_isu s
            CROSS JOIN LATERAL UNNEST(s.organisasi) AS og
            GROUP BY og
            ORDER BY jumlah DESC
            LIMIT 10
        )
        SELECT
            (SELECT total_isu FROM kpi) AS total_isu,
            (SELECT isu_7_hari FROM kpi) AS isu_7_hari,
            (SELECT isu_7_sebelumnya FROM kpi) AS isu_7_sebelumnya,
            (SELECT peringatan_aktif FROM kpi) AS peringatan_aktif,
            COALESCE((
                SELECT jsonb_agg(
                    jsonb_build_object(
                        'periode', t.periode,
                        'kategori_kode', t.kategori_kode,
                        'kategori_nama', t.kategori_nama,
                        'jumlah', t.jumlah
                    ) ORDER BY t.periode ASC, t.urutan ASC
                ) FROM tren_raw t
            ), '[]'::jsonb) AS tren_json,
            COALESCE((
                SELECT jsonb_agg(
                    jsonb_build_object(
                        'kategori_id', p.kategori_id,
                        'kode', p.kode,
                        'nama', p.nama,
                        'jumlah', p.jumlah
                    ) ORDER BY p.urutan ASC
                ) FROM perb_raw p
            ), '[]'::jsonb) AS perb_json,
            COALESCE((
                SELECT jsonb_agg(
                    jsonb_build_object(
                        'sub_kategori_id', ts.sub_kategori_id,
                        'kode', ts.kode,
                        'nama', ts.nama,
                        'kategori_kode', ts.kategori_kode,
                        'jumlah', ts.jumlah
                    ) ORDER BY ts.jumlah DESC
                ) FROM top_sub_raw ts
            ), '[]'::jsonb) AS top_sub_json,
            COALESCE((
                SELECT jsonb_agg(
                    jsonb_build_object(
                        'wilayah_id', pt.wilayah_id,
                        'kode', pt.kode,
                        'nama', pt.nama,
                        'lat', pt.lat,
                        'lng', pt.lng,
                        'jumlah', pt.jumlah
                    ) ORDER BY pt.kode ASC
                ) FROM peta_raw pt
            ), '[]'::jsonb) AS peta_json,
            COALESCE((
                SELECT jsonb_agg(
                    jsonb_build_object(
                        'wilayah_nama', m.wilayah_nama,
                        'kategori_kode', m.kategori_kode,
                        'kategori_nama', m.kategori_nama,
                        'jumlah', m.jumlah
                    ) ORDER BY m.w_kode ASC, m.k_urutan ASC
                ) FROM matriks_raw m
            ), '[]'::jsonb) AS matriks_json,
            COALESCE((
                SELECT jsonb_agg(
                    jsonb_build_object('label', tk.label, 'jumlah', tk.jumlah)
                    ORDER BY tk.jumlah DESC
                ) FROM tokoh_raw tk
            ), '[]'::jsonb) AS tokoh_json,
            COALESCE((
                SELECT jsonb_agg(
                    jsonb_build_object('label', og.label, 'jumlah', og.jumlah)
                    ORDER BY og.jumlah DESC
                ) FROM org_raw og
            ), '[]'::jsonb) AS org_json
        "#
    );

    let main_row = sqlx::query(&cte_sql)
        .bind(dari)
        .bind(sampai)
        .bind(t7_awal)
        .bind(t14_awal)
        .bind(t14_akhir)
        .bind(filter.wilayah_id)
        .bind(filter.kategori_id)
        .fetch_one(&mut **tx)
        .await?;

    let ringkasan = RingkasanDashboardDto {
        total_isu: main_row.get("total_isu"),
        isu_7_hari_terakhir: main_row.get("isu_7_hari"),
        isu_7_hari_sebelumnya: main_row.get("isu_7_sebelumnya"),
        peringatan_aktif: main_row.get("peringatan_aktif"),
    };

    let tren_kategori: Vec<TitikTrenKategori> =
        serde_json::from_value(main_row.get("tren_json")).unwrap_or_default();
    let perbandingan_kategori: Vec<ItemPerbandinganKategori> =
        serde_json::from_value(main_row.get("perb_json")).unwrap_or_default();
    let top_sub_kategori: Vec<ItemTopSubKategori> =
        serde_json::from_value(main_row.get("top_sub_json")).unwrap_or_default();
    let peta_wilayah: Vec<ItemPetaWilayah> =
        serde_json::from_value(main_row.get("peta_json")).unwrap_or_default();
    let matriks_wilayah_kategori: Vec<SelMatriksWilayahKategori> =
        serde_json::from_value(main_row.get("matriks_json")).unwrap_or_default();
    let top_tokoh: Vec<ItemFrekuensi> =
        serde_json::from_value(main_row.get("tokoh_json")).unwrap_or_default();
    let top_organisasi: Vec<ItemFrekuensi> =
        serde_json::from_value(main_row.get("org_json")).unwrap_or_default();

    let kata_rows = sqlx::query(
        r#"
        SELECT word AS label, ndoc::BIGINT AS jumlah
        FROM ts_stat(
            format(
                'SELECT search_tsv FROM public.isu i WHERE i.deleted_at IS NULL AND i.tanggal BETWEEN %L AND %L %s %s ORDER BY i.tanggal DESC, i.no DESC LIMIT 3000',
                $1,
                $2,
                CASE WHEN $3::INT IS NULL THEN '' ELSE format('AND i.wilayah_id = %s', $3) END,
                CASE WHEN $4::INT IS NULL THEN '' ELSE format('AND i.sub_kategori_id IN (SELECT id FROM public.ref_sub_kategori WHERE kategori_id = %s)', $4) END
            )
        )
        WHERE length(word) >= 4
          AND word NOT IN ('yang', 'dan', 'untuk', 'dari', 'pada', 'dalam', 'dengan', 'atas', 'oleh', 'atau', 'akan', 'kota', 'kabupaten', 'jakarta')
        ORDER BY ndoc DESC
        LIMIT 15
        "#,
    )
    .bind(dari)
    .bind(sampai)
    .bind(filter.wilayah_id)
    .bind(filter.kategori_id)
    .fetch_all(&mut **tx)
    .await?;

    let kata_kunci_populer = kata_rows
        .into_iter()
        .map(|r| ItemFrekuensi {
            label: r.get("label"),
            jumlah: r.get("jumlah"),
        })
        .collect();

    Ok(AnalitikDashboardDto {
        ringkasan,
        tren_kategori,
        perbandingan_kategori,
        top_sub_kategori,
        peta_wilayah,
        matriks_wilayah_kategori,
        top_tokoh,
        top_organisasi,
        kata_kunci_populer,
    })
}
