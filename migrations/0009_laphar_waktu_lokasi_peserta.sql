-- ============================================================================
-- SIGAP-INTEL: Migrasi 0009 - Waktu Kejadian, Lokasi Detail & Jumlah Peserta
-- ============================================================================

ALTER TABLE public.isu
    ADD COLUMN IF NOT EXISTS waktu_kejadian TEXT NULL,
    ADD COLUMN IF NOT EXISTS lokasi_detail TEXT NULL,
    ADD COLUMN IF NOT EXISTS jumlah_peserta INT NULL CHECK (jumlah_peserta IS NULL OR jumlah_peserta >= 0);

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
        coalesce(NEW.lokasi_detail, '') || ' ' ||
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
    i.organisasi AS organisasi,
    i.waktu_kejadian,
    i.lokasi_detail,
    i.jumlah_peserta
FROM public.isu i
JOIN public.ref_wilayah w ON w.id = i.wilayah_id
JOIN public.ref_sub_kategori sk ON sk.id = i.sub_kategori_id
JOIN public.ref_kategori k ON k.id = sk.kategori_id
WHERE i.deleted_at IS NULL;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM public.ref_sub_kategori WHERE kode IN ('ID05', 'ID06')) THEN
        UPDATE public.ref_sub_kategori
        SET ruang_lingkup = 'YLBHI, Walhi, LBH, ICW, Celios, Elsam, Lokataru'
        WHERE kode = 'ID05';

        UPDATE public.ref_sub_kategori
        SET ruang_lingkup = 'Kontras, Imparsial, KASUM, Amnesty, Komnas HAM, SETARA Institute, Yayasan Bung Hatta, Komunitas Pegiat HAM'
        WHERE kode = 'ID06';
    END IF;
END $$;
