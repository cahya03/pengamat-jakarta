-- ============================================================================
-- SIGAP-INTEL: Migrasi 0010 - Jenis Aturan Early Warning `organisasi_berulang`
-- (100% non-destruktif: tidak mengubah atau menghapus data isu / referensi)
-- ============================================================================

ALTER TABLE public.aturan_peringatan
    DROP CONSTRAINT IF EXISTS aturan_peringatan_jenis_check;

ALTER TABLE public.aturan_peringatan
    ADD CONSTRAINT aturan_peringatan_jenis_check CHECK (jenis IN (
        'lonjakan_volume',
        'konvergensi_wilayah',
        'konvergensi_kategori',
        'tokoh_berulang',
        'organisasi_berulang'
    ));

INSERT INTO public.aturan_peringatan (
    nama, jenis, sub_kategori_ids, z_waspada, z_siaga, z_awas,
    min_wilayah, jendela_jam, min_kemunculan_tokoh, bobot_tambahan, aktif
)
SELECT
    'Organisasi Berulang Intensitas Tinggi', 'organisasi_berulang', '{}',
    2.0, 3.0, 4.0, 1, 168, 3, 5, true
WHERE NOT EXISTS (
    SELECT 1 FROM public.aturan_peringatan WHERE jenis = 'organisasi_berulang'
);
