-- ============================================================================
-- SIGAP-INTEL: Migrasi 0003 - Import Massal (Staging & Batch) & Background Job
-- ============================================================================

CREATE TABLE IF NOT EXISTS public.import_batch (
    id UUID PRIMARY KEY,
    tipe TEXT NOT NULL CHECK (tipe IN ('isu', 'kategori')),
    nama_file TEXT NOT NULL,
    file_hash TEXT NOT NULL,
    ukuran_bytes BIGINT NOT NULL DEFAULT 0,
    total_baris INT NOT NULL DEFAULT 0,
    valid_count INT NOT NULL DEFAULT 0,
    error_count INT NOT NULL DEFAULT 0,
    duplikat_count INT NOT NULL DEFAULT 0,
    inserted_count INT NOT NULL DEFAULT 0,
    updated_count INT NOT NULL DEFAULT 0,
    mode_duplikat TEXT NOT NULL DEFAULT 'lewati' CHECK (mode_duplikat IN ('lewati', 'timpa', 'tetap_masukkan')),
    mode_error TEXT NOT NULL DEFAULT 'impor_valid' CHECK (mode_error IN ('impor_valid', 'batalkan_semua')),
    status TEXT NOT NULL CHECK (status IN (
        'UPLOADED',
        'NEEDS_MAPPING',
        'VALIDATING',
        'FAILED_VALIDATION',
        'READY_FOR_REVIEW',
        'IMPORTING',
        'COMPLETED',
        'COMPLETED_WITH_ERRORS',
        'CANCELLED',
        'ROLLED_BACK'
    )),
    kolom_mapping JSONB,
    ringkasan_error JSONB,
    uploaded_by UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ,
    rolled_back_at TIMESTAMPTZ,
    rolled_back_by UUID
);

CREATE INDEX IF NOT EXISTS idx_import_batch_hash
    ON public.import_batch (file_hash, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_import_batch_status
    ON public.import_batch (status, created_at DESC);

CREATE TABLE IF NOT EXISTS public.import_staging (
    id BIGSERIAL PRIMARY KEY,
    batch_id UUID NOT NULL REFERENCES public.import_batch(id) ON DELETE CASCADE,
    row_num INT NOT NULL,
    sheet_name TEXT NOT NULL DEFAULT '',
    tanggal DATE,
    wilayah_id INT,
    sub_kategori_id INT,
    isu_utama TEXT,
    ringkasan TEXT,
    tokoh TEXT[] NOT NULL DEFAULT '{}',
    sumber TEXT,
    tingkat_ancaman SMALLINT,
    row_hash TEXT,
    is_duplicate BOOLEAN NOT NULL DEFAULT false,
    existing_isu_no BIGINT,
    existing_isu_tanggal DATE,
    error_msg TEXT,
    raw_row JSONB
);

CREATE INDEX IF NOT EXISTS idx_import_staging_batch_valid
    ON public.import_staging (batch_id, row_num)
    WHERE error_msg IS NULL;

CREATE INDEX IF NOT EXISTS idx_import_staging_batch_error
    ON public.import_staging (batch_id, row_num)
    WHERE error_msg IS NOT NULL;

CREATE TABLE IF NOT EXISTS public.background_job (
    id UUID PRIMARY KEY,
    tipe TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('PENDING', 'RUNNING', 'COMPLETED', 'FAILED')),
    total INT NOT NULL DEFAULT 0,
    diproses INT NOT NULL DEFAULT 0,
    pesan TEXT,
    payload JSONB,
    created_by UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TRIGGER trg_background_job_updated_at
    BEFORE UPDATE ON public.background_job
    FOR EACH ROW EXECUTE FUNCTION public.sigap_set_updated_at();
