use crate::error::{AppError, AppResult};
use crate::models::referensi::{
    BuatKategoriReq, BuatSubKategoriReq, KategoriRow, KategoriTreeDto, SubKategoriDto,
    UbahKategoriReq, UbahSubKategoriReq, WilayahAliasDto, WilayahDto,
};
use crate::services::excel_kategori::normalisasi_spasi;
use crate::services::wilayah_seed::normalisasi_alias;
use serde_json::{json, Value};
use sqlx::{Postgres, Row, Transaction};
use std::collections::HashMap;
use uuid::Uuid;

/// Mencatat perubahan referensi ke `ref_perubahan_log`.
pub async fn catat_perubahan_log(
    tx: &mut Transaction<'_, Postgres>,
    entitas: &str,
    entitas_id: i32,
    aksi: &str,
    data_lama: Option<Value>,
    data_baru: Option<Value>,
    oleh: Uuid,
) -> AppResult<()> {
    sqlx::query(
        r#"
        INSERT INTO public.ref_perubahan_log (entitas, entitas_id, aksi, data_lama, data_baru, oleh)
        VALUES ($1, $2, $3, $4, $5, $6)
        "#,
    )
    .bind(entitas)
    .bind(entitas_id)
    .bind(aksi)
    .bind(data_lama)
    .bind(data_baru)
    .bind(oleh)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Menandai aturan peringatan yang merujuk sub-kategori tertentu agar ditinjau admin.
pub async fn tandai_aturan_perlu_ditinjau(
    tx: &mut Transaction<'_, Postgres>,
    sub_kategori_id: i32,
    alasan: &str,
) -> AppResult<()> {
    sqlx::query(
        r#"
        UPDATE public.aturan_peringatan
        SET perlu_ditinjau = true,
            catatan_tinjauan = CASE
                WHEN catatan_tinjauan IS NULL OR catatan_tinjauan = '' THEN $2
                ELSE catatan_tinjauan || '; ' || $2
            END
        WHERE $1 = ANY(sub_kategori_ids)
        "#,
    )
    .bind(sub_kategori_id)
    .bind(alasan)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Mengambil pohon kategori -> sub-kategori beserta jumlah isu dan filter pencarian/status.
pub async fn ambil_pohon_kategori(
    tx: &mut Transaction<'_, Postgres>,
    q: Option<&str>,
    status: Option<&str>,
) -> AppResult<Vec<KategoriTreeDto>> {
    let filter_aktif: Option<bool> = match status.unwrap_or("semua") {
        "aktif" => Some(true),
        "nonaktif" => Some(false),
        _ => None,
    };
    let q_clean = q.map(normalisasi_spasi).filter(|s| !s.is_empty());
    let q_lower = q_clean.as_deref().map(|s| s.to_lowercase());

    let kat_rows = sqlx::query_as::<_, KategoriRow>(
        r#"
        SELECT id, kode, nama, urutan, aktif
        FROM public.ref_kategori
        ORDER BY urutan ASC, id ASC
        "#,
    )
    .fetch_all(&mut **tx)
    .await?;

    let sub_rows = sqlx::query_as::<_, SubKategoriDto>(
        r#"
        SELECT
            sk.id,
            sk.kategori_id,
            sk.kode,
            sk.topik,
            sk.nama,
            sk.ruang_lingkup,
            sk.urutan,
            sk.bobot_peringatan,
            sk.prioritas,
            sk.aktif,
            COALESCE(cnt.jml, 0)::BIGINT AS jumlah_isu
        FROM public.ref_sub_kategori sk
        LEFT JOIN (
            SELECT sub_kategori_id, COUNT(*)::BIGINT AS jml
            FROM public.isu
            WHERE deleted_at IS NULL
            GROUP BY sub_kategori_id
        ) cnt ON cnt.sub_kategori_id = sk.id
        ORDER BY sk.urutan ASC, sk.id ASC
        "#,
    )
    .fetch_all(&mut **tx)
    .await?;

    let mut sub_by_kat: HashMap<i32, Vec<SubKategoriDto>> = HashMap::new();
    for sub in sub_rows {
        let match_status = filter_aktif.map(|f| sub.aktif == f).unwrap_or(true);
        let match_query = match &q_lower {
            Some(term) => {
                sub.kode.to_lowercase().contains(term)
                    || sub.topik.to_lowercase().contains(term)
                    || sub.nama.to_lowercase().contains(term)
                    || sub.ruang_lingkup.to_lowercase().contains(term)
            }
            None => true,
        };
        if match_status && match_query {
            sub_by_kat.entry(sub.kategori_id).or_default().push(sub);
        }
    }

    let mut result = Vec::with_capacity(kat_rows.len());
    for kat in kat_rows {
        let subs = sub_by_kat.remove(&kat.id).unwrap_or_default();
        let kat_match_status = filter_aktif.map(|f| kat.aktif == f).unwrap_or(true);
        let kat_match_query = match &q_lower {
            Some(term) => {
                kat.kode.to_lowercase().contains(term) || kat.nama.to_lowercase().contains(term)
            }
            None => true,
        };

        if subs.is_empty() && !(kat_match_status && kat_match_query) {
            continue;
        }
        if q_lower.is_some() && subs.is_empty() && !kat_match_query {
            continue;
        }

        let total_isu: i64 = subs.iter().map(|s| s.jumlah_isu).sum();
        result.push(KategoriTreeDto {
            id: kat.id,
            kode: kat.kode,
            nama: kat.nama,
            urutan: kat.urutan,
            aktif: kat.aktif,
            total_isu,
            sub_kategori: subs,
        });
    }

    Ok(result)
}

pub async fn buat_kategori(
    tx: &mut Transaction<'_, Postgres>,
    req: &BuatKategoriReq,
    oleh: Uuid,
) -> AppResult<KategoriRow> {
    let kode = normalisasi_spasi(&req.kode).to_uppercase();
    let nama = normalisasi_spasi(&req.nama);

    let urutan = match req.urutan {
        Some(u) => u,
        None => {
            let max_u: i32 =
                sqlx::query_scalar("SELECT COALESCE(MAX(urutan), 0) FROM public.ref_kategori")
                    .fetch_one(&mut **tx)
                    .await?;
            max_u + 1
        }
    };

    let row = sqlx::query_as::<_, KategoriRow>(
        r#"
        INSERT INTO public.ref_kategori (kode, nama, urutan)
        VALUES ($1, $2, $3)
        RETURNING id, kode, nama, urutan, aktif
        "#,
    )
    .bind(&kode)
    .bind(&nama)
    .bind(urutan)
    .fetch_one(&mut **tx)
    .await?;

    catat_perubahan_log(
        tx,
        "kategori",
        row.id,
        "tambah",
        None,
        Some(json!(&row)),
        oleh,
    )
    .await?;

    Ok(row)
}

pub async fn ubah_kategori(
    tx: &mut Transaction<'_, Postgres>,
    id: i32,
    req: &UbahKategoriReq,
    oleh: Uuid,
) -> AppResult<KategoriRow> {
    let lama = sqlx::query_as::<_, KategoriRow>(
        "SELECT id, kode, nama, urutan, aktif FROM public.ref_kategori WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::TidakDitemukan("Kategori tidak ditemukan".into()))?;

    let kode = normalisasi_spasi(&req.kode).to_uppercase();
    let nama = normalisasi_spasi(&req.nama);

    let baru = sqlx::query_as::<_, KategoriRow>(
        r#"
        UPDATE public.ref_kategori
        SET kode = $2, nama = $3, urutan = $4, aktif = $5
        WHERE id = $1
        RETURNING id, kode, nama, urutan, aktif
        "#,
    )
    .bind(id)
    .bind(&kode)
    .bind(&nama)
    .bind(req.urutan)
    .bind(req.aktif)
    .fetch_one(&mut **tx)
    .await?;

    // Jika kategori dinonaktifkan, tandai aturan yang merujuk sub-kategori di dalamnya
    if lama.aktif && !baru.aktif {
        let sub_ids: Vec<i32> =
            sqlx::query_scalar("SELECT id FROM public.ref_sub_kategori WHERE kategori_id = $1")
                .bind(id)
                .fetch_all(&mut **tx)
                .await?;
        for sub_id in sub_ids {
            tandai_aturan_perlu_ditinjau(
                tx,
                sub_id,
                &format!("Kategori induk '{}' dinonaktifkan", baru.kode),
            )
            .await?;
        }
    }

    catat_perubahan_log(
        tx,
        "kategori",
        id,
        "ubah",
        Some(json!(&lama)),
        Some(json!(&baru)),
        oleh,
    )
    .await?;

    Ok(baru)
}

pub async fn hapus_kategori_permanen(
    tx: &mut Transaction<'_, Postgres>,
    id: i32,
    oleh: Uuid,
) -> AppResult<()> {
    let lama = sqlx::query_as::<_, KategoriRow>(
        "SELECT id, kode, nama, urutan, aktif FROM public.ref_kategori WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::TidakDitemukan("Kategori tidak ditemukan".into()))?;

    let jml_sub: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM public.ref_sub_kategori WHERE kategori_id = $1")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?;

    if jml_sub > 0 {
        return Err(AppError::Konflik(format!(
            "Kategori '{}' masih memiliki {jml_sub} sub-kategori. Nonaktifkan saja atau pindahkan/hapus sub-kategori kosong terlebih dahulu.",
            lama.kode
        )));
    }

    sqlx::query("DELETE FROM public.ref_kategori WHERE id = $1")
        .bind(id)
        .execute(&mut **tx)
        .await?;

    catat_perubahan_log(
        tx,
        "kategori",
        id,
        "hapus_permanen",
        Some(json!(&lama)),
        None,
        oleh,
    )
    .await?;

    Ok(())
}

pub async fn perbarui_urutan_kategori(
    tx: &mut Transaction<'_, Postgres>,
    kategori_ids: &[i32],
    oleh: Uuid,
) -> AppResult<()> {
    for (idx, kat_id) in kategori_ids.iter().enumerate() {
        let urutan = (idx as i32) + 1;
        sqlx::query("UPDATE public.ref_kategori SET urutan = $2 WHERE id = $1")
            .bind(*kat_id)
            .bind(urutan)
            .execute(&mut **tx)
            .await?;
    }
    catat_perubahan_log(
        tx,
        "kategori",
        0,
        "urutkan",
        None,
        Some(json!({ "kategori_ids": kategori_ids })),
        oleh,
    )
    .await?;
    Ok(())
}

pub async fn buat_sub_kategori(
    tx: &mut Transaction<'_, Postgres>,
    req: &BuatSubKategoriReq,
    oleh: Uuid,
) -> AppResult<SubKategoriDto> {
    let kat_exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM public.ref_kategori WHERE id = $1)")
            .bind(req.kategori_id)
            .fetch_one(&mut **tx)
            .await?;

    if !kat_exists {
        return Err(AppError::TidakDitemukan(
            "Kategori induk tidak ditemukan".into(),
        ));
    }

    let kode = normalisasi_spasi(&req.kode).to_uppercase();
    let nama = normalisasi_spasi(&req.nama);
    let topik_raw = normalisasi_spasi(&req.topik);
    let topik = if topik_raw.is_empty() {
        nama.clone()
    } else {
        topik_raw
    };
    let ruang_lingkup = normalisasi_spasi(&req.ruang_lingkup);
    let bobot = req.bobot_peringatan.unwrap_or(1);

    let urutan = match req.urutan {
        Some(u) => u,
        None => {
            let max_u: i32 = sqlx::query_scalar(
                "SELECT COALESCE(MAX(urutan), 0) FROM public.ref_sub_kategori WHERE kategori_id = $1",
            )
            .bind(req.kategori_id)
            .fetch_one(&mut **tx)
            .await?;
            max_u + 1
        }
    };

    let row = sqlx::query_as::<_, SubKategoriDto>(
        r#"
        INSERT INTO public.ref_sub_kategori (
            kategori_id, kode, topik, nama, ruang_lingkup, urutan, bobot_peringatan, prioritas
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        RETURNING id, kategori_id, kode, topik, nama, ruang_lingkup, urutan, bobot_peringatan, prioritas, aktif, 0::BIGINT AS jumlah_isu
        "#,
    )
    .bind(req.kategori_id)
    .bind(&kode)
    .bind(&topik)
    .bind(&nama)
    .bind(&ruang_lingkup)
    .bind(urutan)
    .bind(bobot)
    .bind(req.prioritas)
    .fetch_one(&mut **tx)
    .await?;

    catat_perubahan_log(
        tx,
        "sub_kategori",
        row.id,
        "tambah",
        None,
        Some(json!(&row)),
        oleh,
    )
    .await?;

    Ok(row)
}

pub async fn ambil_sub_kategori_by_id(
    tx: &mut Transaction<'_, Postgres>,
    id: i32,
) -> AppResult<SubKategoriDto> {
    sqlx::query_as::<_, SubKategoriDto>(
        r#"
        SELECT
            sk.id, sk.kategori_id, sk.kode, sk.topik, sk.nama, sk.ruang_lingkup,
            sk.urutan, sk.bobot_peringatan, sk.prioritas, sk.aktif,
            (SELECT COUNT(*)::BIGINT FROM public.isu i WHERE i.sub_kategori_id = sk.id AND i.deleted_at IS NULL) AS jumlah_isu
        FROM public.ref_sub_kategori sk
        WHERE sk.id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::TidakDitemukan("Sub-kategori tidak ditemukan".into()))
}

pub async fn ubah_sub_kategori(
    tx: &mut Transaction<'_, Postgres>,
    id: i32,
    req: &UbahSubKategoriReq,
    oleh: Uuid,
) -> AppResult<SubKategoriDto> {
    let lama = ambil_sub_kategori_by_id(tx, id).await?;
    let kode = normalisasi_spasi(&req.kode).to_uppercase();
    let nama = normalisasi_spasi(&req.nama);
    let topik_raw = normalisasi_spasi(&req.topik);
    let topik = if topik_raw.is_empty() {
        if lama.topik.is_empty() {
            nama.clone()
        } else {
            lama.topik.clone()
        }
    } else {
        topik_raw
    };
    let ruang_lingkup = normalisasi_spasi(&req.ruang_lingkup);

    sqlx::query(
        r#"
        UPDATE public.ref_sub_kategori
        SET kode = $2, topik = $3, nama = $4, ruang_lingkup = $5, urutan = $6,
            bobot_peringatan = $7, prioritas = $8, aktif = $9
        WHERE id = $1
        "#,
    )
    .bind(id)
    .bind(&kode)
    .bind(&topik)
    .bind(&nama)
    .bind(&ruang_lingkup)
    .bind(req.urutan)
    .bind(req.bobot_peringatan)
    .bind(req.prioritas)
    .bind(req.aktif)
    .execute(&mut **tx)
    .await?;

    if lama.aktif && !req.aktif {
        tandai_aturan_perlu_ditinjau(
            tx,
            id,
            &format!("Sub-kategori '{}' dinonaktifkan", kode),
        )
        .await?;
    }

    let baru = ambil_sub_kategori_by_id(tx, id).await?;

    catat_perubahan_log(
        tx,
        "sub_kategori",
        id,
        "ubah",
        Some(json!(&lama)),
        Some(json!(&baru)),
        oleh,
    )
    .await?;

    Ok(baru)
}

pub async fn pindah_sub_kategori(
    tx: &mut Transaction<'_, Postgres>,
    id: i32,
    tujuan_kategori_id: i32,
    oleh: Uuid,
) -> AppResult<SubKategoriDto> {
    let lama = ambil_sub_kategori_by_id(tx, id).await?;
    let tujuan_ada: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM public.ref_kategori WHERE id = $1)")
            .bind(tujuan_kategori_id)
            .fetch_one(&mut **tx)
            .await?;

    if !tujuan_ada {
        return Err(AppError::TidakDitemukan(
            "Kategori tujuan tidak ditemukan".into(),
        ));
    }

    let max_u: i32 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(urutan), 0) FROM public.ref_sub_kategori WHERE kategori_id = $1",
    )
    .bind(tujuan_kategori_id)
    .fetch_one(&mut **tx)
    .await?;

    sqlx::query(
        "UPDATE public.ref_sub_kategori SET kategori_id = $2, urutan = $3 WHERE id = $1",
    )
    .bind(id)
    .bind(tujuan_kategori_id)
    .bind(max_u + 1)
    .execute(&mut **tx)
    .await?;

    let baru = ambil_sub_kategori_by_id(tx, id).await?;
    catat_perubahan_log(
        tx,
        "sub_kategori",
        id,
        "pindah_kategori",
        Some(json!({ "kategori_id": lama.kategori_id })),
        Some(json!({ "kategori_id": baru.kategori_id })),
        oleh,
    )
    .await?;

    Ok(baru)
}

pub async fn hapus_sub_kategori_permanen(
    tx: &mut Transaction<'_, Postgres>,
    id: i32,
    oleh: Uuid,
) -> AppResult<()> {
    let lama = ambil_sub_kategori_by_id(tx, id).await?;
    let total_isu_terkait: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM public.isu WHERE sub_kategori_id = $1")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?;

    if total_isu_terkait > 0 {
        return Err(AppError::Konflik(format!(
            "Sub-kategori '{}' sudah dipakai pada {total_isu_terkait} baris isu. Tidak boleh dihapus permanen; gunakan Nonaktifkan.",
            lama.kode
        )));
    }

    let total_peringatan: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM public.peringatan WHERE sub_kategori_id = $1")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?;

    if total_peringatan > 0 {
        return Err(AppError::Konflik(format!(
            "Sub-kategori '{}' masih dirujuk oleh {total_peringatan} riwayat peringatan. Gunakan Nonaktifkan.",
            lama.kode
        )));
    }

    sqlx::query("DELETE FROM public.ref_sub_kategori WHERE id = $1")
        .bind(id)
        .execute(&mut **tx)
        .await?;

    catat_perubahan_log(
        tx,
        "sub_kategori",
        id,
        "hapus_permanen",
        Some(json!(&lama)),
        None,
        oleh,
    )
    .await?;

    Ok(())
}

pub async fn perbarui_urutan_sub_kategori(
    tx: &mut Transaction<'_, Postgres>,
    kategori_id: i32,
    sub_kategori_ids: &[i32],
    oleh: Uuid,
) -> AppResult<()> {
    for (idx, sub_id) in sub_kategori_ids.iter().enumerate() {
        let urutan = (idx as i32) + 1;
        sqlx::query(
            "UPDATE public.ref_sub_kategori SET urutan = $3 WHERE id = $1 AND kategori_id = $2",
        )
        .bind(*sub_id)
        .bind(kategori_id)
        .bind(urutan)
        .execute(&mut **tx)
        .await?;
    }
    catat_perubahan_log(
        tx,
        "sub_kategori",
        kategori_id,
        "urutkan",
        None,
        Some(json!({ "kategori_id": kategori_id, "sub_kategori_ids": sub_kategori_ids })),
        oleh,
    )
    .await?;
    Ok(())
}

/// Mengambil daftar 12 wilayah Jadetabek beserta alias dan jumlah isu aktif.
pub async fn ambil_daftar_wilayah(tx: &mut Transaction<'_, Postgres>) -> AppResult<Vec<WilayahDto>> {
    let wil_rows = sqlx::query(
        r#"
        SELECT
            w.id, w.kode, w.nama, w.tipe, w.lat, w.lng, w.aktif,
            COALESCE(cnt.jml, 0)::BIGINT AS jumlah_isu
        FROM public.ref_wilayah w
        LEFT JOIN (
            SELECT wilayah_id, COUNT(*)::BIGINT AS jml
            FROM public.isu
            WHERE deleted_at IS NULL
            GROUP BY wilayah_id
        ) cnt ON cnt.wilayah_id = w.id
        ORDER BY w.kode ASC
        "#,
    )
    .fetch_all(&mut **tx)
    .await?;

    let alias_rows = sqlx::query_as::<_, WilayahAliasDto>(
        "SELECT id, wilayah_id, alias FROM public.ref_wilayah_alias ORDER BY alias ASC",
    )
    .fetch_all(&mut **tx)
    .await?;

    let mut alias_map: HashMap<i32, Vec<WilayahAliasDto>> = HashMap::new();
    for a in alias_rows {
        alias_map.entry(a.wilayah_id).or_default().push(a);
    }

    let mut out = Vec::with_capacity(wil_rows.len());
    for r in wil_rows {
        let id: i32 = r.get("id");
        out.push(WilayahDto {
            id,
            kode: r.get("kode"),
            nama: r.get("nama"),
            tipe: r.get("tipe"),
            lat: r.get("lat"),
            lng: r.get("lng"),
            aktif: r.get("aktif"),
            jumlah_isu: r.get("jumlah_isu"),
            aliases: alias_map.remove(&id).unwrap_or_default(),
        });
    }

    Ok(out)
}

pub async fn tambah_alias_wilayah(
    tx: &mut Transaction<'_, Postgres>,
    wilayah_id: i32,
    raw_alias: &str,
    oleh: Uuid,
) -> AppResult<WilayahAliasDto> {
    let alias_norm = normalisasi_alias(raw_alias);
    if alias_norm.len() < 2 {
        return Err(AppError::Validasi("Alias wilayah terlalu pendek".into()));
    }

    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM public.ref_wilayah WHERE id = $1)")
            .bind(wilayah_id)
            .fetch_one(&mut **tx)
            .await?;
    if !exists {
        return Err(AppError::TidakDitemukan("Wilayah tidak ditemukan".into()));
    }

    let row = sqlx::query_as::<_, WilayahAliasDto>(
        r#"
        INSERT INTO public.ref_wilayah_alias (alias, wilayah_id)
        VALUES ($1, $2)
        RETURNING id, wilayah_id, alias
        "#,
    )
    .bind(&alias_norm)
    .bind(wilayah_id)
    .fetch_one(&mut **tx)
    .await?;

    catat_perubahan_log(
        tx,
        "wilayah_alias",
        row.id,
        "tambah",
        None,
        Some(json!(&row)),
        oleh,
    )
    .await?;

    Ok(row)
}

pub async fn hapus_alias_wilayah(
    tx: &mut Transaction<'_, Postgres>,
    alias_id: i32,
    oleh: Uuid,
) -> AppResult<()> {
    let lama = sqlx::query_as::<_, WilayahAliasDto>(
        "SELECT id, wilayah_id, alias FROM public.ref_wilayah_alias WHERE id = $1",
    )
    .bind(alias_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::TidakDitemukan("Alias wilayah tidak ditemukan".into()))?;

    sqlx::query("DELETE FROM public.ref_wilayah_alias WHERE id = $1")
        .bind(alias_id)
        .execute(&mut **tx)
        .await?;

    catat_perubahan_log(
        tx,
        "wilayah_alias",
        alias_id,
        "hapus",
        Some(json!(&lama)),
        None,
        oleh,
    )
    .await?;

    Ok(())
}
