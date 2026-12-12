-- ============================================================================
-- SIGAP-INTEL: Migrasi 0001 - Tabel Referensi, Pengguna, Wilayah & Audit Log
-- ============================================================================

-- Pastikan role Supabase dasar tersedia saat dijalankan di PostgreSQL lokal
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
        CREATE ROLE authenticated NOLOGIN;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
        CREATE ROLE anon NOLOGIN;
    END IF;
END $$;

-- Fungsi trigger untuk memperbarui kolom updated_at secara otomatis
CREATE OR REPLACE FUNCTION public.sigap_set_updated_at()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    NEW.updated_at = now();
    RETURN NEW;
END;
$$;

-- Profil pengguna & peran RBAC (terhubung ke auth.users Supabase via UUID)
CREATE TABLE IF NOT EXISTS public.profil_pengguna (
    id UUID PRIMARY KEY,
    email TEXT NOT NULL UNIQUE,
    nama TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('admin', 'analis', 'pimpinan')),
    aktif BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TRIGGER trg_profil_pengguna_updated_at
    BEFORE UPDATE ON public.profil_pengguna
    FOR EACH ROW EXECUTE FUNCTION public.sigap_set_updated_at();

-- Kategori utama isu (kode dapat diedit, id internal tidak berubah)
CREATE TABLE IF NOT EXISTS public.ref_kategori (
    id SERIAL PRIMARY KEY,
    kode TEXT NOT NULL UNIQUE,
    nama TEXT NOT NULL,
    urutan INT NOT NULL DEFAULT 0,
    aktif BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TRIGGER trg_ref_kategori_updated_at
    BEFORE UPDATE ON public.ref_kategori
    FOR EACH ROW EXECUTE FUNCTION public.sigap_set_updated_at();

-- Sub-kategori isu (kode, nama, dan relasi kategori_id dapat diubah tanpa menyentuh tabel isu)
CREATE TABLE IF NOT EXISTS public.ref_sub_kategori (
    id SERIAL PRIMARY KEY,
    kategori_id INT NOT NULL REFERENCES public.ref_kategori(id) ON UPDATE CASCADE,
    kode TEXT NOT NULL UNIQUE,
    nama TEXT NOT NULL,
    ruang_lingkup TEXT NOT NULL DEFAULT '',
    urutan INT NOT NULL DEFAULT 0,
    bobot_peringatan SMALLINT NOT NULL DEFAULT 1 CHECK (bobot_peringatan BETWEEN 1 AND 10),
    prioritas BOOLEAN NOT NULL DEFAULT false,
    aktif BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_ref_sub_kategori_kat
    ON public.ref_sub_kategori (kategori_id, urutan);

CREATE TRIGGER trg_ref_sub_kategori_updated_at
    BEFORE UPDATE ON public.ref_sub_kategori
    FOR EACH ROW EXECUTE FUNCTION public.sigap_set_updated_at();

-- Wilayah tingkat Kabupaten/Kota Jadetabek (12 wilayah, tanpa Kota/Kab. Bogor)
CREATE TABLE IF NOT EXISTS public.ref_wilayah (
    id SERIAL PRIMARY KEY,
    kode TEXT NOT NULL UNIQUE,
    nama TEXT NOT NULL UNIQUE,
    tipe TEXT NOT NULL CHECK (tipe IN ('KOTA', 'KABUPATEN', 'KOTA_ADM', 'KAB_ADM')),
    lat DOUBLE PRECISION NOT NULL,
    lng DOUBLE PRECISION NOT NULL,
    aktif BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Alias penulisan nama Kabupaten/Kota agar variasi penulisan dikenali otomatis
CREATE TABLE IF NOT EXISTS public.ref_wilayah_alias (
    id SERIAL PRIMARY KEY,
    alias TEXT NOT NULL UNIQUE,
    wilayah_id INT NOT NULL REFERENCES public.ref_wilayah(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_ref_wilayah_alias_wilayah
    ON public.ref_wilayah_alias (wilayah_id);

-- Log audit setiap perubahan data referensi (kategori, sub-kategori, wilayah)
CREATE TABLE IF NOT EXISTS public.ref_perubahan_log (
    id BIGSERIAL PRIMARY KEY,
    entitas TEXT NOT NULL,
    entitas_id INT NOT NULL,
    aksi TEXT NOT NULL,
    data_lama JSONB,
    data_baru JSONB,
    oleh UUID,
    waktu TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_ref_perubahan_log_entitas
    ON public.ref_perubahan_log (entitas, entitas_id, waktu DESC);
