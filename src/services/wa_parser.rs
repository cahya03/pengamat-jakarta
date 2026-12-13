use crate::auth::CurrentUser;
use crate::db::begin_rls_tx;
use crate::db::repos::isu_repo::{hitung_row_hash, normalisasi_daftar_tokoh};
use crate::db::repos::referensi_repo::{ambil_daftar_wilayah, ambil_pohon_kategori};
use crate::error::{AppError, AppResult};
use crate::models::referensi::{KategoriTreeDto, SubKategoriDto, WilayahDto};
use crate::services::excel_kategori::normalisasi_spasi;
use crate::services::wilayah_seed::normalisasi_alias;
use chrono::NaiveDate;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// Ringkasan kelengkapan 6 unsur laporan Satgas (`BI-DI-A-SI-BA-ME`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnsurBidiasibameDto {
    pub bi: Option<String>,
    pub di: Option<String>,
    pub a: Option<String>,
    pub si: Option<String>,
    pub ba: Option<String>,
    pub me: Option<String>,
    pub skor_kelengkapan: u8,
}

/// Hasil ekstraksi otomatis satu laporan Laphar / WhatsApp siap review sebelum disimpan.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HasilParseWaItemDto {
    pub tanggal: NaiveDate,
    pub tanggal_terdeteksi: bool,
    pub waktu_kejadian: Option<String>,
    pub wilayah_id: Option<i32>,
    pub wilayah_nama: Option<String>,
    pub lokasi_detail: Option<String>,
    pub kategori_id: Option<i32>,
    pub kategori_kode: Option<String>,
    pub kategori_nama: Option<String>,
    pub topik: Option<String>,
    pub sub_kategori_id: Option<i32>,
    pub sub_kategori_kode: Option<String>,
    pub sub_kategori_nama: Option<String>,
    pub isu_utama: String,
    pub ringkasan: String,
    pub organisasi: Vec<String>,
    pub tokoh: Vec<String>,
    pub jumlah_peserta: Option<i32>,
    pub tingkat_ancaman: i16,
    pub sumber: String,
    pub unsur: UnsurBidiasibameDto,
    pub peringatan_non_strategis: Option<String>,
    pub duplikat_isu_no: Option<i64>,
    pub peringatan_duplikat: Option<String>,
}

/// Referensi wilayah dan pohon bidang/topik/sub-topik untuk parser Laphar WA.
#[derive(Debug, Clone)]
pub struct ReferensiWaParser {
    pub pohon_kategori: Vec<KategoriTreeDto>,
    pub wilayah: Vec<WilayahDto>,
}

/// Kamus kecamatan dan titik strategis Jadetabek yang dipetakan ke kode wilayah resmi.
const KECAMATAN_STRATEGIS_JADETABEK: &[(&str, &[&str])] = &[
    (
        "31.71",
        &[
            "gambir",
            "menteng",
            "tanah abang",
            "senen",
            "kemayoran",
            "johar baru",
            "cempaka putih",
            "sawah besar",
            "monas",
            "patung kuda",
            "istana negara",
            "istana merdeka",
            "dpr ri",
            "gedung dpr",
            "mpr",
            "bawaslu",
            "kpu ri",
            "bundaran hi",
            "thamrin",
            "sudirman",
            "cikini",
            "salemba",
            "medan merdeka",
            "silang monas",
            "balai kota",
            "balaikota",
            "mahkamah konstitusi",
            "gedung mk",
            "sarinah",
            "tugu tani",
            "senayan",
            "gbk",
        ],
    ),
    (
        "31.72",
        &[
            "koja",
            "tanjung priok",
            "tg priok",
            "kelapa gading",
            "cilincing",
            "pademangan",
            "penjaringan",
            "pluit",
            "sunter",
            "ancol",
            "pelabuhan priok",
        ],
    ),
    (
        "31.73",
        &[
            "cengkareng",
            "grogol petamburan",
            "grogol",
            "kalideres",
            "kebon jeruk",
            "kembangan",
            "palmerah",
            "taman sari",
            "tambora",
            "slipi",
            "tomang",
        ],
    ),
    (
        "31.74",
        &[
            "tebet",
            "setiabudi",
            "mampang prapatan",
            "mampang",
            "pancoran",
            "pasar minggu",
            "kebayoran baru",
            "kebayoran lama",
            "pesanggrahan",
            "cilandak",
            "jagakarsa",
            "kuningan",
            "kalibata",
            "kemang",
            "senopati",
            "blok m",
            "komnas ham",
            "kpk",
            "kejaksaan agung",
            "kejagung",
            "mabes polri",
            "polda metro",
        ],
    ),
    (
        "31.75",
        &[
            "matraman",
            "pulo gadung",
            "pulogadung",
            "jatinegara",
            "kramat jati",
            "cakung",
            "duren sawit",
            "makasar",
            "pasar rebo",
            "ciracas",
            "cipayung",
            "halim",
            "rawamangun",
            "cawang",
        ],
    ),
    (
        "31.01",
        &["kepulauan seribu utara", "kepulauan seribu selatan", "pulau pramuka", "pulau tidung"],
    ),
    (
        "32.75",
        &[
            "bekasi barat",
            "bekasi timur",
            "bekasi selatan",
            "bekasi utara",
            "medansatria",
            "rawalumbu",
            "jatiasih",
            "jatisampurna",
            "mustikajaya",
            "pondok gede",
            "pondokgede",
            "pondok melati",
            "bantargebang",
        ],
    ),
    (
        "32.16",
        &[
            "cikarang barat",
            "cikarang timur",
            "cikarang selatan",
            "cikarang utara",
            "cikarang pusat",
            "tambun selatan",
            "tambun utara",
            "tambun",
            "cibitung",
            "setu",
            "babelan",
            "tarumajaya",
            "cibarusah",
            "mm2100",
            "jababeka",
        ],
    ),
    (
        "32.76",
        &[
            "beji",
            "pancoran mas",
            "sukmajaya",
            "cimanggis",
            "cilodong",
            "limo",
            "cinere",
            "sawangan",
            "bojongsari",
            "tapos",
            "cipayung depok",
            "margonda",
            "kampus ui",
        ],
    ),
    (
        "36.71",
        &[
            "karawaci",
            "ciledug",
            "cipondoh",
            "jatuwung",
            "jatiuwung",
            "cibodas",
            "periuk",
            "negalsari",
            "neglasari",
            "batuceper",
            "benda",
            "pinang",
            "larangan",
            "karang tengah",
            "bandara soekarno hatta",
            "soetta",
        ],
    ),
    (
        "36.03",
        &[
            "tigaraksa",
            "balaraja",
            "cikupa",
            "curug",
            "kelapa dua",
            "pagedangan",
            "cisauk",
            "pasar kemis",
            "sepatan",
            "teluknaga",
            "kosambi",
            "mauk",
            "rajeg",
            "legok",
            "panongan",
        ],
    ),
    (
        "36.74",
        &[
            "ciputat",
            "ciputat timur",
            "pamulang",
            "pondok aren",
            "serpong",
            "serpong utara",
            "setu tangsel",
            "bintaro",
            "bsd",
            "alam sutera",
        ],
    ),
];

/// Kamus kata kunci tambahan untuk mengklasifikasikan Sub Topik berdasarkan narasi Laphar.
const KATA_KUNCI_SUB_TOPIK: &[(&str, &[&str])] = &[
    ("ID01", &["fpi", "gnpf", "persada 212", "212", "hti", "khilafah", "fui", "dsks", "idpol", "radikalisme"]),
    ("ID02", &["jad", "jas", "jat", "nii", "mmi", "kelompok teror", "pok teror", "baiat", "radikal teror"]),
    ("ID03", &["pki", "ypkp", "sekber 65", "komunis", "tap mprs", "1965"]),
    ("ID04", &["soskom", "prd", "lmnd", "marhaen", "sosialis"]),
    ("ID05", &["ylbhi", "walhi", "lbh", "icw", "celios", "elsam", "lokataru", "ngo", "lembaga swadaya"]),
    (
        "ID06",
        &[
            "pembela ham",
            "hari ham",
            "pelanggaran ham",
            "pegiat ham",
            "aktivis ham",
            "hak asasi manusia",
            "komnas ham",
            "ruang sipil",
            "kebebasan berekspresi",
            "imparsial",
            "kasum",
            "kontras",
            "amnesty",
            "setara institute",
            "yayasan bung hatta",
            "munir",
        ],
    ),
    ("ID07", &["koalisi masyarakat sipil", "aliansi masyarakat sipil", "koalisi sipil", "konsolidasi sipil"]),
    ("PL01", &["parpol", "partai politik", "rakernas", "rapimnas", "musda", "konsolidasi partai", "dpd partai", "dpc"]),
    ("PL02", &["dualisme", "sengketa partai", "kudeta partai", "klb", "muktamar tandingan"]),
    ("PL03", &["manuver parpol", "koalisi pemerintah", "oposisi parpol", "reshuffle", "dinasti kekuasaan"]),
    ("PL04", &["data ormas", "pendataan ormas", "verifikasi ormas", "skt ormas"]),
    ("PL05", &["manuver ormas", "tuntutan ormas", "tekanan ormas"]),
    ("PL06", &["sengketa ormas", "bentrok ormas", "konflik ormas", "bentrokan antar ormas"]),
    ("PL07", &["dpr", "dprd", "dpd", "legislatif", "pansus", "ruu", "raperda", "paripurna"]),
    ("PL08", &["eksekutif", "gubernur", "wakil gubernur", "walikota", "bupati", "kementerian", "pemprov", "pemkot", "pemkab"]),
    ("PL09", &["yudikatif", "mahkamah konstitusi", "mahkamah agung", "pengadilan", "kejaksaan", "putusan sidang", "vonis"]),
    ("PL10", &["kebijakan pemerintah", "perda", "perpres", "subsidi", "bansos", "pelayanan publik", "tarif"]),
    ("PL11", &["pemilu", "pilkada", "pilgub", "pilwalkot", "kpu", "bawaslu", "kampanye", "calon kepala daerah", "tps"]),
    ("PL12", &["manuver politik", "elite politik", "polaritas politik"]),
    ("EK01", &["apbn", "apbd", "anggaran negara", "defisit anggaran"]),
    ("EK02", &["utang pemerintah", "utang negara", "surat utang"]),
    ("EK03", &["cadangan devisa", "devisa"]),
    ("EK04", &["ekspor", "impor", "neraca perdagangan", "perdagangan nasional"]),
    ("EK05", &["nilai tukar", "rupiah", "kurs dolar", "usd"]),
    ("EK06", &["inflasi", "kenaikan harga pokok", "harga pangan", "daya beli", "beras", "cabai", "sembako"]),
    ("EK07", &["harga minyak", "bbm", "pertamina", "migas"]),
    ("EK08", &["ihsg", "bursa efek", "bei", "pasar modal"]),
    ("EK09", &["industri", "pabrik", "manufaktur", "kawasan industri"]),
    ("EK10", &["peternakan", "sapi", "unggas", "pmk"]),
    ("EK11", &["koperasi", "simpan pinjam"]),
    ("EK12", &["umkm", "pelaku usaha mikro", "pedagang kecil"]),
    ("EK13", &["ritel", "minimarket", "mal", "pusat perbelanjaan"]),
    ("EK14", &["waralaba", "franchise"]),
    ("EK15", &["pasar tradisional", "pasar induk", "pedagang pasar"]),
    ("EK16", &["investasi ilegal", "investasi bodong", "pinjol ilegal", "pinjaman online", "judol", "judi online"]),
    ("SB01", &["buruh", "pekerja", "serikat pekerja", "phk", "ump", "umk", "upah minimum", "ketenagakerjaan"]),
    ("SB02", &["pekerja migran", "pmi", "tki"]),
    ("SB03", &["tenaga kerja asing", "tka"]),
    ("SB04", &["banjir", "genangan", "gempa", "longsor", "kebakaran", "angin puting beliung", "bencana alam", "pengungsian"]),
    ("SB05", &["transportasi", "krl", "mrt", "lrt", "transjakarta", "jaklingko", "kemacetan", "kecelakaan lalu lintas", "pelabuhan", "bandara"]),
    ("SB06", &["sengketa lahan", "tanah", "penggusuran", "tambang", "agraria", "reklamasi"]),
    ("SB07", &["bentrok", "tawuran", "perkelahian", "kericuhan", "bentrokan warga"]),
    ("SB08", &["unjuk rasa", "demonstrasi", "aksi massa", "aksi damai", "orasi", "penyampaian pendapat", "mogok kerja"]),
    ("SB09", &["media massa", "kebebasan pers", "jurnalis", "wartawan", "aji indonesia", "viral", "hoaks", "disinformasi"]),
    ("SB10", &["pendidikan", "sekolah", "kampus", "mahasiswa", "guru", "dosen", "beasiswa", "diskusi publik", "seminar"]),
    ("SB11", &["narkoba", "sabu", "ganja", "ekstasi", "narkotika", "bnn"]),
    ("SB12", &["korupsi", "suap", "ott", "gratifikasi", "kpk", "pencucian uang"]),
    ("SB13", &["kriminalitas", "penegakan hukum", "polres", "polsek", "begal", "pencurian", "pembunuhan", "penipuan"]),
    ("SB14", &["sara", "konflik antar suku", "antar agama", "intoleransi", "ras", "golongan"]),
    ("SB15", &["rumah ibadah", "gereja", "masjid", "vihara", "pura", "klenteng", "izin tempat ibadah"]),
    ("SB16", &["penistaan agama", "penodaan agama", "ujaran kebencian agama"]),
    ("HK01", &["keb", "kkb", "opm", "tpnpb", "front bersenjata", "kontak tembak"]),
    ("HK02", &["front politik papua", "ulmw", "knpb"]),
    ("HK03", &["front clandestine", "klandestin papua"]),
    ("HK04", &["eks gam", "kpa", "aceh"]),
    ("HK05", &["parpol simpatisan gam", "partai aceh"]),
    ("HK06", &["rms", "fkm", "maluku"]),
    ("HK07", &["terorisme", "teroris", "bom", "bahan peledak teror", "densus 88", "bnpt"]),
    ("HK08", &["senpi", "senjata api", "muhandak", "amunisi", "granat", "bahan peledak", "senjata tajam"]),
    ("HK09", &["tni-polri", "tni polri", "oknum tni", "oknum polri", "perselisihan tni", "sinergitas tni polri"]),
    ("HK10", &["hankam", "pertahanan", "keamanan nasional", "alutsista", "militerisasi", "objek vital", "siber pertahanan"]),
];

/// Memuat data referensi aktif dan mem-parsing 1 atau beberapa laporan Laphar / WA,
/// sekaligus mengembalikan daftar pohon kategori aktif untuk sinkronisasi dropdown UI.
pub async fn parse_pesan_wa_lengkap(
    pool: &PgPool,
    user: &CurrentUser,
    teks: &str,
) -> AppResult<(Vec<HasilParseWaItemDto>, Vec<KategoriTreeDto>)> {
    if normalisasi_spasi(teks).is_empty() {
        return Err(AppError::Validasi(
            "Teks laporan WhatsApp / Laphar tidak boleh kosong".into(),
        ));
    }

    let mut tx = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
    let mut pohon_kategori = ambil_pohon_kategori(&mut tx, None, Some("aktif")).await?;
    let mut wilayah = ambil_daftar_wilayah(&mut tx).await?;

    if pohon_kategori.is_empty() {
        tx.rollback().await?;
        let _ = crate::services::seeder::jalankan_seed(
            pool,
            std::path::Path::new("seed/KATEGORI.xlsx"),
        )
        .await?;
        tx = begin_rls_tx(pool, user.id, user.role.as_str()).await?;
        pohon_kategori = ambil_pohon_kategori(&mut tx, None, Some("aktif")).await?;
        wilayah = ambil_daftar_wilayah(&mut tx).await?;
    }

    let pohon_untuk_ui = pohon_kategori.clone();
    let referensi = ReferensiWaParser {
        pohon_kategori,
        wilayah,
    };
    let today = chrono::Utc::now().date_naive();
    let mut items = parse_teks_laphar_dengan_referensi(teks, today, &referensi);

    // Cek apakah item sudah pernah tersimpan di database pada tanggal & wilayah yang sama
    for item in &mut items {
        if let Some(wid) = item.wilayah_id {
            let row_hash = hitung_row_hash(item.tanggal, wid, &item.isu_utama, Some(&item.sumber));
            let existing = sqlx::query(
                r#"
                SELECT no
                FROM public.isu
                WHERE deleted_at IS NULL
                  AND tanggal = $1
                  AND wilayah_id = $2
                  AND (row_hash = $3 OR LOWER(isu_utama) = LOWER($4))
                ORDER BY no DESC
                LIMIT 1
                "#,
            )
            .bind(item.tanggal)
            .bind(wid)
            .bind(&row_hash)
            .bind(&item.isu_utama)
            .fetch_optional(&mut *tx)
            .await?;

            if let Some(row) = existing {
                let existing_no: i64 = row.get("no");
                item.duplikat_isu_no = Some(existing_no);
                item.peringatan_duplikat = Some(format!(
                    "Sudah tercatat di database sebagai Isu #{existing_no} pada tanggal & wilayah yang sama"
                ));
            }
        }
    }

    tx.commit().await?;
    Ok((items, pohon_untuk_ui))
}

/// Memuat data referensi aktif dan mem-parsing 1 atau beberapa laporan Laphar / WA.
pub async fn parse_pesan_wa(
    pool: &PgPool,
    user: &CurrentUser,
    teks: &str,
) -> AppResult<Vec<HasilParseWaItemDto>> {
    let (items, _) = parse_pesan_wa_lengkap(pool, user, teks).await?;
    Ok(items)
}

/// Fungsi murni (deterministik, dapat diuji unit test tanpa DB) untuk mem-parsing teks Laphar / WA.
pub fn parse_teks_laphar_dengan_referensi(
    teks: &str,
    today: NaiveDate,
    referensi: &ReferensiWaParser,
) -> Vec<HasilParseWaItemDto> {
    let blok_list = pecah_blok_laphar(teks);
    let mut items: Vec<HasilParseWaItemDto> = blok_list
        .into_iter()
        .map(|blok| parse_satu_blok(&blok, today, referensi))
        .collect();

    // Deteksi duplikat antar-blok dalam pesan WA yang sama
    let mut seen_keys: HashSet<(NaiveDate, Option<i32>, String)> = HashSet::new();
    for item in &mut items {
        let key = (
            item.tanggal,
            item.wilayah_id,
            normalisasi_spasi(&item.isu_utama).to_lowercase(),
        );
        if !seen_keys.insert(key) && item.peringatan_duplikat.is_none() {
            item.peringatan_duplikat =
                Some("Terdeteksi duplikat dengan item lain pada pesan WA yang sama".into());
        }
    }
    items
}

fn pecah_blok_laphar(teks: &str) -> Vec<String> {
    let normalized = teks.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    static RE_SEP_GARIS: OnceLock<Regex> = OnceLock::new();
    let re_sep = RE_SEP_GARIS.get_or_init(|| Regex::new(r"(?m)\n\s*-{3,}\s*\n").unwrap());
    let by_dash: Vec<String> = re_sep
        .split(trimmed)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if by_dash.len() > 1 {
        return by_dash;
    }

    static RE_NUM_ITEM: OnceLock<Regex> = OnceLock::new();
    static RE_LAPORAN_CUE: OnceLock<Regex> = OnceLock::new();
    let re_num = RE_NUM_ITEM.get_or_init(|| Regex::new(r"(?m)^\s*\d{1,3}[.)]\s+").unwrap());
    let re_cue = RE_LAPORAN_CUE.get_or_init(|| {
        Regex::new(r"(?i)(?:pada\s+(?:hari|tanggal|\d)|pukul|pkl|bertempat\s+di|,\s*di\s+|lokasi\s*:)").unwrap()
    });

    let matches: Vec<regex::Match<'_>> = re_num.find_iter(trimmed).collect();
    if matches.len() >= 2 {
        let mut blocks = Vec::with_capacity(matches.len());
        for i in 0..matches.len() {
            let start = matches[i].end();
            let end = if i + 1 < matches.len() {
                matches[i + 1].start()
            } else {
                trimmed.len()
            };
            let chunk = trimmed[start..end].trim();
            if !chunk.is_empty() {
                blocks.push(chunk.to_string());
            }
        }
        let valid_report_count = blocks
            .iter()
            .filter(|b| b.len() >= 60 && re_cue.is_match(b))
            .count();
        if valid_report_count >= 2 {
            return blocks;
        }
    }

    vec![trimmed.to_string()]
}

fn parse_satu_blok(
    blok: &str,
    today: NaiveDate,
    referensi: &ReferensiWaParser,
) -> HasilParseWaItemDto {
    let clean_blok = normalisasi_spasi(blok);
    let (isu_utama, ringkasan, narasi_inti) = ekstrak_judul_dan_ringkasan(blok, &clean_blok);
    let (tanggal, tanggal_terdeteksi, waktu_kejadian) = ekstrak_tanggal_dan_waktu(&clean_blok, today);
    let (lokasi_detail, wilayah_id, wilayah_nama) =
        ekstrak_lokasi_dan_wilayah(blok, &narasi_inti, &clean_blok, referensi);
    let jumlah_peserta = ekstrak_jumlah_peserta(&clean_blok);
    let (tokoh, organisasi) = ekstrak_tokoh_dan_organisasi(&clean_blok, referensi);

    let (kat_id, kat_kode, kat_nama, topik, sub_id, sub_kode, sub_nama) =
        klasifikasi_bidang_topik_sub(
            blok,
            &isu_utama,
            &clean_blok,
            &organisasi,
            &referensi.pohon_kategori,
        );

    let tingkat_ancaman = hitung_tingkat_ancaman(&clean_blok, sub_kode.as_deref());
    let peringatan_non_strategis = deteksi_non_strategis(&clean_blok);
    let sumber = ekstrak_sumber(blok).unwrap_or_else(|| "Laporan Harian (WhatsApp)".to_string());

    let unsur = bangun_unsur_bidiasibame(
        tanggal,
        tanggal_terdeteksi,
        waktu_kejadian.as_deref(),
        lokasi_detail.as_deref(),
        wilayah_nama.as_deref(),
        &isu_utama,
        &tokoh,
        &organisasi,
        jumlah_peserta,
        &clean_blok,
    );

    HasilParseWaItemDto {
        tanggal,
        tanggal_terdeteksi,
        waktu_kejadian,
        wilayah_id,
        wilayah_nama,
        lokasi_detail,
        kategori_id: kat_id,
        kategori_kode: kat_kode,
        kategori_nama: kat_nama,
        topik,
        sub_kategori_id: sub_id,
        sub_kategori_kode: sub_kode,
        sub_kategori_nama: sub_nama,
        isu_utama,
        ringkasan,
        organisasi,
        tokoh,
        jumlah_peserta,
        tingkat_ancaman,
        sumber,
        unsur,
        peringatan_non_strategis,
        duplikat_isu_no: None,
        peringatan_duplikat: None,
    }
}

fn ekstrak_judul_dan_ringkasan(raw_blok: &str, clean_blok: &str) -> (String, String, String) {
    static RE_KV_JUDUL: OnceLock<Regex> = OnceLock::new();
    let re_kv = RE_KV_JUDUL
        .get_or_init(|| Regex::new(r"(?im)^\s*(?:isu\s*utama|judul|perihal)\s*[:=]\s*(.+)$").unwrap());
    if let Some(cap) = re_kv.captures(raw_blok) {
        let judul = normalisasi_spasi(cap.get(1).map(|m| m.as_str()).unwrap_or(""));
        if judul.len() >= 3 {
            return (judul, clean_blok.to_string(), clean_blok.to_string());
        }
    }

    static RE_HEADLINE_PADA: OnceLock<Regex> = OnceLock::new();
    let re_head = RE_HEADLINE_PADA.get_or_init(|| {
        Regex::new(
            r"(?is)^\s*(.+?)(?:\.\s*|\n+\s*)(Pada\s+(?:hari\s+\w+[,\s]+)?(?:tanggal\s+|tgl\.?\s+)?\d{1,2}\b.*)$",
        )
        .unwrap()
    });
    if let Some(cap) = re_head
        .captures(raw_blok.trim())
        .or_else(|| re_head.captures(clean_blok))
    {
        let head = normalisasi_spasi(cap.get(1).map(|m| m.as_str()).unwrap_or(""))
            .trim_end_matches('.')
            .trim()
            .to_string();
        let body = normalisasi_spasi(cap.get(2).map(|m| m.as_str()).unwrap_or(""));
        if head.len() >= 5 && head.len() <= 300 && !body.is_empty() {
            return (head, body.clone(), body);
        }
    }

    static RE_EVENT_FALLBACK: OnceLock<Regex> = OnceLock::new();
    let re_ev = RE_EVENT_FALLBACK.get_or_init(|| {
        Regex::new(
            r"(?i)\b(?:berlangsung|terjadi|dilaksanakan|digelar|diadakan|terpantau|adanya)\s+([^,.\n]{5,180})",
        )
        .unwrap()
    });
    if let Some(cap) = re_ev.captures(clean_blok) {
        let mut ev = normalisasi_spasi(cap.get(1).map(|m| m.as_str()).unwrap_or(""));
        if let Some(first) = ev.chars().next() {
            let cap_first = first.to_uppercase().to_string();
            ev = format!("{cap_first}{}", &ev[first.len_utf8()..]);
        }
        return (ev, clean_blok.to_string(), clean_blok.to_string());
    }

    let fallback_title: String = clean_blok.chars().take(120).collect();
    (fallback_title, clean_blok.to_string(), clean_blok.to_string())
}

fn ekstrak_tanggal_dan_waktu(
    clean_blok: &str,
    today: NaiveDate,
) -> (NaiveDate, bool, Option<String>) {
    static RE_TGL_ID: OnceLock<Regex> = OnceLock::new();
    static RE_TGL_ISO: OnceLock<Regex> = OnceLock::new();
    static RE_TGL_SLASH: OnceLock<Regex> = OnceLock::new();
    static RE_WAKTU: OnceLock<Regex> = OnceLock::new();

    let re_id = RE_TGL_ID.get_or_init(|| {
        Regex::new(
            r"(?i)\b(\d{1,2})\s+(januari|jan|februari|feb|maret|mar|april|apr|mei|juni|jun|juli|jul|agustus|agu|agt|september|sep|sept|oktober|okt|november|nov|desember|des)\s+(\d{4})\b",
        )
        .unwrap()
    });
    let re_iso = RE_TGL_ISO.get_or_init(|| Regex::new(r"\b(\d{4})-(\d{1,2})-(\d{1,2})\b").unwrap());
    let re_slash =
        RE_TGL_SLASH.get_or_init(|| Regex::new(r"\b(\d{1,2})[/-](\d{1,2})[/-](\d{4})\b").unwrap());
    let re_waktu = RE_WAKTU.get_or_init(|| {
        Regex::new(
            r"(?i)\b(?:pukul|pkl\.?|jam)\s*(\d{1,2}[:.]\d{2}(?:\s*(?:s\.?d\.?|s/d|-|–|sampai(?:\s+dengan)?)\s*(?:\d{1,2}[:.]\d{2}|selesai))?(?:\s*(?:WIB|WITA|WIT))?)",
        )
        .unwrap()
    });

    let mut tanggal_opt: Option<NaiveDate> = None;
    if let Some(cap) = re_id.captures(clean_blok) {
        if let (Ok(d), Some(m), Ok(y)) = (
            cap[1].parse::<u32>(),
            bulan_indonesia_ke_angka(&cap[2]),
            cap[3].parse::<i32>(),
        ) {
            tanggal_opt = NaiveDate::from_ymd_opt(y, m, d);
        }
    }
    if tanggal_opt.is_none() {
        if let Some(cap) = re_iso.captures(clean_blok) {
            if let (Ok(y), Ok(m), Ok(d)) = (
                cap[1].parse::<i32>(),
                cap[2].parse::<u32>(),
                cap[3].parse::<u32>(),
            ) {
                tanggal_opt = NaiveDate::from_ymd_opt(y, m, d);
            }
        }
    }
    if tanggal_opt.is_none() {
        if let Some(cap) = re_slash.captures(clean_blok) {
            if let (Ok(d), Ok(m), Ok(y)) = (
                cap[1].parse::<u32>(),
                cap[2].parse::<u32>(),
                cap[3].parse::<i32>(),
            ) {
                tanggal_opt = NaiveDate::from_ymd_opt(y, m, d);
            }
        }
    }

    let waktu_kejadian = re_waktu.captures(clean_blok).and_then(|cap| {
        let w = normalisasi_spasi(cap.get(1).map(|m| m.as_str()).unwrap_or(""))
            .trim_end_matches([',', '.', ';'])
            .trim()
            .to_string();
        if w.is_empty() {
            None
        } else {
            Some(w)
        }
    });

    match tanggal_opt {
        Some(tgl) => (tgl, true, waktu_kejadian),
        None => (today, false, waktu_kejadian),
    }
}

fn bulan_indonesia_ke_angka(bulan: &str) -> Option<u32> {
    match bulan.to_lowercase().as_str() {
        "jan" | "januari" => Some(1),
        "feb" | "februari" => Some(2),
        "mar" | "maret" => Some(3),
        "apr" | "april" => Some(4),
        "mei" => Some(5),
        "jun" | "juni" => Some(6),
        "jul" | "juli" => Some(7),
        "agu" | "agt" | "agustus" => Some(8),
        "sep" | "sept" | "september" => Some(9),
        "okt" | "oktober" => Some(10),
        "nov" | "november" => Some(11),
        "des" | "desember" => Some(12),
        _ => None,
    }
}

fn ekstrak_lokasi_dan_wilayah(
    raw_blok: &str,
    narasi_inti: &str,
    clean_blok: &str,
    referensi: &ReferensiWaParser,
) -> (Option<String>, Option<i32>, Option<String>) {
    static RE_KV_LOK: OnceLock<Regex> = OnceLock::new();
    static RE_NAR_LOK: OnceLock<Regex> = OnceLock::new();
    static RE_NAR_LOK_ALT: OnceLock<Regex> = OnceLock::new();

    let re_kv = RE_KV_LOK
        .get_or_init(|| Regex::new(r"(?im)^\s*(?:lokasi|tempat|tkp)\s*[:=]\s*(.+)$").unwrap());
    let re_nar = RE_NAR_LOK.get_or_init(|| {
        Regex::new(
            r"(?i)(?:bertempat\s+di|berlokasi\s+di|,\s*di|\bdi)\s+((?:[^\n.]|\b(?:jl|ji|jln|kec|kel|kab|kota|adm|no|kav|gd|ged|lt|blok|rt|rw|kp|ds|km|dr|drs|ir|prof|jend|letjen|mayjen|brigjen|kol|kh|hj|st|pt|cv|rs|rsud|[a-z])\.\s*){4,220}?),?\s+(?:telah\s+|sedang\s+)?(?:berlangsung|terjadi|dilaksanakan|digelar|diadakan|terpantau|ditemukan|berkumpul|dilakukan)\b",
        )
        .unwrap()
    });
    let re_nar_alt = RE_NAR_LOK_ALT.get_or_init(|| {
        Regex::new(
            r"(?i)(?:berlangsung|terjadi|dilaksanakan|digelar|diadakan)\s+(?:di|bertempat\s+di)\s+((?:[^\n.]|\b(?:jl|ji|jln|kec|kel|kab|kota|adm|no|kav|gd|ged|lt|blok|rt|rw|kp|ds|km|dr|drs|ir|prof|jend|letjen|mayjen|brigjen|kol|kh|hj|st|pt|cv|rs|rsud|[a-z])\.\s*){4,220}?)(?:,?\s+(?:yang\s+dihadiri|dihadiri|dengan\s+narasumber|pada\s+pukul|pukul|pkl|oleh|dipimpin)|\.\s+(?-i:[A-Z])|\.\s*$|\n|$)",
        )
        .unwrap()
    });

    let lokasi_detail = re_kv
        .captures(raw_blok)
        .or_else(|| re_nar.captures(narasi_inti))
        .or_else(|| re_nar.captures(clean_blok))
        .or_else(|| re_nar_alt.captures(narasi_inti))
        .or_else(|| re_nar_alt.captures(clean_blok))
        .and_then(|cap| {
            let clean = normalisasi_spasi(cap.get(1).map(|m| m.as_str()).unwrap_or(""))
                .trim_matches([',', '.', ';', ':'])
                .trim()
                .to_string();
            if clean.len() < 3 {
                None
            } else {
                Some(clean)
            }
        });

    let norm_batas = |s: &str| -> String {
        let replaced: String = s
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { ' ' })
            .collect();
        normalisasi_alias(&replaced)
    };

    let mut kandidat: Vec<(String, i32, String)> = Vec::new();
    let mut kode_to_wil: HashMap<&str, &WilayahDto> = HashMap::new();
    for w in &referensi.wilayah {
        if !w.aktif {
            continue;
        }
        kode_to_wil.insert(w.kode.as_str(), w);
        kandidat.push((norm_batas(&w.nama), w.id, w.nama.clone()));
        for a in &w.aliases {
            kandidat.push((norm_batas(&a.alias), w.id, w.nama.clone()));
        }
    }
    for (kode, kec_list) in KECAMATAN_STRATEGIS_JADETABEK {
        if let Some(w) = kode_to_wil.get(kode) {
            for kec in *kec_list {
                kandidat.push((norm_batas(kec), w.id, w.nama.clone()));
            }
        }
    }
    kandidat.sort_by(|a, b| b.0.len().cmp(&a.0.len()));

    let cari_di_teks = |teks_src: &str| -> Option<(i32, String)> {
        let padded = format!(" {} ", norm_batas(teks_src));
        for (alias, id, nama) in &kandidat {
            if alias.len() < 3 {
                continue;
            }
            let needle = format!(" {alias} ");
            if padded.contains(&needle) {
                return Some((*id, nama.clone()));
            }
        }
        None
    };

    let wil_found = lokasi_detail
        .as_deref()
        .and_then(&cari_di_teks)
        .or_else(|| cari_di_teks(narasi_inti))
        .or_else(|| cari_di_teks(clean_blok));

    match wil_found {
        Some((id, nama)) => (lokasi_detail, Some(id), Some(nama)),
        None => (lokasi_detail, None, None),
    }
}

fn ekstrak_jumlah_peserta(clean_blok: &str) -> Option<i32> {
    static RE_PESERTA: OnceLock<Regex> = OnceLock::new();
    static RE_PESERTA_SIMBOL: OnceLock<Regex> = OnceLock::new();
    let re = RE_PESERTA.get_or_init(|| {
        Regex::new(
            r"(?i)\b(?:dihadiri|diikuti|sekitar|sebanyak|berjumlah|melibatkan|massa(?:\s+sekitar)?|peserta(?:\s+sekitar)?|oleh)\s*(?:oleh\s*)?(?:[±‡†~+]|\+/-|\+-|-\+|kurang\s+lebih|sekitar|kurleb|lk\.?)?\s*(\d[\d.]*)\s*(?:orang|peserta|massa|buruh|mahasiswa|siswa|pelajar|warga|aktivis|anggota|pengunjuk\s+rasa|demonstran|ojol|pengemudi)\b",
        )
        .unwrap()
    });
    let re_simbol = RE_PESERTA_SIMBOL.get_or_init(|| {
        Regex::new(
            r"(?i)(?:[±‡†~]|\+/-|\+-|-\+|\b(?:kurang\s+lebih|sekitar|kurleb|lk\.?)\s+)\s*(\d[\d.]*)\s*(?:orang|peserta|massa|buruh|mahasiswa|siswa|pelajar|warga|aktivis|anggota|pengunjuk\s+rasa|demonstran|ojol|pengemudi)\b",
        )
        .unwrap()
    });
    re.captures(clean_blok)
        .or_else(|| re_simbol.captures(clean_blok))
        .and_then(|cap| {
            let digits = cap[1].replace('.', "");
            digits.parse::<i32>().ok()
        })
}

fn ekstrak_sumber(raw_blok: &str) -> Option<String> {
    static RE_SUMBER: OnceLock<Regex> = OnceLock::new();
    let re = RE_SUMBER.get_or_init(|| Regex::new(r"(?im)^\s*sumber\s*[:=]\s*(.+)$").unwrap());
    re.captures(raw_blok).and_then(|cap| {
        let s = normalisasi_spasi(cap.get(1).map(|m| m.as_str()).unwrap_or(""));
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    })
}

fn ekstrak_tokoh_dan_organisasi(
    clean_blok: &str,
    referensi: &ReferensiWaParser,
) -> (Vec<String>, Vec<String>) {
    let mut tokoh_raw: Vec<String> = Vec::new();
    let mut org_raw: Vec<String> = Vec::new();

    static RE_KV_TOKOH: OnceLock<Regex> = OnceLock::new();
    static RE_KV_ORG: OnceLock<Regex> = OnceLock::new();
    static RE_ROLE_CLAUSE: OnceLock<Regex> = OnceLock::new();
    static RE_NAME_ORG_PAIR: OnceLock<Regex> = OnceLock::new();

    let re_kv_t = RE_KV_TOKOH
        .get_or_init(|| Regex::new(r"(?im)^\s*(?:tokoh|narasumber|aktor)\s*[:=]\s*(.+)$").unwrap());
    let re_kv_o = RE_KV_ORG.get_or_init(|| {
        Regex::new(r"(?im)^\s*(?:organisasi|ormas|kelompok|lsm)\s*[:=]\s*(.+)$").unwrap()
    });
    let re_role = RE_ROLE_CLAUSE.get_or_init(|| {
        Regex::new(
            r"((?-i:(?i:\b(?:dengan\s+(?:narasumber|pembicara)|menghadirkan\s+(?:narasumber|pembicara)|(?:narasumber|pembicara|korlap|koordinator\s+(?:lapangan|aksi|umum)|orator|penanggung\s+jawab|pimpinan\s+aksi)\s*:?|dihadiri\s+oleh|dipimpin(?:\s+oleh)?\s*:?))\s+(?:[A-Z][^\n]+?)))(?:\.\s+(?-i:[A-Z])|;\s*(?i:tuntutan|inti)|$)",
        )
        .unwrap()
    });
    let re_pair = RE_NAME_ORG_PAIR.get_or_init(|| {
        Regex::new(r"^\s*([^(]{2,80}?)\s*\(([^()]{2,120})\)\s*$").unwrap()
    });

    if let Some(cap) = re_kv_t.captures(clean_blok) {
        for part in cap[1].split([';', ',']) {
            let p = normalisasi_spasi(part);
            if !p.is_empty() {
                tokoh_raw.push(p);
            }
        }
    }
    if let Some(cap) = re_kv_o.captures(clean_blok) {
        for part in cap[1].split([';', ',']) {
            let p = normalisasi_spasi(part);
            if !p.is_empty() {
                org_raw.push(p);
            }
        }
    }

    for cap in re_role.captures_iter(clean_blok) {
        let raw_clause = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        // Strip introducer prefix from group 1
        static RE_STRIP_INTRO: OnceLock<Regex> = OnceLock::new();
        let re_intro = RE_STRIP_INTRO.get_or_init(|| {
            Regex::new(
                r"(?i)^(?:dengan\s+(?:narasumber|pembicara)|menghadirkan\s+(?:narasumber|pembicara)|(?:narasumber|pembicara|korlap|koordinator\s+(?:lapangan|aksi|umum)|orator|penanggung\s+jawab|pimpinan\s+aksi)\s*:?|dihadiri\s+oleh|dipimpin(?:\s+oleh)?\s*:?)\s*",
            )
            .unwrap()
        });
        let clause = re_intro.replace(raw_clause, "");
        for seg in split_luar_kurung(&clause) {
            if let Some(pair) = re_pair.captures(&seg) {
                let nama = bersihkan_prefix_nama(&pair[1]);
                let org = bersihkan_prefix_jabatan(&pair[2]);
                if nama.len() >= 3 && !bukan_nama_orang(&nama) {
                    tokoh_raw.push(nama);
                }
                if org.len() >= 2 && !kode_non_organisasi(&org) {
                    tambah_org_unik(&mut org_raw, org);
                }
            } else {
                // Pecah daftar nama dengan konjungsi " dan " bila tidak memiliki tanda kurung
                static RE_DAN_NAMA: OnceLock<Regex> = OnceLock::new();
                let re_dan_nama = RE_DAN_NAMA.get_or_init(|| Regex::new(r"(?i)\s+dan\s+").unwrap());
                for sub_seg in re_dan_nama.split(&seg) {
                    let nama = bersihkan_prefix_nama(sub_seg)
                        .trim_end_matches('.')
                        .trim()
                        .to_string();
                    let kata_list: Vec<&str> = nama.split_whitespace().collect();
                    let semua_kapital = !kata_list.is_empty()
                        && kata_list.len() <= 5
                        && kata_list
                            .iter()
                            .all(|w| w.chars().next().is_some_and(|c| c.is_uppercase()));
                    if nama.len() >= 3
                        && semua_kapital
                        && !bukan_nama_orang(&nama)
                        && !nama.contains('(')
                    {
                        tokoh_raw.push(nama);
                    }
                }
            }
        }
    }

    // Pemindaian umum pola `Nama Orang (Organisasi)` di luar klausa narasumber
    static RE_GEN_PAIR: OnceLock<Regex> = OnceLock::new();
    let re_gen = RE_GEN_PAIR.get_or_init(|| {
        Regex::new(r"\b([A-Z][a-zA-Z'.]+(?:\s+[A-Z][a-zA-Z'.]+){1,3})\s*\(([^()]{2,100})\)").unwrap()
    });
    for cap in re_gen.captures_iter(clean_blok) {
        let nama = normalisasi_spasi(&cap[1]);
        let org = bersihkan_prefix_jabatan(&cap[2]);
        if !bukan_nama_orang(&nama) && !kode_non_organisasi(&org) {
            tokoh_raw.push(nama);
            tambah_org_unik(&mut org_raw, org);
        }
    }

    // Ekstraksi organisasi naratif tanpa tanda kurung (pola `... dari <Org>` dan prefiks jenis organisasi)
    static RE_ORG_DARI: OnceLock<Regex> = OnceLock::new();
    let re_org_dari = RE_ORG_DARI.get_or_init(|| {
        Regex::new(
            r"(?-i:(?i:\b(?:orang|massa|peserta|aktivis|mahasiswa|buruh|warga|anggota|kelompok|gabungan|aksi|unjuk\s+rasa)\s+dari)\s+([A-Z0-9][A-Za-z0-9/&'’.-]*(?:\s+(?:(?:dan|untuk|&)\s+)?[A-Z0-9][A-Za-z0-9/&'’.-]*){0,7}))",
        )
        .unwrap()
    });
    for cap in re_org_dari.captures_iter(clean_blok) {
        let org = bersihkan_kandidat_org(&cap[1]);
        if org.len() >= 3 && !kode_non_organisasi(&org) && !bukan_nama_wilayah_saja(&org, referensi) {
            tambah_org_unik(&mut org_raw, org);
        }
    }

    static RE_ORG_PREFIX: OnceLock<Regex> = OnceLock::new();
    let re_org_prefix = RE_ORG_PREFIX.get_or_init(|| {
        Regex::new(
            r"\b((?:Aliansi|Koalisi|Front|Serikat|Federasi|Konfederasi|Forum|Gerakan|Komite|Konsorsium|Himpunan|Ikatan|Persatuan|Kesatuan|Perhimpunan|Lembaga|Yayasan|Jaringan|Paguyuban|Barisan|Laskar|Majelis|Dewan|BEM|DEMA|SEMA|DPP|DPW|DPD|DPC|GMNI|HMI|PMII|IMM|KAMMI|GMKI|PMKRI|LMND|KSPI|FSPI|KASBI|FSPMI|SPSI|SBSI)\s+[A-Z0-9][A-Za-z0-9/&'’.-]*(?:\s+(?:(?:dan|untuk|&)\s+)?[A-Z0-9][A-Za-z0-9/&'’.-]*){0,7})",
        )
        .unwrap()
    });
    for cap in re_org_prefix.captures_iter(clean_blok) {
        let org = bersihkan_kandidat_org(&cap[1]);
        if org.len() >= 4 && !kode_non_organisasi(&org) {
            tambah_org_unik(&mut org_raw, org);
        }
    }

    // Lengkapi organisasi dari kamus CONTOH_ORGANISASI (`ruang_lingkup`) bila belum tercakup
    let text_lower = format!(" {} ", clean_blok.to_lowercase());
    for kat in &referensi.pohon_kategori {
        for sub in &kat.sub_kategori {
            for kw in sub.ruang_lingkup.split([',', ';']) {
                let kw_clean = normalisasi_spasi(kw);
                let kw_lower = kw_clean.to_lowercase();
                if kw_lower.len() < 3 || kw_lower == "dll" || kw_lower.starts_with("komunitas ") {
                    continue;
                }
                let matched = text_lower.contains(&format!(" {kw_lower} "))
                    || text_lower.contains(&format!("({kw_lower})"))
                    || text_lower.contains(&format!("/{kw_lower})"))
                    || text_lower.contains(&format!(" {kw_lower},"))
                    || text_lower.contains(&format!(" {kw_lower}."));
                if matched {
                    tambah_org_unik(&mut org_raw, kw_clean);
                }
            }
        }
    }

    (
        normalisasi_daftar_tokoh(&tokoh_raw),
        normalisasi_daftar_tokoh(&org_raw),
    )
}

fn bersihkan_kandidat_org(raw: &str) -> String {
    normalisasi_spasi(raw)
        .trim_matches([',', '.', ';', ':', '(', ')'])
        .trim()
        .to_string()
}

fn tambah_org_unik(org_raw: &mut Vec<String>, org_baru: String) {
    let baru_lower = org_baru.to_lowercase();
    if baru_lower.len() < 2 {
        return;
    }
    if org_raw
        .iter()
        .any(|existing| existing.to_lowercase().contains(&baru_lower))
    {
        return;
    }
    // Jika org_baru lebih lengkap dari entri yang sudah ada, ganti yang lama
    org_raw.retain(|existing| {
        let ex_lower = existing.to_lowercase();
        !baru_lower.contains(&ex_lower)
    });
    org_raw.push(org_baru);
}

fn bukan_nama_wilayah_saja(kandidat: &str, referensi: &ReferensiWaParser) -> bool {
    let lower = normalisasi_spasi(kandidat).to_lowercase();
    referensi
        .wilayah
        .iter()
        .any(|w| w.nama.to_lowercase() == lower)
}

fn split_luar_kurung(input: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;

    for ch in input.chars() {
        match ch {
            '(' => {
                depth += 1;
                cur.push(ch);
            }
            ')' => {
                depth = (depth - 1).max(0);
                cur.push(ch);
            }
            ',' | ';' if depth == 0 => {
                let t = normalisasi_spasi(&cur);
                if !t.is_empty() {
                    parts.push(t);
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    let tail = normalisasi_spasi(&cur);
    if !tail.is_empty() {
        parts.push(tail);
    }

    // Pecah juga konjungsi " dan " di luar tanda kurung (mis. "A (Org1) dan B (Org2)")
    static RE_DAN_SPLIT: OnceLock<Regex> = OnceLock::new();
    let re_dan = RE_DAN_SPLIT.get_or_init(|| Regex::new(r"(?i)\)\s+dan\s+").unwrap());
    let mut final_parts = Vec::new();
    for p in parts {
        let replaced = re_dan.replace_all(&p, ")|SPLIT|");
        for sub in replaced.split("|SPLIT|") {
            let s = normalisasi_spasi(sub);
            if !s.is_empty() {
                final_parts.push(s);
            }
        }
    }
    final_parts
}

fn bersihkan_prefix_nama(raw: &str) -> String {
    let mut s = normalisasi_spasi(raw);
    for pref in ["antara lain ", "yaitu ", "yakni ", "dan "] {
        if s.to_lowercase().starts_with(pref) {
            s = s[pref.len()..].trim().to_string();
        }
    }
    s
}

fn bersihkan_prefix_jabatan(raw: &str) -> String {
    let s = normalisasi_spasi(raw);
    let lower = s.to_lowercase();
    for pref in [
        "ketua umum ",
        "ketua ",
        "direktur eksekutif ",
        "direktur ",
        "sekjen ",
        "koordinator lapangan ",
        "koordinator ",
        "korlap ",
        "juru bicara ",
        "jubir ",
    ] {
        if lower.starts_with(pref) && s.len() > pref.len() + 2 {
            return s[pref.len()..].trim().to_string();
        }
    }
    s
}

fn bukan_nama_orang(nama: &str) -> bool {
    let lower = nama.to_lowercase();
    let kata_terlarang_persis = [
        "pada", "hari", "di", "ke", "dari", "oleh", "untuk", "yang", "dengan", "tuntutan",
        "meminta", "mendesak", "orang", "massa", "peserta", "tiap", "aksi",
    ];
    if lower
        .split_whitespace()
        .any(|w| kata_terlarang_persis.contains(&w.trim_matches([',', '.', ';', ':'])))
    {
        return true;
    }

    let kata_non_orang = [
        "diskusi",
        "publik",
        "undang",
        "peraturan",
        "resto",
        "jalan",
        "gedung",
        "partai",
        "aliansi",
        "komite",
        "yayasan",
        "front",
        "serikat",
        "koalisi",
        "papua",
        "aceh",
        "maluku",
        "indonesia",
        "jakarta",
    ];
    kata_non_orang.iter().any(|k| lower.contains(k))
}

fn kode_non_organisasi(org: &str) -> bool {
    let upper = org.trim().to_uppercase();
    matches!(
        upper.as_str(),
        "WIB" | "WITA" | "WIT" | "KEB" | "GAM" | "SARA" | "SDM" | "HAM"
    )
}

#[allow(clippy::type_complexity)]
fn klasifikasi_bidang_topik_sub(
    raw_blok: &str,
    isu_utama: &str,
    clean_blok: &str,
    organisasi: &[String],
    pohon: &[KategoriTreeDto],
) -> (
    Option<i32>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i32>,
    Option<String>,
    Option<String>,
) {
    // 1. Cek hint eksplisit Sub Topik di format key-value
    static RE_KV_SUB: OnceLock<Regex> = OnceLock::new();
    let re_kv = RE_KV_SUB
        .get_or_init(|| Regex::new(r"(?im)^\s*(?:sub\s*topik|sub_topik)\s*[:=]\s*(.+)$").unwrap());
    if let Some(cap) = re_kv.captures(raw_blok) {
        let val = normalisasi_spasi(&cap[1]).to_lowercase();
        for kat in pohon {
            for sub in &kat.sub_kategori {
                if sub.kode.to_lowercase() == val || sub.nama.to_lowercase() == val {
                    return (
                        Some(kat.id),
                        Some(kat.kode.clone()),
                        Some(kat.nama.clone()),
                        Some(sub.topik.clone()),
                        Some(sub.id),
                        Some(sub.kode.clone()),
                        Some(sub.nama.clone()),
                    );
                }
            }
        }
    }

    let full_lower = clean_blok.to_lowercase();
    let head_lower = isu_utama.to_lowercase();
    let org_lower = organisasi.join(" ").to_lowercase();

    let mut best_score: i32 = 0;
    let mut best_pair: Option<(&KategoriTreeDto, &SubKategoriDto)> = None;

    for kat in pohon {
        for sub in &kat.sub_kategori {
            if !sub.aktif {
                continue;
            }
            let mut score: i32 = 0;

            // a. Cocokkan kamus CONTOH_ORGANISASI (`ruang_lingkup`)
            for kw in sub.ruang_lingkup.split([',', ';']) {
                let kw_clean = normalisasi_spasi(kw).to_lowercase();
                if kw_clean.len() < 3 || kw_clean == "dll" {
                    continue;
                }
                if full_lower.contains(&kw_clean) {
                    score += 12;
                    if head_lower.contains(&kw_clean) || org_lower.contains(&kw_clean) {
                        score += 6;
                    }
                }
            }

            // b. Cocokkan kamus kata kunci Laphar per kode Sub Topik
            if let Some((_, kws)) = KATA_KUNCI_SUB_TOPIK
                .iter()
                .find(|(kode, _)| kode.eq_ignore_ascii_case(&sub.kode))
            {
                for kw in *kws {
                    if full_lower.contains(kw) {
                        score += 10;
                        if head_lower.contains(kw) {
                            score += 6;
                        }
                    }
                }
            }

            // c. Cocokkan nama Sub Topik langsung
            let sub_nama_lower = sub.nama.to_lowercase();
            if sub_nama_lower.len() >= 4 && full_lower.contains(&sub_nama_lower) {
                score += 10;
                if head_lower.contains(&sub_nama_lower) {
                    score += 10;
                }
            }

            if score > best_score {
                best_score = score;
                best_pair = Some((kat, sub));
            }
        }
    }

    if best_score == 0 {
        // Fallback aman: cari SB10 (Pendidikan/Diskusi) atau PL10 atau item aktif pertama
        for fallback_kode in ["SB10", "PL10", "ID06"] {
            for kat in pohon {
                if let Some(sub) = kat.sub_kategori.iter().find(|s| s.aktif && s.kode == fallback_kode)
                {
                    best_pair = Some((kat, sub));
                    break;
                }
            }
            if best_pair.is_some() {
                break;
            }
        }
        if best_pair.is_none() {
            if let Some(kat) = pohon.first() {
                if let Some(sub) = kat.sub_kategori.iter().find(|s| s.aktif) {
                    best_pair = Some((kat, sub));
                }
            }
        }
    }

    match best_pair {
        Some((kat, sub)) => (
            Some(kat.id),
            Some(kat.kode.clone()),
            Some(kat.nama.clone()),
            Some(sub.topik.clone()),
            Some(sub.id),
            Some(sub.kode.clone()),
            Some(sub.nama.clone()),
        ),
        None => (None, None, None, None, None, None, None),
    }
}

fn hitung_tingkat_ancaman(clean_blok: &str, sub_kode: Option<&str>) -> i16 {
    let lower = clean_blok.to_lowercase();
    if [
        "teror bom",
        "ledakan bom",
        "senjata api",
        "senpi",
        "muhandak",
        "kontak tembak",
        "penyerangan bersenjata",
    ]
    .iter()
    .any(|k| lower.contains(k))
        || matches!(sub_kode, Some("HK01" | "HK07" | "HK08"))
    {
        return 4;
    }

    if [
        "bentrok",
        "tawuran",
        "kericuhan",
        "anarkis",
        "luka-luka",
        "pengrusakan",
        "penistaan agama",
        "perselisihan tni",
        "oknum tni",
        "oknum polri",
    ]
    .iter()
    .any(|k| lower.contains(k))
        || matches!(sub_kode, Some("SB07" | "SB14" | "SB16" | "HK09"))
    {
        return 3;
    }

    if [
        "unjuk rasa",
        "demonstrasi",
        "aksi massa",
        "diskusi",
        "ancaman",
        "intimidasi",
        "kekerasan",
        "pelanggaran ham",
        "militerisasi",
        "sengketa",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        return 2;
    }

    1
}

fn deteksi_non_strategis(clean_blok: &str) -> Option<String> {
    let lower = clean_blok.to_lowercase();
    let seremonial_cues = [
        "upacara bendera",
        "apel pagi",
        "rapat koordinasi rutin kelurahan",
        "rapat anggaran rutin",
        "serah terima jabatan rutin",
        "kegiatan seremonial",
    ];
    let strategis_cues = [
        "ancaman",
        "konflik",
        "bentrok",
        "unjuk rasa",
        "demonstrasi",
        "ham",
        "teror",
        "kekerasan",
        "intimidasi",
        "sengketa",
    ];

    if seremonial_cues.iter().any(|k| lower.contains(k))
        && !strategis_cues.iter().any(|k| lower.contains(k))
    {
        Some(
            "Terdeteksi indikasi giat rutin/seremonial (evaluasi apakah bernilai strategis sebelum disimpan)"
                .into(),
        )
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn bangun_unsur_bidiasibame(
    tanggal: NaiveDate,
    tanggal_terdeteksi: bool,
    waktu_kejadian: Option<&str>,
    lokasi_detail: Option<&str>,
    wilayah_nama: Option<&str>,
    isu_utama: &str,
    tokoh: &[String],
    organisasi: &[String],
    jumlah_peserta: Option<i32>,
    clean_blok: &str,
) -> UnsurBidiasibameDto {
    let bi = if tanggal_terdeteksi {
        Some(match waktu_kejadian {
            Some(w) => format!("{} ({w})", tanggal.format("%d-%m-%Y")),
            None => tanggal.format("%d-%m-%Y").to_string(),
        })
    } else {
        waktu_kejadian.map(str::to_string)
    };

    let di = match (lokasi_detail, wilayah_nama) {
        (Some(l), Some(w)) => Some(format!("{l} [{w}]")),
        (Some(l), None) => Some(l.to_string()),
        (None, Some(w)) => Some(w.to_string()),
        (None, None) => None,
    };

    let a = if isu_utama.len() >= 5 {
        Some(isu_utama.to_string())
    } else {
        None
    };

    let si = if !tokoh.is_empty() || !organisasi.is_empty() {
        let mut parts = Vec::new();
        if !tokoh.is_empty() {
            parts.push(format!("Tokoh: {}", tokoh.join(", ")));
        }
        if !organisasi.is_empty() {
            parts.push(format!("Org: {}", organisasi.join(", ")));
        }
        Some(parts.join(" | "))
    } else {
        None
    };

    static RE_BA: OnceLock<Regex> = OnceLock::new();
    let re_ba = RE_BA.get_or_init(|| {
        Regex::new(
            r"(?i)\b((?:inti\s+penyampaian|mengakibatkan|dampak|kronologi|berlangsung\s+dengan)[^.\n]{5,220})",
        )
        .unwrap()
    });
    let ba_detail = re_ba
        .captures(clean_blok)
        .map(|c| normalisasi_spasi(&c[1]));
    let ba = match (jumlah_peserta, ba_detail) {
        (Some(jml), Some(det)) => Some(format!("Dihadiri {jml} orang; {det}")),
        (Some(jml), None) => Some(format!("Dihadiri {jml} orang")),
        (None, Some(det)) => Some(det),
        (None, None) => None,
    };

    static RE_ME: OnceLock<Regex> = OnceLock::new();
    let re_me = RE_ME.get_or_init(|| {
        Regex::new(
            r"(?i)\b((?:tuntutan\s*:?|momentum|dalam\s+rangka|dipicu\s+oleh|diduga\s+dipicu|latar\s+belakang|menuntut|mendesak|meminta\s+(?:pengusutan|agar|pemerintah|aparat|kpk|pencabutan|pembatalan)|menolak|memprotes|guna\s+menjaga|oleh\s+karena\s+itu|karena\s+(?:adanya|ancaman|kasus))[^.\n]{5,220})",
        )
        .unwrap()
    });
    let me = re_me
        .captures(clean_blok)
        .map(|c| normalisasi_spasi(&c[1]));

    let skor_kelengkapan = [&bi, &di, &a, &si, &ba, &me]
        .iter()
        .filter(|x| x.is_some())
        .count() as u8;

    UnsurBidiasibameDto {
        bi,
        di,
        a,
        si,
        ba,
        me,
        skor_kelengkapan,
    }
}
