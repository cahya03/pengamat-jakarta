-- ============================================================================
-- SIGAP-INTEL: Migrasi 0007 - Struktur 3 Tingkat: Bidang -> Topik -> Sub Topik
-- ============================================================================
-- 1. ref_kategori     = BIDANG (IDEOLOGI, POLITIK, EKONOMI, SOSBUD, HANKAM)
-- 2. ref_sub_kategori = TOPIK (kolom `topik`) + SUB TOPIK (kolom `nama`, dengan `kode` unik)

ALTER TABLE public.ref_sub_kategori
    ADD COLUMN IF NOT EXISTS topik TEXT NOT NULL DEFAULT '';

CREATE INDEX IF NOT EXISTS idx_ref_sub_kategori_topik
    ON public.ref_sub_kategori (kategori_id, topik, urutan);

-- Tambahkan kolom `topik` di akhir view `v_isu` agar security_invoker & grant tetap utuh
CREATE OR REPLACE VIEW public.v_isu AS
SELECT
    i.no,
    i.tanggal,
    w.nama AS kabupaten_kota,
    k.kode AS kategori_kode,
    k.nama AS kategori,
    sk.kode AS sub_kategori_kode,
    sk.nama AS sub_kategori,
    i.isu_utama,
    i.ringkasan,
    i.tokoh,
    i.sumber,
    i.tingkat_ancaman,
    i.wilayah_id,
    k.id AS kategori_id,
    i.sub_kategori_id,
    i.import_batch_id,
    i.created_by,
    i.created_at,
    i.updated_at,
    i.search_tsv,
    sk.topik AS topik
FROM public.isu i
JOIN public.ref_wilayah w ON w.id = i.wilayah_id
JOIN public.ref_sub_kategori sk ON sk.id = i.sub_kategori_id
JOIN public.ref_kategori k ON k.id = sk.kategori_id
WHERE i.deleted_at IS NULL;

-- Sinkronisasi otomatis ke 5 Bidang & 59 Sub Topik apabila database sudah ter-seed sebelumnya
DO $$
DECLARE
    v_id_id INT;
    v_id_pl INT;
    v_id_ek INT;
    v_id_sb INT;
    v_id_hk INT;
BEGIN
    IF EXISTS (SELECT 1 FROM public.ref_kategori) THEN
        INSERT INTO public.ref_kategori (kode, nama, urutan, aktif)
        VALUES
            ('ID', 'IDEOLOGI', 1, true),
            ('PL', 'POLITIK', 2, true),
            ('EK', 'EKONOMI', 3, true),
            ('SB', 'SOSBUD', 4, true),
            ('HK', 'HANKAM', 5, true)
        ON CONFLICT (kode) DO UPDATE SET
            nama = EXCLUDED.nama,
            urutan = EXCLUDED.urutan,
            aktif = true;

        SELECT id INTO v_id_id FROM public.ref_kategori WHERE kode = 'ID';
        SELECT id INTO v_id_pl FROM public.ref_kategori WHERE kode = 'PL';
        SELECT id INTO v_id_ek FROM public.ref_kategori WHERE kode = 'EK';
        SELECT id INTO v_id_sb FROM public.ref_kategori WHERE kode = 'SB';
        SELECT id INTO v_id_hk FROM public.ref_kategori WHERE kode = 'HK';

        -- Bersihkan agg_harian & hapus baris lama di luar 59 kode baku yang belum direferensikan isu/peringatan
        DELETE FROM public.agg_harian a
        USING public.ref_sub_kategori sk
        WHERE a.sub_kategori_id = sk.id
          AND sk.kode NOT IN (
              'ID01','ID02','ID03','ID04','ID05',
              'PL01','PL02','PL03','PL04','PL05','PL06','PL07','PL08','PL09','PL10','PL11','PL12',
              'EK01','EK02','EK03','EK04','EK05','EK06','EK07','EK08','EK09','EK10','EK11','EK12','EK13','EK14','EK15','EK16',
              'SB01','SB02','SB03','SB04','SB05','SB06','SB07','SB08','SB09','SB10','SB11','SB12','SB13','SB14','SB15','SB16',
              'HK01','HK02','HK03','HK04','HK05','HK06','HK07','HK08','HK09','HK10'
          )
          AND NOT EXISTS (SELECT 1 FROM public.isu i WHERE i.sub_kategori_id = sk.id);

        DELETE FROM public.ref_sub_kategori sk
        WHERE sk.kode NOT IN (
            'ID01','ID02','ID03','ID04','ID05',
            'PL01','PL02','PL03','PL04','PL05','PL06','PL07','PL08','PL09','PL10','PL11','PL12',
            'EK01','EK02','EK03','EK04','EK05','EK06','EK07','EK08','EK09','EK10','EK11','EK12','EK13','EK14','EK15','EK16',
            'SB01','SB02','SB03','SB04','SB05','SB06','SB07','SB08','SB09','SB10','SB11','SB12','SB13','SB14','SB15','SB16',
            'HK01','HK02','HK03','HK04','HK05','HK06','HK07','HK08','HK09','HK10'
        )
        AND NOT EXISTS (SELECT 1 FROM public.isu i WHERE i.sub_kategori_id = sk.id)
        AND NOT EXISTS (SELECT 1 FROM public.peringatan p WHERE p.sub_kategori_id = sk.id);

        UPDATE public.ref_sub_kategori sk
        SET aktif = false
        WHERE sk.kode NOT IN (
            'ID01','ID02','ID03','ID04','ID05',
            'PL01','PL02','PL03','PL04','PL05','PL06','PL07','PL08','PL09','PL10','PL11','PL12',
            'EK01','EK02','EK03','EK04','EK05','EK06','EK07','EK08','EK09','EK10','EK11','EK12','EK13','EK14','EK15','EK16',
            'SB01','SB02','SB03','SB04','SB05','SB06','SB07','SB08','SB09','SB10','SB11','SB12','SB13','SB14','SB15','SB16',
            'HK01','HK02','HK03','HK04','HK05','HK06','HK07','HK08','HK09','HK10'
        );

        INSERT INTO public.ref_sub_kategori (
            kategori_id, kode, topik, nama, ruang_lingkup, urutan, bobot_peringatan, prioritas, aktif
        )
        VALUES
            -- IDEOLOGI (5)
            (v_id_id, 'ID01', 'RAKA', 'Pok Idpol (FPI, GNPF Ulama, Persada 212, HTI, FUI, API, DSKS, dll)', '', 1, 3, true, true),
            (v_id_id, 'ID02', 'RAKA', 'Pok Teror (JAD, JAS, JAT, NII, MMI, dll)', '', 2, 3, true, true),
            (v_id_id, 'ID03', 'RAKI', 'Pok eks PKI (YPKP 65, Sekber 65, dll)', '', 3, 3, true, true),
            (v_id_id, 'ID04', 'RAKI', 'Soskom (PRD, LMND, dll)', '', 4, 1, false, true),
            (v_id_id, 'ID05', 'RALA', 'LSM, Pegiat HAM, Kontras, YLBHI, Walhi, Koalisi Masyarakat Sipil, dll', '', 5, 1, false, true),
            -- POLITIK (12)
            (v_id_pl, 'PL01', 'ORPOL', 'Giat Parpol', '', 1, 1, false, true),
            (v_id_pl, 'PL02', 'ORPOL', 'Sengketa/dualisme pimpinan parpol', '', 2, 1, false, true),
            (v_id_pl, 'PL03', 'ORPOL', 'Manuver parpol terhadap pemerintahan', '', 3, 1, false, true),
            (v_id_pl, 'PL04', 'ORMAS/LSM', 'Data Ormas/LSM/NGO', '', 4, 1, false, true),
            (v_id_pl, 'PL05', 'ORMAS/LSM', 'Manuver Ormas terhadap pemerintah', '', 5, 1, false, true),
            (v_id_pl, 'PL06', 'ORMAS/LSM', 'Sengketa Ormas/LSM', '', 6, 1, false, true),
            (v_id_pl, 'PL07', 'PEMERINTAHAN', 'Legislatif', '', 7, 1, false, true),
            (v_id_pl, 'PL08', 'PEMERINTAHAN', 'Eksekutif', '', 8, 1, false, true),
            (v_id_pl, 'PL09', 'PEMERINTAHAN', 'Yudikatif', '', 9, 1, false, true),
            (v_id_pl, 'PL10', 'PEMERINTAHAN', 'Kebijakan pemerintah terhadap masyarakat', '', 10, 1, false, true),
            (v_id_pl, 'PL11', 'PEMERINTAHAN', 'Pemilu & Pilkada', '', 11, 3, true, true),
            (v_id_pl, 'PL12', 'PEMERINTAHAN', 'Manuver politik', '', 12, 1, false, true),
            -- EKONOMI (16)
            (v_id_ek, 'EK01', 'MAKRO', 'Terkait APBN', '', 1, 1, false, true),
            (v_id_ek, 'EK02', 'MAKRO', 'Utang pemerintah', '', 2, 1, false, true),
            (v_id_ek, 'EK03', 'MAKRO', 'Cadangan devisa', '', 3, 1, false, true),
            (v_id_ek, 'EK04', 'MAKRO', 'Perdagangan nasional/Neraca Perdagangan', '', 4, 1, false, true),
            (v_id_ek, 'EK05', 'MAKRO', 'Nilai rupiah', '', 5, 1, false, true),
            (v_id_ek, 'EK06', 'MAKRO', 'Inflasi', '', 6, 1, false, true),
            (v_id_ek, 'EK07', 'MAKRO', 'Harga minyak dunia', '', 7, 1, false, true),
            (v_id_ek, 'EK08', 'MAKRO', 'IHSG', '', 8, 1, false, true),
            (v_id_ek, 'EK09', 'MIKRO', 'Industri', '', 9, 1, false, true),
            (v_id_ek, 'EK10', 'MIKRO', 'Peternakan', '', 10, 1, false, true),
            (v_id_ek, 'EK11', 'MIKRO', 'Koperasi', '', 11, 1, false, true),
            (v_id_ek, 'EK12', 'MIKRO', 'UMKM', '', 12, 1, false, true),
            (v_id_ek, 'EK13', 'MIKRO', 'Ritel', '', 13, 1, false, true),
            (v_id_ek, 'EK14', 'MIKRO', 'Waralaba/Franchise', '', 14, 1, false, true),
            (v_id_ek, 'EK15', 'MIKRO', 'Pasar tradisional', '', 15, 1, false, true),
            (v_id_ek, 'EK16', 'MIKRO', 'Investasi ilegal dan pinjaman online ilegal', '', 16, 1, false, true),
            -- SOSBUD (16)
            (v_id_sb, 'SB01', 'SDM', 'Ketenagakerjaan', '', 1, 1, false, true),
            (v_id_sb, 'SB02', 'SDM', 'PMI', '', 2, 1, false, true),
            (v_id_sb, 'SB03', 'SDM', 'TKA', '', 3, 1, false, true),
            (v_id_sb, 'SB04', 'SDM', 'Bencana alam', '', 4, 3, true, true),
            (v_id_sb, 'SB05', 'SDM', 'Transportasi', '', 5, 1, false, true),
            (v_id_sb, 'SB06', 'SDM', 'Lahan/Tambang', '', 6, 1, false, true),
            (v_id_sb, 'SB07', 'SDM', 'Bentrok', '', 7, 3, true, true),
            (v_id_sb, 'SB08', 'SDM', 'Unjuk rasa', '', 8, 3, true, true),
            (v_id_sb, 'SB09', 'SDM', 'Media Massa', '', 9, 1, false, true),
            (v_id_sb, 'SB10', 'SDM', 'Pendidikan', '', 10, 1, false, true),
            (v_id_sb, 'SB11', 'HUKUM', 'Narkoba', '', 11, 1, false, true),
            (v_id_sb, 'SB12', 'HUKUM', 'Korupsi', '', 12, 1, false, true),
            (v_id_sb, 'SB13', 'HUKUM', 'Hukum', '', 13, 1, false, true),
            (v_id_sb, 'SB14', 'SARA', 'Bentrok antar suku, agama, ras, golongan, kelompok', '', 14, 3, true, true),
            (v_id_sb, 'SB15', 'SARA', 'Pendirian Rumah Ibadah', '', 15, 1, false, true),
            (v_id_sb, 'SB16', 'SARA', 'Penistaan Agama', '', 16, 3, true, true),
            -- HANKAM (10)
            (v_id_hk, 'HK01', 'SEPARATIS PAPUA (KEB)', 'Front Bersenjata', '', 1, 3, true, true),
            (v_id_hk, 'HK02', 'SEPARATIS PAPUA (KEB)', 'Front Politik', '', 2, 1, false, true),
            (v_id_hk, 'HK03', 'SEPARATIS PAPUA (KEB)', 'Front Clandestine', '', 3, 1, false, true),
            (v_id_hk, 'HK04', 'SEPARATIS ACEH (GAM)', 'Giat eks GAM', '', 4, 1, false, true),
            (v_id_hk, 'HK05', 'SEPARATIS ACEH (GAM)', 'Parpol simpatisan eks GAM', '', 5, 1, false, true),
            (v_id_hk, 'HK06', 'SEPARATIS MALUKU', 'Giat simpatisan RMS/FKM', '', 6, 1, false, true),
            (v_id_hk, 'HK07', 'HANKAM UMUM', 'Terorisme', '', 7, 3, true, true),
            (v_id_hk, 'HK08', 'HANKAM UMUM', 'Senpi dan Muhandak', '', 8, 3, true, true),
            (v_id_hk, 'HK09', 'HANKAM UMUM', 'Permasalahan TNI-Polri', '', 9, 3, true, true),
            (v_id_hk, 'HK10', 'HANKAM UMUM', 'Permasalahan Hankam lainnya', '', 10, 1, false, true)
        ON CONFLICT (kode) DO UPDATE SET
            kategori_id = EXCLUDED.kategori_id,
            topik = EXCLUDED.topik,
            nama = EXCLUDED.nama,
            ruang_lingkup = EXCLUDED.ruang_lingkup,
            urutan = EXCLUDED.urutan,
            bobot_peringatan = EXCLUDED.bobot_peringatan,
            prioritas = EXCLUDED.prioritas,
            aktif = true;

        PERFORM public.refresh_agg_harian(NULL, NULL);
    END IF;
END $$;
