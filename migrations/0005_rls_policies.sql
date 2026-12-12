-- ============================================================================
-- SIGAP-INTEL: Migrasi 0005 - Row Level Security (RLS) & Hak Akses RBAC
-- ============================================================================

-- Helper pembaca identitas & role dari klaim JWT sesi PostgreSQL
CREATE OR REPLACE FUNCTION public.sigap_current_user_id()
RETURNS UUID
LANGUAGE plpgsql
STABLE
AS $$
DECLARE
    v_claims TEXT;
    v_sub TEXT;
BEGIN
    v_claims := current_setting('request.jwt.claims', true);
    IF v_claims IS NULL OR v_claims = '' THEN
        RETURN NULL;
    END IF;
    v_sub := v_claims::jsonb ->> 'sub';
    IF v_sub IS NULL OR v_sub = '' THEN
        RETURN NULL;
    END IF;
    RETURN v_sub::UUID;
EXCEPTION
    WHEN OTHERS THEN
        RETURN NULL;
END;
$$;

CREATE OR REPLACE FUNCTION public.sigap_current_role()
RETURNS TEXT
LANGUAGE plpgsql
STABLE
SECURITY DEFINER
SET search_path = public
AS $$
DECLARE
    v_uid UUID;
    v_role TEXT;
    v_claims TEXT;
BEGIN
    v_uid := public.sigap_current_user_id();
    IF v_uid IS NOT NULL THEN
        SELECT role INTO v_role
        FROM public.profil_pengguna
        WHERE id = v_uid AND aktif = true;
        IF v_role IS NOT NULL THEN
            RETURN v_role;
        END IF;
    END IF;

    v_claims := current_setting('request.jwt.claims', true);
    IF v_claims IS NOT NULL AND v_claims <> '' THEN
        v_role := COALESCE(
            v_claims::jsonb -> 'app_metadata' ->> 'sigap_role',
            v_claims::jsonb ->> 'sigap_role'
        );
        IF v_role IN ('admin', 'analis', 'pimpinan') THEN
            RETURN v_role;
        END IF;
    END IF;

    RETURN 'anonymous';
END;
$$;

-- Berikan hak SQL dasar kepada role authenticated (RLS yang menyaring barisnya)
GRANT USAGE ON SCHEMA public TO authenticated;
GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO authenticated;
GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO authenticated;

-- Pastikan view v_isu menegakkan RLS milik pemanggil (PostgreSQL 15+)
ALTER VIEW public.v_isu SET (security_invoker = true);

-- Aktifkan RLS pada seluruh tabel
ALTER TABLE public.profil_pengguna ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.ref_kategori ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.ref_sub_kategori ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.ref_wilayah ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.ref_wilayah_alias ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.ref_perubahan_log ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.isu ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.import_batch ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.import_staging ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.background_job ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.agg_harian ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.aturan_peringatan ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.peringatan ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.audit_akses_log ENABLE ROW LEVEL SECURITY;

-- 1. profil_pengguna: user lihat miliknya sendiri, admin akses penuh
CREATE POLICY profil_select_policy ON public.profil_pengguna
    FOR SELECT TO authenticated
    USING (id = public.sigap_current_user_id() OR public.sigap_current_role() = 'admin');

CREATE POLICY profil_admin_all ON public.profil_pengguna
    FOR ALL TO authenticated
    USING (public.sigap_current_role() = 'admin')
    WITH CHECK (public.sigap_current_role() = 'admin');

-- 2. Tabel referensi: semua role terautentikasi boleh baca, hanya admin boleh ubah
CREATE POLICY ref_kategori_read ON public.ref_kategori
    FOR SELECT TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'analis', 'pimpinan'));
CREATE POLICY ref_kategori_write ON public.ref_kategori
    FOR ALL TO authenticated
    USING (public.sigap_current_role() = 'admin')
    WITH CHECK (public.sigap_current_role() = 'admin');

CREATE POLICY ref_sub_kategori_read ON public.ref_sub_kategori
    FOR SELECT TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'analis', 'pimpinan'));
CREATE POLICY ref_sub_kategori_write ON public.ref_sub_kategori
    FOR ALL TO authenticated
    USING (public.sigap_current_role() = 'admin')
    WITH CHECK (public.sigap_current_role() = 'admin');

CREATE POLICY ref_wilayah_read ON public.ref_wilayah
    FOR SELECT TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'analis', 'pimpinan'));
CREATE POLICY ref_wilayah_write ON public.ref_wilayah
    FOR ALL TO authenticated
    USING (public.sigap_current_role() = 'admin')
    WITH CHECK (public.sigap_current_role() = 'admin');

CREATE POLICY ref_wilayah_alias_read ON public.ref_wilayah_alias
    FOR SELECT TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'analis', 'pimpinan'));
CREATE POLICY ref_wilayah_alias_write ON public.ref_wilayah_alias
    FOR ALL TO authenticated
    USING (public.sigap_current_role() = 'admin')
    WITH CHECK (public.sigap_current_role() = 'admin');

CREATE POLICY ref_perubahan_log_read ON public.ref_perubahan_log
    FOR SELECT TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'pimpinan'));
CREATE POLICY ref_perubahan_log_write ON public.ref_perubahan_log
    FOR INSERT TO authenticated
    WITH CHECK (public.sigap_current_role() = 'admin');

-- 3. Tabel isu: semua role aktif boleh baca, hanya admin & analis boleh tulis/ubah, hanya admin boleh hard-delete
CREATE POLICY isu_read ON public.isu
    FOR SELECT TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'analis', 'pimpinan'));

CREATE POLICY isu_insert ON public.isu
    FOR INSERT TO authenticated
    WITH CHECK (public.sigap_current_role() IN ('admin', 'analis'));

CREATE POLICY isu_update ON public.isu
    FOR UPDATE TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'analis'))
    WITH CHECK (public.sigap_current_role() IN ('admin', 'analis'));

CREATE POLICY isu_delete ON public.isu
    FOR DELETE TO authenticated
    USING (public.sigap_current_role() = 'admin');

-- 4. Import batch & staging: hanya admin dan analis
CREATE POLICY import_batch_access ON public.import_batch
    FOR ALL TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'analis'))
    WITH CHECK (public.sigap_current_role() IN ('admin', 'analis'));

CREATE POLICY import_staging_access ON public.import_staging
    FOR ALL TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'analis'))
    WITH CHECK (public.sigap_current_role() IN ('admin', 'analis'));

CREATE POLICY background_job_read ON public.background_job
    FOR SELECT TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'analis', 'pimpinan'));
CREATE POLICY background_job_write ON public.background_job
    FOR ALL TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'analis'))
    WITH CHECK (public.sigap_current_role() IN ('admin', 'analis'));

-- 5. Agregat dashboard: semua role terautentikasi boleh baca
CREATE POLICY agg_harian_read ON public.agg_harian
    FOR SELECT TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'analis', 'pimpinan'));

-- 6. Aturan & Peringatan
CREATE POLICY aturan_read ON public.aturan_peringatan
    FOR SELECT TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'analis', 'pimpinan'));
CREATE POLICY aturan_admin_write ON public.aturan_peringatan
    FOR ALL TO authenticated
    USING (public.sigap_current_role() = 'admin')
    WITH CHECK (public.sigap_current_role() = 'admin');

CREATE POLICY peringatan_read ON public.peringatan
    FOR SELECT TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'analis', 'pimpinan'));
-- Pimpinan boleh menindaklanjuti peringatan (update status & catatan), admin juga penuh
CREATE POLICY peringatan_update_tindak_lanjut ON public.peringatan
    FOR UPDATE TO authenticated
    USING (public.sigap_current_role() IN ('admin', 'pimpinan'))
    WITH CHECK (public.sigap_current_role() IN ('admin', 'pimpinan'));
CREATE POLICY peringatan_admin_insert ON public.peringatan
    FOR INSERT TO authenticated
    WITH CHECK (public.sigap_current_role() = 'admin');

-- 7. Audit akses log (UU PDP): semua role aktif boleh menulis log aksesnya, hanya admin boleh membaca semua
CREATE POLICY audit_akses_insert ON public.audit_akses_log
    FOR INSERT TO authenticated
    WITH CHECK (public.sigap_current_role() IN ('admin', 'analis', 'pimpinan'));
CREATE POLICY audit_akses_read ON public.audit_akses_log
    FOR SELECT TO authenticated
    USING (public.sigap_current_role() = 'admin');
