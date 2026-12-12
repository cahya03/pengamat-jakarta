-- ============================================================================
-- SIGAP-INTEL: Migrasi 0002 - Tabel Utama Isu (Partisi Tahunan) & View v_isu
-- ============================================================================

CREATE TABLE IF NOT EXISTS public.isu (
    no BIGINT GENERATED ALWAYS AS IDENTITY,
    tanggal DATE NOT NULL,
    wilayah_id INT NOT NULL REFERENCES public.ref_wilayah(id),
    sub_kategori_id INT NOT NULL REFERENCES public.ref_sub_kategori(id),
    isu_utama TEXT NOT NULL,
    ringkasan TEXT,
    tokoh TEXT[] NOT NULL DEFAULT '{}',
    sumber TEXT,
    tingkat_ancaman SMALLINT NULL CHECK (tingkat_ancaman BETWEEN 1 AND 4),
    import_batch_id UUID NULL,
    row_hash TEXT,
    created_by UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at TIMESTAMPTZ NULL,
    search_tsv TSVECTOR,
    PRIMARY KEY (no, tanggal)
) PARTITION BY RANGE (tanggal);

-- Partisi tahunan 2020 - 2030 + partisi default untuk rentang di luar itu
CREATE TABLE IF NOT EXISTS public.isu_2020 PARTITION OF public.isu FOR VALUES FROM ('2020-01-01') TO ('2021-01-01');
CREATE TABLE IF NOT EXISTS public.isu_2021 PARTITION OF public.isu FOR VALUES FROM ('2021-01-01') TO ('2022-01-01');
CREATE TABLE IF NOT EXISTS public.isu_2022 PARTITION OF public.isu FOR VALUES FROM ('2022-01-01') TO ('2023-01-01');
CREATE TABLE IF NOT EXISTS public.isu_2023 PARTITION OF public.isu FOR VALUES FROM ('2023-01-01') TO ('2024-01-01');
CREATE TABLE IF NOT EXISTS public.isu_2024 PARTITION OF public.isu FOR VALUES FROM ('2024-01-01') TO ('2025-01-01');
CREATE TABLE IF NOT EXISTS public.isu_2025 PARTITION OF public.isu FOR VALUES FROM ('2025-01-01') TO ('2026-01-01');
CREATE TABLE IF NOT EXISTS public.isu_2026 PARTITION OF public.isu FOR VALUES FROM ('2026-01-01') TO ('2027-01-01');
CREATE TABLE IF NOT EXISTS public.isu_2027 PARTITION OF public.isu FOR VALUES FROM ('2027-01-01') TO ('2028-01-01');
CREATE TABLE IF NOT EXISTS public.isu_2028 PARTITION OF public.isu FOR VALUES FROM ('2028-01-01') TO ('2029-01-01');
CREATE TABLE IF NOT EXISTS public.isu_2029 PARTITION OF public.isu FOR VALUES FROM ('2029-01-01') TO ('2030-01-01');
CREATE TABLE IF NOT EXISTS public.isu_2030 PARTITION OF public.isu FOR VALUES FROM ('2030-01-01') TO ('2031-01-01');
CREATE TABLE IF NOT EXISTS public.isu_default PARTITION OF public.isu DEFAULT;

-- Indeks untuk query volume besar & keyset pagination
CREATE INDEX IF NOT EXISTS idx_isu_tanggal_no
    ON public.isu (tanggal DESC, no DESC)
    WHERE deleted_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_isu_sub_kat_tanggal
    ON public.isu (sub_kategori_id, tanggal DESC)
    WHERE deleted_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_isu_wilayah_tanggal
    ON public.isu (wilayah_id, tanggal DESC)
    WHERE deleted_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_isu_batch_id
    ON public.isu (import_batch_id)
    WHERE import_batch_id IS NOT NULL;

-- Non-unique agar opsi import "Tetap masukkan" tetap dapat menyimpan baris duplikat bila dipilih
CREATE INDEX IF NOT EXISTS idx_isu_row_hash
    ON public.isu (row_hash)
    WHERE deleted_at IS NULL AND row_hash IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_isu_search_tsv
    ON public.isu USING GIN (search_tsv);

CREATE INDEX IF NOT EXISTS idx_isu_tokoh
    ON public.isu USING GIN (tokoh);

-- Trigger untuk mengisi search_tsv dan updated_at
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
        coalesce(NEW.sumber, '')
    );
    RETURN NEW;
END;
$$;

CREATE TRIGGER trg_isu_before_write
    BEFORE INSERT OR UPDATE ON public.isu
    FOR EACH ROW EXECUTE FUNCTION public.sigap_isu_before_write();

-- View v_isu: selalu membaca nama/kode terbaru dari tabel referensi tanpa menyimpan teks redundan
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
    i.search_tsv
FROM public.isu i
JOIN public.ref_wilayah w ON w.id = i.wilayah_id
JOIN public.ref_sub_kategori sk ON sk.id = i.sub_kategori_id
JOIN public.ref_kategori k ON k.id = sk.kategori_id
WHERE i.deleted_at IS NULL;
