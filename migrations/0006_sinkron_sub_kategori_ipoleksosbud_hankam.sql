-- ============================================================================
-- SIGAP-INTEL: Migrasi 0006 - Sinkronisasi Sub-Kategori IPOLEKSOSBUD HANKAM Satgas
-- ============================================================================
-- Jika database sebelumnya sudah di-seed dengan 68 sub-kategori lama,
-- bersihkan sub-kategori lama yang belum dipakai, nonaktifkan yang sudah memiliki
-- histori isu/peringatan, dan perbarui ke 18 sub-kategori baku Satgas.
-- Pada database baru (kosong), blok ini tidak melakukan apa-apa dan menyerahkan
-- pengisian awal ke `cargo run -- seed` (`seed/KATEGORI.xlsx`).

DO $$
DECLARE
    v_id_id INT;
    v_id_pl INT;
    v_id_ek INT;
    v_id_sb INT;
    v_id_hk INT;
BEGIN
    IF EXISTS (
        SELECT 1 FROM public.ref_sub_kategori
        WHERE kode IN ('ID04', 'PL04', 'EK03', 'SB04', 'HK08', 'HK14')
           OR nama = 'PANCASILA DAN IDEOLOGI NEGARA'
    ) THEN
        -- 1. Pastikan 5 kategori utama selaras dengan taksonomi IPOLEKSOSBUD HANKAM Satgas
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

        -- 2. Bersihkan baris agg_harian pada sub-kategori lama yang tidak memiliki isu aktif
        DELETE FROM public.agg_harian a
        USING public.ref_sub_kategori sk
        WHERE a.sub_kategori_id = sk.id
          AND sk.kode NOT IN (
              'ID01', 'ID02', 'ID03',
              'PL01', 'PL02', 'PL03',
              'EK01', 'EK02',
              'SB01', 'SB02', 'SB03',
              'HK01', 'HK02', 'HK03', 'HK04', 'HK05', 'HK06', 'HK07'
          )
          AND NOT EXISTS (
              SELECT 1 FROM public.isu i WHERE i.sub_kategori_id = sk.id
          );

        -- 3. Hapus sub-kategori lama yang sama sekali tidak direferensikan oleh isu maupun peringatan
        DELETE FROM public.ref_sub_kategori sk
        WHERE sk.kode NOT IN (
            'ID01', 'ID02', 'ID03',
            'PL01', 'PL02', 'PL03',
            'EK01', 'EK02',
            'SB01', 'SB02', 'SB03',
            'HK01', 'HK02', 'HK03', 'HK04', 'HK05', 'HK06', 'HK07'
        )
        AND NOT EXISTS (
            SELECT 1 FROM public.isu i WHERE i.sub_kategori_id = sk.id
        )
        AND NOT EXISTS (
            SELECT 1 FROM public.peringatan p WHERE p.sub_kategori_id = sk.id
        );

        -- 4. Nonaktifkan sisa sub-kategori lama bila sudah terlanjur direferensikan histori isu/peringatan
        UPDATE public.ref_sub_kategori sk
        SET aktif = false
        WHERE sk.kode NOT IN (
            'ID01', 'ID02', 'ID03',
            'PL01', 'PL02', 'PL03',
            'EK01', 'EK02',
            'SB01', 'SB02', 'SB03',
            'HK01', 'HK02', 'HK03', 'HK04', 'HK05', 'HK06', 'HK07'
        );

        -- 5. Upsert 18 sub-kategori baku Satgas IPOLEKSOSBUD HANKAM
        INSERT INTO public.ref_sub_kategori (
            kategori_id, kode, nama, ruang_lingkup, urutan, bobot_peringatan, prioritas, aktif
        )
        VALUES
            -- IDEOLOGI
            (v_id_id, 'ID01', 'RAKA', 'Pok Idpol: FPI, GNPF Ulama, Persada 212, HTI, FUI, API, DSKS, dll.; Pok Teror: JAD, JAS, JAT, NII, MMI, dll.', 1, 3, true, true),
            (v_id_id, 'ID02', 'RAKI', 'Pok eks PKI: YPKP 65, Sekber 65, dll.; Soskom: PRD, LMND, dll.', 2, 3, true, true),
            (v_id_id, 'ID03', 'RALA', 'LSM, Pegiat HAM, Kontras, YLBHI, Walhi, Koalisi Masyarakat Sipil, dll.', 3, 1, false, true),
            -- POLITIK
            (v_id_pl, 'PL01', 'ORPOL', 'Giat Parpol; Sengketa/dualisme pimpinan parpol; Manuver parpol terhadap pemerintahan.', 1, 1, false, true),
            (v_id_pl, 'PL02', 'ORMAS/LSM', 'Data Ormas/LSM/NGO; Manuver Ormas terhadap pemerintah; Sengketa Ormas/LSM.', 2, 1, false, true),
            (v_id_pl, 'PL03', 'PEMERINTAHAN', 'Legislatif; Eksekutif; Yudikatif; Kebijakan pemerintah terhadap masyarakat; Pemilu & Pilkada; Manuver politik.', 3, 1, false, true),
            -- EKONOMI
            (v_id_ek, 'EK01', 'MAKRO', 'Terkait APBN; Utang pemerintah; Cadangan devisa; Perdagangan nasional/Neraca Perdagangan; Nilai rupiah; Inflasi; Harga minyak dunia; IHSG.', 1, 1, false, true),
            (v_id_ek, 'EK02', 'MIKRO', 'Industri; Peternakan; Koperasi; UMKM; Ritel; Waralaba/Franchise; Pasar tradisional; Investasi ilegal dan pinjaman online ilegal.', 2, 1, false, true),
            -- SOSBUD
            (v_id_sb, 'SB01', 'SDM', 'Ketenagakerjaan; PMI; TKA; Bencana alam; Transportasi; Lahan/Tambang; Bentrok; Unjuk rasa; Media Massa; Pendidikan.', 1, 3, true, true),
            (v_id_sb, 'SB02', 'HUKUM', 'Narkoba; Korupsi; Hukum.', 2, 1, false, true),
            (v_id_sb, 'SB03', 'SARA', 'Bentrok antar suku, agama, ras, golongan, kelompok; Pendirian Rumah Ibadah; Penistaan Agama.', 3, 3, true, true),
            -- HANKAM
            (v_id_hk, 'HK01', 'SEPARATIS PAPUA (KEB)', 'Front Bersenjata; Front Politik; Front Clandestine.', 1, 3, true, true),
            (v_id_hk, 'HK02', 'SEPARATIS ACEH (GAM)', 'Giat eks GAM; Parpol simpatisan eks GAM, dll.', 2, 3, true, true),
            (v_id_hk, 'HK03', 'SEPARATIS MALUKU', 'Giat simpatisan RMS/FKM.', 3, 3, true, true),
            (v_id_hk, 'HK04', 'TERORISME', 'Ancaman, aksi, jaringan, dan penanganan terorisme.', 4, 3, true, true),
            (v_id_hk, 'HK05', 'SENPI DAN MUHANDAK', 'Peredaran, kepemilikan, penyalahgunaan, dan pengamanan senjata api serta amunisi dan bahan peledak.', 5, 3, true, true),
            (v_id_hk, 'HK06', 'PERMASALAHAN TNI-POLRI', 'Insiden, perselisihan, pelanggaran, maupun dinamika sinergitas TNI-Polri dan masyarakat.', 6, 3, true, true),
            (v_id_hk, 'HK07', 'PERMASALAHAN HANKAM LAINNYA', 'Permasalahan pertahanan dan keamanan strategis lainnya.', 7, 1, false, true)
        ON CONFLICT (kode) DO UPDATE SET
            kategori_id = EXCLUDED.kategori_id,
            nama = EXCLUDED.nama,
            ruang_lingkup = EXCLUDED.ruang_lingkup,
            urutan = EXCLUDED.urutan,
            bobot_peringatan = EXCLUDED.bobot_peringatan,
            prioritas = EXCLUDED.prioritas,
            aktif = true;

        PERFORM public.refresh_agg_harian(NULL, NULL);
    END IF;
END $$;
