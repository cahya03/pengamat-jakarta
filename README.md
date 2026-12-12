# PENGAMAT-JAKARTA

**Sistem Informasi Pemantauan Isu Strategis & Peringatan Dini Wilayah Jadetabek**

Aplikasi web internal berkinerja tinggi berbasis **Rust (Axum + Tokio + SQLx)** dan **Supabase (PostgreSQL + Auth + RLS)** untuk menyimpan ratusan ribu hingga jutaan baris isu strategis di 12 Kabupaten/Kota Jadetabek (DKI Jakarta, Depok, Tangerang, Bekasi), menampilkan visualisasi interaktif (**Askama SSR + HTMX + Alpine.js + Apache ECharts + Leaflet**), serta memberikan **Early Warning (Peringatan Dini)** otomatis kepada pimpinan.

---

## Daftar Isi
1. [Arsitektur & Keunggulan Desain](#1-arsitektur--keunggulan-desain)
2. [Persiapan Supabase (Cloud / Self-Hosted)](#2-persiapan-supabase-cloud--self-hosted)
3. [Menjalankan Secara Lokal](#3-menjalankan-secara-lokal)
4. [Deployment dengan Docker](#4-deployment-dengan-docker)
5. [Cara Mengubah Kategori & Sub-Kategori](#5-cara-mengubah-kategori--sub-kategori)
6. [Cara Memakai Bulk Import Excel / CSV](#6-cara-memakai-bulk-import-excel--csv)
7. [Cara Menambah & Mengelola Aturan Early Warning](#7-cara-menambah--mengelola-aturan-early-warning)
8. [Hak Akses (RBAC + RLS), Keamanan, Backup & Kepatuhan UU PDP](#8-hak-akses-rbac--rls-keamanan-backup--kepatuhan-uu-pdp)

---

## 1. Arsitektur & Keunggulan Desain

* **Surrogate Key pada Referensi (`ref_kategori`, `ref_sub_kategori`, `ref_wilayah`):** Tabel `isu` (terpartisi tahunan `RANGE (tanggal)`) hanya menyimpan ID integer internal. Mengubah kode (mis. `ID02`), nama, atau memindahkan sub-kategori ke kategori induk lain langsung tercermin di `v_isu`, dashboard, dan ekspor CSV/XLSX **tanpa perlu meng-update jutaan baris `isu`**.
* **Performa Skala Besar:** Indeks B-tree komposit & GIN (`search_tsv`, `tokoh`), *keyset pagination* `(tanggal, no)`, *bulk staging & chunked insert* `UNNEST` per 5.000 baris, serta tabel agregat harian `agg_harian` yang menjaga waktu muat dashboard **< 2 detik** pada skala jutaan baris.
* **Keamanan Berlapis:** Verifikasi JWT Supabase (`ES256`/`RS256` via JWKS ter-cache maupun `HS256`), penegakan **Row Level Security (RLS)** langsung di sesi transaksi PostgreSQL (`SET LOCAL ROLE authenticated` + `request.jwt.claims`), *double-submit CSRF token*, *rate limiting*, *auto HTML-escaping* Askama, inspeksi *magic bytes* unggahan, penolakan makro `.xlsm`/`vbaProject.bin`, dan sanitasi *CSV/Excel formula injection* (`= + - @`).

---

## 2. Persiapan Supabase (Cloud / Self-Hosted)

1. Salin berkas contoh konfigurasi:
   ```zsh
   cp .env.example .env
   ```
2. Isi variabel berikut pada `.env` (jangan pernah melakukan *commit* berkas `.env`):
   ```dotenv
   SUPABASE_URL=https://vhgynubzqiabtrkyfcun.supabase.co
   SUPABASE_PUBLISHABLE_KEY=sb_publishable_...
   # Gunakan Direct URI atau Session Pooler (port 5432, ramah IPv4) dari Dashboard Supabase:
   DATABASE_URL=postgresql://postgres:[PASSWORD-ANDA]@db.vhgynubzqiabtrkyfcun.supabase.co:5432/postgres
   CSRF_SECRET=ganti_dengan_string_acak_minimal_32_karakter
   ```
3. Jalankan migrasi skema (`0001`–`0010`, termasuk RLS) dan *seed* awal dari `seed/KATEGORI.xlsx` (5 Bidang IPOLEKSOSBUD HANKAM, Topik & 61 Sub Topik Satgas, 12 wilayah Jadetabek beserta alias):
   ```zsh
   cargo run -- seed
   ```
4. Buat akun pengguna pertama di menu **Authentication → Users** pada Dashboard Supabase, salin **User UID** tersebut, lalu daftarkan perannya ke tabel `profil_pengguna`:
   ```zsh
   cargo run -- register-profil <UUID_USER_SUPABASE> admin@instansi.go.id "Administrator Utama" admin
   ```
   Setelah login sebagai `admin`, penambahan pengguna berikutnya (`admin`, `analis`, `pimpinan`) dapat dilakukan langsung melalui menu web **Aturan & Pengguna (`/admin/aturan`)**.

---

## 3. Menjalankan Secara Lokal

### Opsi A — Menggunakan PostgreSQL Lokal (Docker) untuk Pengembangan & Pengujian
```zsh
# 1. Nyalakan PostgreSQL 16 lokal (port 5433)
docker compose up -d postgres

# 2. Jalankan migrasi & seed referensi dari seed/KATEGORI.xlsx
DATABASE_URL=postgresql://postgres:postgres@localhost:5433/pengamat_jakarta cargo run -- seed

# 3. (Opsional) Buat >= 50.000 baris data dummy realistis untuk demo & uji performa
DATABASE_URL=postgresql://postgres:postgres@localhost:5433/pengamat_jakarta cargo run -- generate-dummy 50000

# 4. Jalankan rangkaian pengujian otomatis
TEST_DATABASE_URL=postgresql://postgres:postgres@localhost:5433/pengamat_jakarta cargo test

# 5. Jalankan server aplikasi di http://localhost:8080
DATABASE_URL=postgresql://postgres:postgres@localhost:5433/pengamat_jakarta cargo run -- serve
```

### Perintah CLI yang Tersedia
* `cargo run -- serve` — Menjalankan server HTTP Axum + scheduler Early Warning tiap jam.
* `cargo run -- verify-seed-file` — Memvalidasi `seed/KATEGORI.xlsx` (*forward-fill* sel *merge*: 5 Bidang, Topik & 61 Sub Topik).
* `cargo run -- migrate` — Menjalankan migrasi database saja.
* `cargo run -- seed` — Menjalankan migrasi + *seed* idempoten kategori, wilayah, dan aturan dasar.
* `cargo run -- register-profil <uuid> <email> <nama> <admin|analis|pimpinan>` — Mendaftarkan profil RBAC pengguna Supabase.
* `cargo run -- generate-dummy [jumlah]` — Menghasilkan data isu realistis (default `50000` baris) dan menyegarkan `agg_harian`.

---

## 4. Deployment dengan Docker

Proyek menyertakan `Dockerfile` *multi-stage* (builder `rust:1-bookworm` → runtime minimal non-root `debian:bookworm-slim` dengan `HEALTHCHECK`):

```zsh
# Build dan jalankan seluruh stack (app + postgres lokal) atau arahkan .env ke Supabase Cloud
docker compose up -d --build
```
Pada lingkungan produksi di belakang *reverse proxy* HTTPS (Nginx/Caddy/Cloudflare), setel `COOKIE_SECURE=true` di `.env`.

---

## 5. Cara Mengubah Kategori & Sub-Kategori

Masuk sebagai `admin`, lalu buka menu **Kelola Kategori (`/admin/kategori`)**:

1. **Tambah / Ubah / Urutkan:**
   * Klik **+ Kategori Baru** atau **+ Sub-Kategori** pada kelompok kategori terkait.
   * Mengubah **Kode** atau **Nama** langsung tercermin di seluruh tabel isu, grafik dashboard, dan ekspor tanpa menyentuh tabel `isu`.
   * Seret (*drag & drop*) kartu kategori atau gunakan tombol panah `↑` / `↓` untuk mengubah urutan tampil.
   * Atur centang **Prioritas Early Warning** dan angka **Bobot Peringatan (1–10)** langsung pada tiap sub-kategori.
2. **Pindahkan Induk (`Pindah`):**
   * Memindahkan sub-kategori ke kategori induk lain hanya memperbarui relasi referensi, tanpa mengubah data isu.
3. **Gabungkan (`Merge`):**
   * Klik **Merge** pada sub-kategori sumber, pilih sub-kategori tujuan yang aktif, tinjau **estimasi jumlah baris isu terdampak**, lalu klik **Jalankan Merge**.
   * Sistem memindahkan seluruh isu secara bertahap per *chunk* (5.000 baris per transaksi), menyegarkan `agg_harian`, mencatat ke `ref_perubahan_log`, menandai aturan peringatan terkait sebagai *Perlu Ditinjau*, dan menonaktifkan sub-kategori sumber.
4. **Kebijakan Nonaktifkan vs Hapus Permanen:**
   * Kategori/sub-kategori yang sudah pernah dipakai isu **tidak bisa dihapus permanen** (sistem menolak dengan `409 Conflict`). Cukup ubah statusnya menjadi **Nonaktif** — item otomatis disembunyikan dari form input & template baru, sementara laporan historis tetap utuh.
5. **Edit Massal via Excel (`Ekspor` → Edit → `Import Excel Kategori`):**
   * Klik **Ekspor Excel (KATEGORI.xlsx)** untuk mengunduh daftar referensi saat ini (format identik dengan `seed/KATEGORI.xlsx` lengkap dengan sel ter-*merge*).
   * Edit di Excel, lalu unggah kembali lewat **Import Excel Kategori**.
   * Sistem melakukan *forward-fill* sel *merge* dan menampilkan **Diff Preview** (*Baru*, *Berubah* nilai lama → baru, *Tidak Berubah*, dan *Hilang di File* dengan opsi *Biarkan* atau *Nonaktifkan*). Perubahan baru diterapkan secara atomik dalam satu transaksi setelah Anda menekan **Konfirmasi & Terapkan**.

---

## 6. Cara Memakai Bulk Import Excel / CSV

Masuk sebagai `analis` atau `admin`, lalu buka menu **Import Data (`/import`)**:

1. **Unduh Template Resmi:** Klik **Unduh Template Resmi (.xlsx)**. Berkas memiliki 3 sheet (`DATA`, `PETUNJUK`, `REFERENSI`) dengan *dropdown validation* wilayah, kategori, dan sub-kategori aktif terbaru dari database. Kolom `NO` boleh dikosongkan.
2. **Format yang Didukung & Toleransi Parser:**
   * Mendukung `.xlsx`, `.xls`, dan `.csv` (untuk berkas > 50.000 baris sangat disarankan `.csv` agar hemat memori dan ekstra cepat).
   * **Tanggal:** menerima *serial date* Excel, `yyyy-mm-dd`, `dd/mm/yyyy`, `dd-mm-yyyy`, serta teks Bahasa Indonesia seperti `"10 Desember 2026"` atau `"10 Des 2026"`. Tanggal di masa depan ditolak otomatis bila `REJECT_FUTURE_DATES=true`.
   * **Kategori & Sub-Kategori:** boleh diisi kode (`ID02`) atau nama. Jika hanya `SUB_KATEGORI` yang diisi, `KATEGORI` diturunkan otomatis.
   * **Kabupaten/Kota:** dicocokkan terhadap 12 wilayah Jadetabek & tabel alias (`"Kota Bekasi"`, `"BEKASI"`, `"Kota  Bekasi"`, `"Tangsel"`, `"Jakpus"`). Wilayah di luar Jadetabek ditandai error.
   * **Pemetaan Kolom Manual:** jika berkas memakai nama kolom non-standar, sistem otomatis menampilkan langkah **Pemetaan Kolom Manual** sebelum validasi.
3. **Preview, Penanganan Error & Rollback:**
   * Tinjau jumlah baris valid, error, dan duplikat beserta daftar alasan error per baris/kolom.
   * Pilih perlakuan duplikat (*Lewati* / *Timpa* / *Tetap masukkan*) dan perlakuan error (*Hanya impor baris valid* / *Batalkan seluruh impor*), lalu klik **Konfirmasi & Impor Sekarang**.
   * Jika ada baris gagal, klik **Unduh Laporan Error (.xlsx)** — berkas berisi baris gagal dalam format template ditambah kolom `ALASAN_ERROR` sehingga bisa langsung diperbaiki di Excel dan diunggah ulang.
   * Jika terjadi kesalahan unggah batch, `admin` dapat menekan tombol **Rollback** pada tabel **Riwayat Import Batch** untuk menonaktifkan (*soft-delete*) seluruh baris batch tersebut dan memperbarui agregat dashboard secara otomatis.

---

## 7. Cara Menambah & Mengelola Aturan Early Warning

Engine berjalan otomatis **setiap 1 jam** (dan dapat dipicu manual kapan saja oleh `admin` dari UI). Buka **Aturan & Pengguna (`/admin/aturan`)**:

1. Klik **+ Tambah Aturan** dan pilih salah satu dari 4 jenis deteksi:
   * **`lonjakan_volume`:** Membandingkan volume harian wilayah × sub-kategori terhadap baseline rata-rata & simpangan baku **28 hari terakhir** (*z-score*). Sub-kategori bertanda `prioritas = true` otomatis memakai ambang 25% lebih sensitif dan diperkuat oleh `bobot_peringatan`.
   * **`konvergensi_wilayah`:** Mendeteksi sub-kategori yang muncul serentak di `>= min_wilayah` (mis. 3 Kab/Kota) dalam `jendela_jam` (mis. 72 jam).
   * **`konvergensi_kategori`:** Mendeteksi kenaikan bersamaan pada **kombinasi ≥ 2 sub-kategori** yang Anda pilih pada daftar *Sub-Kategori Dipantau* di wilayah yang sama (tanpa hardcode di kode program).
   * **`tokoh_berulang`:** Mendeteksi tokoh yang berulang `>= min_kemunculan_tokoh` kali pada isu berancaman tinggi (`3–4`) atau sub-kategori prioritas.
2. **Pemeliharaan Aturan:** Jika suatu sub-kategori yang dirujuk oleh aturan kemudian dinonaktifkan atau digabung (*merge*), aturan tersebut otomatis diberi label kuning **"Perlu Ditinjau"** agar admin dapat menyesuaikan daftar rujukannya tanpa menyebabkan kegagalan sistem.
3. **Notifikasi & Ringkasan Eksekutif:** Peringatan baru disiarkan seketika lewat banner SSE di browser, dapat dikirim ke `ALERT_WEBHOOK_URL` atau Telegram (`TELEGRAM_BOT_TOKEN` + `TELEGRAM_CHAT_ID`), serta dicetak ke PDF melalui halaman **Ringkasan Eksekutif Harian (`/peringatan/ringkasan-harian`)**.

---

## 8. Hak Akses (RBAC + RLS), Keamanan, Backup & Kepatuhan UU PDP

### Matriks Peran (Ditegakkan di Middleware Axum & PostgreSQL RLS)
| Fitur / Operasi | `pimpinan` | `analis` | `admin` |
|---|:---:|:---:|:---:|
| Lihat Dashboard, Peta, Data Isu & Ekspor | Ya | Ya | Ya |
| Tindak Lanjut & Catatan di Pusat Peringatan | Ya | Baca saja | Ya |
| Input, Edit, Hapus (*Soft Delete*) & Import Data Isu | Tidak | Ya | Ya |
| Kelola Kategori/Sub-Kategori/Merge & Alias Wilayah | Tidak | Tidak | Ya |
| Rollback Batch Import, Kelola Aturan EW, Pengguna & Audit Log | Tidak | Tidak | Ya |

### Kepatuhan UU No. 27/2022 (Pelindungan Data Pribadi / PDP), Backup & Retensi
* **Minimisasi Data Pribadi:** Kolom `tokoh` hanya mencatat nama tokoh publik/aktor relevan tanpa menyimpan NIK, alamat rumah, nomor telepon pribadi, atau data biometrik.
* **Audit Akses (`audit_akses_log`):** Setiap aksi pembuatan, perubahan, penghapusan, ekspor CSV/XLSX, konfirmasi import, dan *rollback* tercatat beserta `user_id`, waktu, dan metadata untuk akuntabilitas.
* **Backup & Retensi:**
  * Pada **Supabase Cloud**, aktifkan *Daily Automated Backups* dan *Point-in-Time Recovery (PITR)*. Untuk backup mandiri terjadwal gunakan `pg_dump --format=custom "$DATABASE_URL" > backup_$(date +%F).dump` dan simpan terenkripsi.
  * Baris isu yang dihapus memakai *soft delete* (`deleted_at`) dan berkas unggahan sementara di `TEMP_UPLOAD_DIR` dihapus segera setelah validasi selesai. Jadwalkan pembersihan (`VACUUM` / pemangkasan `import_staging` untuk batch yang berusia > 30 hari) sesuai kebijakan retensi dokumen internal instansi.
