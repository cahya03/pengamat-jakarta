-- ============================================================================
-- SIGAP-INTEL: Migrasi 0004 - Agregasi Dashboard, Early Warning & Audit Akses
-- ============================================================================

-- Tabel agregat harian level Kabupaten/Kota x Sub-Kategori (untuk dashboard < 2 detik)
CREATE TABLE IF NOT EXISTS public.agg_harian (
    tanggal DATE NOT NULL,
    wilayah_id INT NOT NULL REFERENCES public.ref_wilayah(id),
    sub_kategori_id INT NOT NULL REFERENCES public.ref_sub_kategori(id),
    jumlah INT NOT NULL DEFAULT 0,
    PRIMARY KEY (tanggal, wilayah_id, sub_kategori_id)
);

CREATE INDEX IF NOT EXISTS idx_agg_harian_sub_kat
    ON public.agg_harian (sub_kategori_id, tanggal DESC);

-- Fungsi refresh agregat (dapat dipanggil inkremental per rentang tanggal atau penuh)
CREATE OR REPLACE FUNCTION public.refresh_agg_harian(p_dari DATE DEFAULT NULL, p_sampai DATE DEFAULT NULL)
RETURNS VOID
LANGUAGE plpgsql
AS $$
BEGIN
    IF p_dari IS NULL OR p_sampai IS NULL THEN
        TRUNCATE TABLE public.agg_harian;
        INSERT INTO public.agg_harian (tanggal, wilayah_id, sub_kategori_id, jumlah)
        SELECT tanggal, wilayah_id, sub_kategori_id, COUNT(*)::INT
        FROM public.isu
        WHERE deleted_at IS NULL
        GROUP BY tanggal, wilayah_id, sub_kategori_id;
    ELSE
        DELETE FROM public.agg_harian
        WHERE tanggal BETWEEN p_dari AND p_sampai;

        INSERT INTO public.agg_harian (tanggal, wilayah_id, sub_kategori_id, jumlah)
        SELECT tanggal, wilayah_id, sub_kategori_id, COUNT(*)::INT
        FROM public.isu
        WHERE deleted_at IS NULL AND tanggal BETWEEN p_dari AND p_sampai
        GROUP BY tanggal, wilayah_id, sub_kategori_id;
    END IF;
END;
$$;

-- Jadwalkan refresh via pg_cron jika ekstensi tersedia (pada Supabase aktif; di dev lokal ditangani scheduler Tokio)
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'pg_cron') THEN
        IF NOT EXISTS (SELECT 1 FROM cron.job WHERE jobname = 'sigap_refresh_agg_harian') THEN
            PERFORM cron.schedule(
                'sigap_refresh_agg_harian',
                '*/15 * * * *',
                'SELECT public.refresh_agg_harian(CURRENT_DATE - 30, CURRENT_DATE);'
            );
        END IF;
    END IF;
EXCEPTION
    WHEN undefined_table OR insufficient_privilege THEN
        NULL;
END $$;

-- Aturan Early Warning yang dapat dikonfigurasi dari UI admin (tanpa hardcode kode)
CREATE TABLE IF NOT EXISTS public.aturan_peringatan (
    id SERIAL PRIMARY KEY,
    nama TEXT NOT NULL,
    jenis TEXT NOT NULL CHECK (jenis IN (
        'lonjakan_volume',
        'konvergensi_wilayah',
        'konvergensi_kategori',
        'tokoh_berulang'
    )),
    sub_kategori_ids INT[] NOT NULL DEFAULT '{}',
    z_waspada NUMERIC(5,2) NOT NULL DEFAULT 2.0,
    z_siaga NUMERIC(5,2) NOT NULL DEFAULT 3.0,
    z_awas NUMERIC(5,2) NOT NULL DEFAULT 4.0,
    min_wilayah INT NOT NULL DEFAULT 3,
    jendela_jam INT NOT NULL DEFAULT 72,
    min_kemunculan_tokoh INT NOT NULL DEFAULT 3,
    bobot_tambahan SMALLINT NOT NULL DEFAULT 0,
    aktif BOOLEAN NOT NULL DEFAULT true,
    perlu_ditinjau BOOLEAN NOT NULL DEFAULT false,
    catatan_tinjauan TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TRIGGER trg_aturan_peringatan_updated_at
    BEFORE UPDATE ON public.aturan_peringatan
    FOR EACH ROW EXECUTE FUNCTION public.sigap_set_updated_at();

-- Output Peringatan Dini untuk Pusat Peringatan Pimpinan
CREATE TABLE IF NOT EXISTS public.peringatan (
    id BIGSERIAL PRIMARY KEY,
    tanggal DATE NOT NULL,
    level TEXT NOT NULL CHECK (level IN ('NORMAL', 'WASPADA', 'SIAGA', 'AWAS')),
    skor SMALLINT NOT NULL CHECK (skor BETWEEN 0 AND 100),
    wilayah_id INT REFERENCES public.ref_wilayah(id),
    sub_kategori_id INT REFERENCES public.ref_sub_kategori(id),
    aturan_id INT REFERENCES public.aturan_peringatan(id),
    judul TEXT NOT NULL,
    penjelasan TEXT NOT NULL,
    isu_nos BIGINT[] NOT NULL DEFAULT '{}',
    status TEXT NOT NULL DEFAULT 'baru' CHECK (status IN ('baru', 'ditinjau', 'ditindaklanjuti', 'ditutup')),
    catatan_tindak_lanjut TEXT,
    ditangani_oleh UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_peringatan_status_waktu
    ON public.peringatan (status, level, created_at DESC);

CREATE TRIGGER trg_peringatan_updated_at
    BEFORE UPDATE ON public.peringatan
    FOR EACH ROW EXECUTE FUNCTION public.sigap_set_updated_at();

-- Audit akses data pribadi (tokoh / ekspor / view detail) sesuai UU No. 27/2022 (PDP)
CREATE TABLE IF NOT EXISTS public.audit_akses_log (
    id BIGSERIAL PRIMARY KEY,
    user_id UUID,
    aksi TEXT NOT NULL,
    entitas TEXT NOT NULL,
    entitas_id TEXT,
    metadata JSONB,
    ip TEXT,
    waktu TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_audit_akses_log_waktu
    ON public.audit_akses_log (waktu DESC, user_id);
