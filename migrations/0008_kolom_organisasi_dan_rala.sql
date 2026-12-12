-- ============================================================================
-- SIGAP-INTEL: Migrasi 0008 - Kolom Organisasi & Taksonomi Ideologi Opsi A
-- ============================================================================

ALTER TABLE public.isu
    ADD COLUMN IF NOT EXISTS organisasi TEXT[] NOT NULL DEFAULT '{}';

CREATE INDEX IF NOT EXISTS idx_isu_organisasi
    ON public.isu USING GIN (organisasi);

ALTER TABLE public.import_staging
    ADD COLUMN IF NOT EXISTS organisasi TEXT[] NOT NULL DEFAULT '{}';

CREATE OR REPLACE FUNCTION public.sigap_isu_before_write()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    NEW.updated_at = now();
    NEW.search_tsv = to_tsvector(
        'simple',
        coalesce(NEW.isu_utama, '') || ' ' ||
        coalesce(NEW.ringkasan, '') || ' ' ||
        coalesce(array_to_string(NEW.tokoh, ' '), '') || ' ' ||
        coalesce(array_to_string(NEW.organisasi, ' '), '') || ' ' ||
        coalesce(NEW.sumber, '')
    );
    RETURN NEW;
END;
$$;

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
    sk.topik AS topik,
    i.organisasi AS organisasi
FROM public.isu i
JOIN public.ref_wilayah w ON w.id = i.wilayah_id
JOIN public.ref_sub_kategori sk ON sk.id = i.sub_kategori_id
JOIN public.ref_kategori k ON k.id = sk.kategori_id
WHERE i.deleted_at IS NULL;

DO $$
DECLARE
    v_id_id INT;
    v_id_hk INT;
BEGIN
    IF EXISTS (SELECT 1 FROM public.ref_kategori) THEN
        SELECT id INTO v_id_id FROM public.ref_kategori WHERE kode = 'ID';
        SELECT id INTO v_id_hk FROM public.ref_kategori WHERE kode = 'HK';

        IF v_id_id IS NOT NULL THEN
            INSERT INTO public.ref_sub_kategori (
                kategori_id, kode, topik, nama, ruang_lingkup, urutan, bobot_peringatan, prioritas, aktif
            )
            VALUES
                (v_id_id, 'ID01', 'RAKA', 'Pok Idpol', 'FPI, GNPF Ulama, Persada 212, HTI, FUI, API, DSKS', 1, 3, true, true),
                (v_id_id, 'ID02', 'RAKA', 'Pok Teror', 'JAD, JAS, JAT, NII, MMI', 2, 3, true, true),
                (v_id_id, 'ID03', 'RAKI', 'Pok eks PKI', 'YPKP 65, Sekber 65', 3, 3, true, true),
                (v_id_id, 'ID04', 'RAKI', 'Soskom', 'PRD, LMND', 4, 1, false, true),
                (v_id_id, 'ID05', 'RALA', 'LSM / NGO', 'YLBHI, Walhi, LBH', 5, 1, false, true),
                (v_id_id, 'ID06', 'RALA', 'Pegiat HAM', 'Kontras, Komunitas Pegiat HAM', 6, 1, false, true),
                (v_id_id, 'ID07', 'RALA', 'Koalisi Masyarakat Sipil', 'Koalisi Masyarakat Sipil, Aliansi Ekstra-Parlementer', 7, 1, false, true)
            ON CONFLICT (kode) DO UPDATE SET
                kategori_id = EXCLUDED.kategori_id,
                topik = EXCLUDED.topik,
                nama = EXCLUDED.nama,
                ruang_lingkup = EXCLUDED.ruang_lingkup,
                urutan = EXCLUDED.urutan,
                bobot_peringatan = EXCLUDED.bobot_peringatan,
                prioritas = EXCLUDED.prioritas,
                aktif = true;
        END IF;

        IF v_id_hk IS NOT NULL THEN
            UPDATE public.ref_sub_kategori
            SET ruang_lingkup = 'KEB, KKB, OPM, TPNPB'
            WHERE kategori_id = v_id_hk AND kode IN ('HK01', 'HK02', 'HK03');

            UPDATE public.ref_sub_kategori
            SET ruang_lingkup = 'GAM, KPA'
            WHERE kategori_id = v_id_hk AND kode IN ('HK04', 'HK05');

            UPDATE public.ref_sub_kategori
            SET ruang_lingkup = 'RMS, FKM'
            WHERE kategori_id = v_id_hk AND kode = 'HK06';
        END IF;
    END IF;
END $$;
