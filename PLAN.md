# PLAN — Sistem ERP Pedagang Besar Farmasi (PBF) Distributor

> Backend/API saja. Stack: Rust + PostgreSQL. Status: **Draft — menunggu `go` untuk implementasi.**
> Dokumen ini adalah sumber kebenaran perencanaan. Implementasi mengikuti urutan slice di dokumen ini.

| Item | Keputusan |
|---|---|
| Jenis sistem | ERP distribusi untuk Pedagang Besar Farmasi (PBF) |
| Scope versi penuh | ERP Distribusi Penuh (distribusi + regulasi + finance/accounting + HR/payroll + CRM + BI) |
| Model bisnis | Single company, multi cabang & multi gudang |
| Integrasi tahap awal | Standalone + export laporan (CSV/XLSX/PDF); tanpa integrasi langsung ke sistem pemerintah/accounting eksternal |
| Arsitektur | Modular monolith, satu binary Rust, satu PostgreSQL |
| Bahasa | Seluruh kode wajib Bahasa Inggris (Bagian 6.5); hanya dokumen yang boleh Bahasa Indonesia |

## Daftar Isi

- [1. Goal](#1-goal)
- [2. Success Criteria](#2-success-criteria)
- [3. Scope & Non-Goals](#3-scope--non-goals)
- [4. Konteks Domain & Regulasi PBF](#4-konteks-domain--regulasi-pbf)
- [5. Key Decisions](#5-key-decisions)
- [6. Arsitektur Sistem](#6-arsitektur-sistem)
- [7. Spesifikasi Fungsional (SPEC)](#7-spesifikasi-fungsional-spec)
- [8. Spesifikasi Data](#8-spesifikasi-data)
- [9. Spesifikasi API](#9-spesifikasi-api)
- [10. Spesifikasi Non-Fungsional](#10-spesifikasi-non-fungsional)
- [11. Panduan Agent & Developer (AGENTS)](#11-panduan-agent--developer-agents)
- [12. Roadmap & Slice Plan](#12-roadmap--slice-plan)
- [13. Todo / Backlog Eksekusi](#13-todo--backlog-eksekusi)
- [14. Validation Plan](#14-validation-plan)
- [15. Risks, Assumptions & Open Questions](#15-risks-assumptions--open-questions)
- [16. Glosarium](#16-glosarium)
- [17. Lampiran — Contoh Format Export Best Practice](#17-lampiran--contoh-format-export-best-practice)

---

## 1. Goal

Membangun backend/API ERP untuk perusahaan PBF distributor yang mampu menjalankan seluruh rantai distribusi farmasi secara patuh regulasi: pengadaan dari principal/supplier, penerimaan dan QC, penyimpanan per batch & tanggal kedaluwarsa, penjualan ke fasilitas kefarmasian, pengiriman, penagihan, sampai pencatatan akuntansi, penggajian, dan pelaporan manajemen.

Sistem melayani satu perusahaan dengan banyak cabang dan gudang, dipakai oleh peran yang berbeda (apoteker penanggung jawab, gudang, sales, finance, HR, pimpinan) dengan hak akses dan scope data yang terpisah.

## 2. Success Criteria

Kriteria berikut harus terpenuhi agar pekerjaan dinyatakan selesai per fase rilisnya:

1. Alur ujung-ke-ujung berjalan lewat API: master produk → purchase order → penerimaan & QC → stok batch/ED → sales order → picking/packing → surat jalan → faktur → pembayaran → jurnal akuntansi.
2. Stok akurat per gudang, batch, dan ED dengan prinsip FEFO; stok tidak pernah negatif dan stok karantina tidak bisa terjual.
3. Produk narkotika, psikotropika, dan prekursor tercatat terpisah dengan surat pesanan khusus dan siap diexport untuk pelaporan.
4. Penjualan terblokir bila izin customer tidak sesuai golongan produk atau plafon kredit terlampaui.
5. Setiap mutasi penting (stok, harga, approval, jurnal) tercatat di audit trail: pelaku, waktu, nilai sebelum/sesudah.
6. Laporan distribusi, stok, penjualan, keuangan, dan kepatuhan CDOB dapat diexport ke CSV/XLSX/PDF tanpa integrasi eksternal.
7. API terdokumentasi OpenAPI dan dapat diuji dari Swagger UI dengan peran yang berbeda-beda.

## 3. Scope & Non-Goals

### 3.1 In Scope (versi penuh, dikerjakan bertahap per roadmap)

- Identity & Access Management (IAM), RBAC, scope cabang/gudang, audit trail.
- Master data: organisasi, produk farmasi, partner (supplier & customer), referensi.
- Procurement: purchase requisition, purchase order, penerimaan, QC, retur pembelian, pemusnahan.
- Inventory/Warehouse: ledger stok, FEFO, reservasi, transfer antar gudang, opname, cold-chain log, recall.
- Sales & Distribution: sales order, picking, packing, delivery order, faktur, retur penjualan.
- Produk khusus & kepatuhan: narkotika/psikotropika/prekursor, export laporan CDOB & produk khusus.
- CRM dasar: profil customer 360, kunjungan sales, target, komisi.
- Finance & Accounting: chart of accounts, jurnal otomatis, AP/AR, kas/bank, laporan keuangan, PPN.
- HR & Payroll: karyawan, jabatan, payroll, PPh 21 & BPJS terkonfigurasi, slip gaji.
- Reporting & BI: dashboard agregat dan export laporan.

### 3.2 Non-Goals (tahap awal)

- Frontend/web UI dan aplikasi mobile — proyek ini backend/API saja.
- Integrasi real-time ke SIPNAP, e-Reporting Kemenkes, e-Faktur DJP, sistem accounting eksternal (Accurate/Jurnal/dll), e-Catalog LKPP, marketplace, dan jasa logistik. Semua kebutuhan tersebut dipenuhi lewat export file.
- Multi-tenant SaaS untuk banyak perusahaan PBF.
- Sistem absensi real-time (fingerprint/face recognition) — kehadiran dicatat manual/import untuk keperluan payroll.
- Point of Sales (POS) ritel — PBF menjual ke fasilitas, bukan ke konsumen akhir.

### 3.3 Urutan Rilis yang Direkomendasikan

Meskipun scope akhirnya ERP penuh, rilis pertama yang dipakai operasional adalah distribusi + kepatuhan (Fase 0–5 pada roadmap). Finance/accounting (Fase 6), HR/payroll (Fase 7), dan BI lanjutan (Fase 8) menyusul tanpa perombakan arsitektur. Mengubah urutan ini adalah keputusan pemilik produk dan harus dicatat sebagai revisi dokumen ini.

---

## 4. Konteks Domain & Regulasi PBF

Bagian ini merangkum aturan bisnis farmasi yang wajib menjadi invariant sistem. Bila regulasi berubah, invariant diperbarui di sini terlebih dahulu sebelum kode diubah.

### 4.1 Profil Perusahaan & Fasilitas

- PBF adalah perusahaan berizin dari Kementerian Kesehatan untuk pengadaan, penyimpanan, dan penyaluran sediaan farmasi dalam jumlah besar.
- Perusahaan beroperasi mengikuti Cara Distribusi Obat yang Baik (CDOB): penerimaan, penyimpanan, pengiriman, retur, recall, dan pemusnahan semuanya terdokumentasi dan tertelusur.
- Setiap cabang/gudang memiliki apoteker penanggung jawab (APJ). Transaksi distribusi berada di bawah tanggung jawab APJ cabang terkait.

### 4.2 Produk

- Jenis produk: obat, alat kesehatan (alkes), perbekalan kesehatan rumah tangga (PKRT), kosmetik, suplemen/makanan kesehatan.
- Setiap produk obat/alkes memiliki Nomor Izin Edar (NIE) dari BPOM beserta masa berlakunya; produk dengan NIE kedaluwarsa tidak boleh didistribusikan.
- Golongan obat: bebas, bebas terbatas, keras, narkotika, psikotropika, dan prekursor farmasi. Golongan menentukan siapa boleh membeli dan dokumen apa yang wajib menyertai.
- Atribut wajib produk: nama dagang & generik, kekuatan/konsentrasi, bentuk sediaan, kemasan & satuan bertingkat (mis. box → strip → tablet) dengan faktor konversi, principal/pabrik, suhu simpan (ruang / 2–8°C / beku), flag cold-chain, harga, dan status PPN.

### 4.3 Stok, Batch & Kedaluwarsa

- Stok selalu terikat pada `batch_no` dan `expiry_date` (ED). Tidak ada konsep stok produk tanpa batch.
- Pengeluaran stok memakai FEFO (First Expired, First Out): batch dengan ED terdekat keluar lebih dulu. Override FEFO hanya oleh peran berwenang dengan alasan tertulis dan teraudit.
- Status stok terpisah tegas: `available`, `reserved` (terpesan untuk sales order), `quarantine` (QC, reject, recall, menunggu disposisi), `damaged`, `expired`. Hanya `available` yang dapat dialokasikan untuk penjualan.
- Produk mendekati ED masuk daftar peringatan (ambang baku 6/3/1 bulan, dapat dikonfigurasi). Produk lewat ED otomatis berstatus `expired` dan tidak dapat ditransaksikan selain untuk pemusnahan.
- Setiap mutasi stok adalah entri ledger; saldo adalah agregasi ledger, bukan angka yang diedit langsung.

### 4.4 Customer (Penerima Distribusi)

- Penerima adalah fasilitas kefarmasian/ kesehatan: apotek, rumah sakit, klinik, puskesmas, toko obat berizin, PBF lain, dan fasilitas lain yang diizinkan regulasi.
- Data wajib customer: jenis fasilitas, nomor izin fasilitas, nama apoteker penanggung jawab & nomor SIPA, alamat, wilayah penyaluran, termin pembayaran, plafon kredit.
- Sistem memvalidasi kesesuaian izin customer terhadap golongan produk pada setiap sales order. Narkotika/psikotropika hanya untuk customer dengan izin khusus dan wajib disertai surat pesanan khusus dari pemesan.
- PBF tidak menjual langsung ke pasien/konsumen perorangan.

### 4.5 Rantai Dokumen Distribusi

- Pengadaan: Purchase Requisition → Purchase Order → Goods Receipt → QC → stok tersedia/karantina.
- Penjualan: Sales Order → Picking → Packing → Delivery Order (surat jalan) → konfirmasi penerimaan → Faktur.
- Setiap dokumen memiliki nomor resmi, status berjenjang (`draft → submitted → approved → processed → completed / cancelled`), dan approval trail. Dokumen yang sudah `completed` tidak dapat diedit; koreksi lewat dokumen retur/pembatal.
- Retur (pembelian & penjualan) wajib melalui QC untuk disposisi: kembali ke stok, karantina, atau musnah.
- Penarikan kembali (recall) produk per batch dapat dilacak ke seluruh customer penerima batch tersebut (traceability maju & mundur).

### 4.6 Pelaporan Kepatuhan

- Laporan distribusi: per produk, batch, customer, dan periode (untuk kebutuhan Kemenkes/BPOM dan audit CDOB).
- Laporan produk khusus (narkotika/psikotropika/prekursor): penerimaan, penyaluran, dan stok akhir per periode, format export siap unggah/rekap SIPNAP.
- Dokumentasi CDOB yang harus dapat dihasilkan: catatan penerimaan, penyimpanan (termasuk log suhu cold-chain), pengiriman, retur, recall, dan berita acara pemusnahan.

---

## 5. Key Decisions

Keputusan berikut mengikat implementasi. Alternatif yang ditolak dicatat agar tidak diusulkan ulang tanpa alasan baru.

| # | Keputusan | Pilihan | Alasan | Alternatif yang Ditolak |
|---|---|---|---|---|
| D1 | Arsitektur | Modular monolith (1 binary, 1 database) | Transaksi stok ↔ penjualan ↔ jurnal butuh atomicity satu database; operasional sederhana | Microservices — kompleksitas deployment & transaksi terdistribusi tidak sebanding untuk single company |
| D2 | Web framework | Axum + Tokio + Tower | Ekosistem Rust paling aktif, middleware Tower, performa tinggi | Actix Web — API & ekosistem middleware kurang selaras dengan arah komunitas Axum/Tower |
| D3 | Akses database | `sqlx` dengan query eksplisit + compile-time check | Laporan ERP kompleks butuh kontrol SQL penuh; keamanan tipe tetap terjaga | ORM penuh (Diesel/SeaORM) — abstraksi menghalangi query laporan yang kompleks |
| D4 | Migrasi database | `sqlx migrate`, satu file per perubahan skema | Terverifikasi, terintegrasi dengan D3, berjalan saat startup/CI | Migrasi manual — rawan tidak konsisten antar lingkungan |
| D5 | Autentikasi | JWT access + refresh token, password di-hash Argon2id | Stateless, cocok untuk API-only, standar industri | Session cookie server-side — stateful, kurang cocok untuk konsumen API beragam |
| D6 | Otorisasi | RBAC: peran × izin × scope cabang/gudang | Kebutuhan nyata PBF: APJ/gudang/sales/finance melihat data berbeda per cabang | ACL per user — tidak terkelola pada skala ERP |
| D7 | Sumber kebenaran stok | Ledger mutasi stok (append-only) | Audit CDOB & rekonstruksi saldo kapan pun; koreksi lewat entri lawan | Kolom saldo yang di-update langsung — tidak tertelusur |
| D8 | Alokasi stok | FEFO otomatis + reservasi saat SO disetujui | Meminimalkan produk kedaluwarsa di customer; mencegah overselling | FIFO/manual — berisiko ED panjang keluar lebih dulu |
| D9 | Dokumentasi API | OpenAPI via `utoipa` + Swagger UI | Kontrak API terverifikasi dari kode, memudahkan tim frontend/penguji | Dokumentasi manual terpisah — cepat basi |
| D10 | Background job | Antrean tabel PostgreSQL + worker Tokio | Tanpa dependensi infrastruktur baru; cukup untuk alert ED, rekalkulasi, export besar | Redis/Celery-like queue — infrastruktur tambahan belum diperlukan |
| D11 | Export laporan | CSV, XLSX (`rust_xlsxwriter`), PDF untuk dokumen cetak | Memenuhi kebutuhan Kemenkes/BPOM & e-Faktur tanpa integrasi langsung | Integrasi API pemerintah sejak awal — ditunda sesuai keputusan scope |
| D12 | Deployment awal | Docker Compose (app + PostgreSQL) | Reprodusibel untuk dev & produksi awal single company | Kubernetes — berlebihan untuk beban awal |
| D13 | Bahasa kode | Seluruh kode berbahasa Inggris; dokumen boleh berbahasa Indonesia (lihat Bagian 6.5) | Konsistensi, kemudahan rekrutmen/review, kesesuaian dengan ekosistem Rust & pustaka global | Kode berbahasa Indonesia/campuran — inkonsisten, menyulitkan pencarian & onboarding |
| D14 | Pola arsitektur | Layered + modular monolith dengan dependency terbalik ke domain (lihat Bagian 6.4) | Best practice: pemisahan concern, testability, dan evolusi ke service terpisah bila perlu tanpa rewrite | Logika menyebar di handler/SQL ad-hoc — sulit diuji dan diaudit |
| D15 | Alur Git | Hanya branch `main`; tanpa commit otomatis — review pengguna dulu, commit lokal hanya atas perintah eksplisit (Bagian 11.5) | Pengguna memegang kendali penuh atas riwayat commit; tidak ada perubahan yang terlanjur ter-commit sebelum direview | Commit otomatis per slice / branch fitur — riwayat terlanjur terbentuk sebelum review |

Asumsi teknis turunan: PostgreSQL 16+, bahasa pemrograman Rust edisi terbaru yang stabil, format waktu UTC di database dan ditampilkan dalam zona waktu `Asia/Jakarta`, mata uang baku IDR dengan dukungan kolom mata uang asing opsional pada dokumen pembelian impor.

---

## 6. Arsitektur Sistem

### 6.1 Gambaran Umum

```text
Client (Postman / Frontend / Penguji)
        │  HTTPS + JWT
        ▼
┌──────────────────────────────────────────────┐
│  Axum App (Modular Monolith)                 │
│  ┌────────┬─────────┬────────┬─────────────┐ │
│  │  IAM   │ Master  │Procure-│  Sales &    │ │
│  │        │  Data   │ ment   │ Distribution│ │
│  ├────────┴─────────┴────────┴─────────────┤ │
│  │ Inventory │ Compliance │ Finance │ HR    │ │
│  ├───────────┴────────────┴─────────┴───────┤ │
│  │  CRM │ Reporting/BI │ System (job, file) │ │
│  └──────────────────────────────────────────┘ │
│  Middleware: Auth → RBAC/Scope → Audit → Log │
└──────────────────┬───────────────────────────┘
                   │ sqlx
                   ▼
            PostgreSQL 16+
        (data + job queue + audit)
```

Prinsip batas modul: modul hanya berkomunikasi lewat service layer modul lain (bukan query tabel modul lain secara langsung), dan transaksi lintas modul berjalan dalam satu transaksi database.

### 6.2 Struktur Direktori yang Direncanakan

```text
pbf_api/
├── Cargo.toml
├── docker-compose.yml
├── .env.example
├── migrations/                 # sqlx migrations, berurutan
├── src/
│   ├── main.rs                 # bootstrap: config, pool, router, server
│   ├── config.rs
│   ├── error.rs                # format error API terpusat
│   ├── state.rs                # AppState (pool, config)
│   ├── middleware/             # auth, rbac, audit, request-id, logging
│   ├── modules/
│   │   ├── iam/                # user, role, permission, auth
│   │   ├── master/             # produk, partner, organisasi, referensi
│   │   ├── procurement/        # PR, PO, goods receipt, QC, retur beli
│   │   ├── inventory/          # ledger stok, FEFO, transfer, opname, recall
│   │   ├── sales/              # SO, picking, DO, faktur, retur jual
│   │   ├── compliance/         # produk khusus, laporan CDOB/SIPNAP
│   │   ├── crm/                # customer 360, kunjungan, target, komisi
│   │   ├── finance/            # CoA, jurnal, AP/AR, kas/bank, laporan keuangan
│   │   ├── hr/                 # karyawan, jabatan, payroll
│   │   ├── reporting/          # dashboard & export laporan
│   │   └── system/             # file upload, job queue, notifikasi internal
│   └── shared/                 # pagination, validasi, penomoran dokumen, export helper
└── tests/                      # integration tests per modul
```

### 6.3 Aliran Data Kunci

1. **Stok masuk:** Goods Receipt + QC lolos → entri ledger `IN` per batch → saldo `available` bertambah.
2. **Stok keluar:** SO disetujui → reservasi FEFO → picking mengunci batch → DO terbit → entri ledger `OUT` → reservasi dilepas.
3. **Keuangan:** Faktur terbit → jurnal + piutang (AR); pembayaran diterima → jurnal + AR lunas/parsial. Pembelian mengikuti pola cermin ke hutang (AP).
4. **Kepatuhan:** Setiap pergerakan batch tercatat di ledger, sehingga laporan distribusi & recall adalah query atas ledger + dokumen terkait.

### 6.4 Prinsip Arsitektur & Software Engineering Best Practice

Arsitektur wajib mengikuti best practice berikut. Pelanggaran terhadap prinsip ini adalah alasan penolakan review, bukan preferensi gaya.

**A. Layered architecture per modul (wajib, tanpa pengecualian)**

Setiap modul mengikuti lapisan yang sama dengan arah dependensi satu arah ke dalam:

```text
HTTP Handler (Axum)      → validasi transport, auth context, mapping request/response
        │
Application Service      → orkestrasi use case, transaksi, pemanggilan modul lain
        │
Domain                   → entitas, value object, aturan bisnis murni, invariant (tanpa I/O)
        │
Repository / Adapter     → sqlx query, file, job queue (implementasi detail teknis)
```

- Handler tidak mengandung logika bisnis dan tidak menulis SQL.
- Domain tidak bergantung pada Axum, sqlx, HTTP, maupun database; aturan FEFO, validasi izin, dan jurnal balance hidup di domain/service dan dapat di-unit-test tanpa database.
- Repository tidak mengandung keputusan bisnis; ia hanya membaca/menulis data yang diminta service.
- Dependensi antar modul hanya melalui application service modul tujuan (public interface modul), tidak pernah query langsung ke tabel modul lain.

**B. Prinsip desain**

- **Separation of concerns & single responsibility:** satu modul/fungsi bertanggung jawab atas satu konsep; DTO transport (`CreateProductRequest`) terpisah dari entitas domain (`Product`) dan dari model database.
- **SOLID secara pragmatis:** terutama single responsibility, dependency inversion (service bergantung pada abstraksi repository/trait bila memudahkan test), dan interface segregation pada trait repository.
- **Explicit over implicit:** tidak ada magic global state; semua dependensi dilewatkan lewat `AppState`/constructor; konfigurasi hanya dari environment.
- **Fail fast & error terstruktur:** validasi di batas sistem (handler), invariant ditegakkan di service + constraint database; error memakai tipe terpusat (`AppError`) dan tidak pernah `panic!`/`unwrap()` pada jalur request.
- **Immutability bila memungkinkan:** dokumen `completed` dan ledger tidak dimutasi; koreksi selalu dokumen/entri baru.

**C. Transaksi, konsistensi & konkurensi**

- Satu use case = satu transaksi database; transaksi lintas modul memakai transaksi yang sama.
- Akses saldo stok, reservasi, dan posting jurnal memakai penguncian baris (`SELECT ... FOR UPDATE`) atau optimistic locking (`version` column) — dipilih konsisten per agregat dan didokumentasikan di kode.
- Operasi pembuatan dokumen bersifat idempotent bila menerima `Idempotency-Key`.

**D. Keamanan by design**

- Semua input divalidasi (tipe, panjang, rentang); query selalu parameterized lewat `sqlx` (tidak ada string concatenation SQL).
- Otorisasi diperiksa di service, bukan hanya di handler/middleware; scope cabang/gudang diterapkan pada setiap query data bisnis.
- Secret tidak pernah di kode/log; password Argon2id; token tidak ditulis ke log.

**E. Testability & kualitas**

- Piramida test: unit test untuk domain (FEFO, jurnal, payroll), integration test untuk repository/API dengan database uji, dan skenario ujung-ke-ujung per milestone (Bagian 14).
- Setiap bug yang diperbaiki wajib disertai test regresi.
- Gerbang CI/merging: `cargo test`, `cargo clippy -- -D warnings`, `cargo fmt --check`, dan migrasi dari database kosong harus lulus.
- Kompleksitas dijaga: fungsi panjang/logika bercabang dalam pada handler adalah temuan review; ekstrak ke service/domain.

**F. Observabilitas & operabilitas**

- Logging terstruktur (`tracing`) dengan `request_id` yang sama dari middleware sampai service; level log konsisten (error/warn/info/debug).
- Error code API stabil dan terdokumentasi; metrik/health check tersedia sejak Fase 0.
- Tidak ada `println!`/`dbg!` pada kode yang di-merge.

**G. Evolusi**

- API berversi (`/api/v1`); perubahan breaking menaikkan versi.
- Batas modul yang bersih adalah jalur evolusi: modul boleh dipecah menjadi service terpisah di masa depan tanpa mengubah kontrak domainnya. Karena itu dilarang membuat dependensi melingkar antar modul.

### 6.5 Peraturan Bahasa Kode (Mengikat)

**Aturan utama: seluruh kode WAJIB berbahasa Inggris. Hanya dokumen yang boleh berbahasa Indonesia.**

| Yang dimaksud "kode" (wajib Bahasa Inggris) | Contoh yang benar |
|---|---|
| Nama file, direktori, modul, crate | `stock_ledger.rs`, `modules/inventory/` |
| Nama identifier: struct, enum, trait, fungsi, metode, variabel, konstanta, field | `struct SalesOrder`, `fn allocate_fefo()`, `expiry_date` |
| Nama tabel, kolom, index, enum & constraint database | `sales_orders`, `expiry_date`, `idx_stock_fefo` |
| Nama endpoint, query parameter, field JSON request/response | `/sales-orders`, `expiry_date`, `branch_id` |
| Komentar kode, doc comment (`///`), dan pesan log internal | `// Allocate batches by nearest expiry (FEFO).` |
| Pesan error teknis internal, nama test, nama branch & commit message | `test_fefo_selects_nearest_expiry`, `feat(inventory): add FEFO allocation` |
| Nama konfigurasi & environment variable | `DATABASE_URL`, `JWT_SECRET` |

| Yang dimaksud "dokumen" (boleh Bahasa Indonesia) | Catatan |
|---|---|
| Dokumen perencanaan & pengguna: berkas ini (`PLAN.md`), README pengguna, panduan deployment, glosarium | Ditulis untuk pembaca bisnis Indonesia |
| Dokumen cetak/keluaran sistem: faktur, surat jalan, berita acara, slip gaji, laporan export | Label & narasi pada dokumen mengikuti Bahasa Indonesia resmi |
| Pesan yang ditampilkan ke pengguna akhir lewat field `message` pada response error | Isi pesan boleh Bahasa Indonesia; `code` error tetap Bahasa Inggris (mis. `STOCK_INSUFFICIENT`) |
| Data bisnis yang dimasukkan pengguna (nama produk, catatan, alasan override) | Bukan kode; mengikuti isi sebenarnya |

Ketentuan tambahan:

1. Dilarang mencampur bahasa dalam satu identifier/komentar (mis. `fn hitung_stok_tersedia()` atau `// allocate stok FEFO` — keduanya ditolak saat review).
2. Istilah domain yang tidak memiliki padanan Inggris yang lazim tetap memakai istilah Inggris standar industri pada kode dan memetakannya di Glosarium (Bagian 16); contoh: `Principal`, `DeliveryOrder`, `GoodsReceipt`, `StockOpname`. Istilah regulasi yang dipertahankan (mis. singkatan pada dokumen cetak seperti NIE, ED, CDOB) boleh tampil pada dokumen/keluaran, sedangkan pada kode memakai bentuk Inggrisnya (`distribution_license_number`, `expiry_date`) atau singkatan yang sudah menjadi nama field baku dan didokumentasikan.
3. String literal pada kode yang merupakan label dokumen cetak/export boleh Bahasa Indonesia karena ia adalah isi dokumen, bukan kode; string semacam itu dikumpulkan pada modul/template dokumen, bukan tersebar di logika bisnis.
4. Reviewer wajib menolak PR yang melanggar aturan ini; pemeriksa otomatis (pencarian kata Bahasa Indonesia umum pada `src/`) dijalankan sebagai bagian dari validasi manual sebelum merge (daftar katanya dipelihara di repositori).

---

## 7. Spesifikasi Fungsional (SPEC)

Untuk setiap modul dicantumkan: aktor utama, entitas inti, perilaku wajib, dan aturan validasi kunci. Detail field mengikuti Bagian 8.

### 7.1 IAM (Identity & Access Management)

- **Aktor:** Super Admin, Admin Cabang.
- **Entitas:** `users`, `roles`, `permissions`, `user_roles`, `user_scopes` (cabang/gudang), `refresh_tokens`, `audit_logs`.
- **Perilaku:**
  - Login dengan username/email + password (Argon2id), menerbitkan access token (umur pendek) + refresh token (dapat dicabut).
  - CRUD user & role; assignment peran dan scope cabang/gudang per user.
  - Middleware menolak request tanpa token valid (`401`) dan tanpa izin/scope (`403`).
  - Audit log mencatat login, perubahan master, approval, mutasi stok, dan perubahan harga.
- **Validasi kunci:** password minimal 8 karakter; user nonaktif tidak dapat login; user tidak dapat melihat data cabang di luar scopenya.

### 7.2 Master Data

- **Aktor:** Admin Master, APJ.
- **Entitas:** `companies`, `branches`, `warehouses`, `storage_locations`, `product_categories`, `products`, `product_units`, `principals`, `suppliers`, `customers`, `regions`, `tax_types`.
- **Perilaku:**
  - Organisasi: satu perusahaan, banyak cabang, setiap cabang memiliki ≥1 gudang; gudang memiliki zona (ambient, cold 2–8°C, narkotika/terkunci) dan lokasi rak.
  - Produk: CRUD dengan satuan bertingkat & konversi, harga beli/jual (termasuk harga per jenis customer), NIE + tanggal berlaku, golongan, kategori, suhu simpan, stok minimum.
  - Supplier/principal: data perusahaan, izin distributor, termin, kontak.
  - Customer: jenis fasilitas, nomor izin & masa berlaku, APJ customer + SIPA, wilayah, termin, plafon kredit, flag izin produk khusus.
  - Semua master memiliki status aktif/nonaktif (soft delete); master nonaktif tidak dapat dipakai di dokumen baru.
- **Validasi kunci:** NIE kedaluwarsa memblokir distribusi produk; kode produk & nomor izin customer unik; konversi satuan harus konsisten (faktor > 0).

### 7.3 Procurement (Pengadaan)

- **Aktor:** Purchasing, APJ, Kepala Gudang, Finance (melihat harga).
- **Entitas:** `purchase_requisitions`, `purchase_orders`, `goods_receipts`, `qc_inspections`, `purchase_returns`, `destruction_records` (pemusnahan) beserta tabel detail masing-masing.
- **Perilaku:**
  - PR dibuat manual atau dari usulan stok minimum; PO diterbitkan ke supplier setelah approval berjenjang.
  - Penerimaan mencatat per item: batch, ED, qty diterima, qty ditolak, kondisi kemasan & suhu (untuk cold-chain).
  - QC oleh APJ/apoteker: lolos → stok `available`; meragukan → `quarantine`; gagal → ditolak/retur ke supplier.
  - Retur pembelian dari stok karantina/rusak; pemusnahan produk expired/rusak dengan berita acara (nomor, saksi, metode).
- **Validasi kunci:** qty diterima tidak melebihi qty PO (toleransi terkonfigurasi); batch duplikat pada penerimaan yang sama digabung; ED minimal yang diterima dapat diatur (mis. menolak ED < 6 bulan tanpa approval APJ).

### 7.4 Inventory / Warehouse

- **Aktor:** Kepala Gudang, Petugas Gudang, APJ.
- **Entitas:** `stock_ledger`, `stock_balances` (materialisasi saldo per gudang-batch-status), `stock_reservations`, `stock_transfers`, `stock_opnames`, `temperature_logs`, `recall_records`.
- **Perilaku:**
  - Ledger append-only untuk tipe mutasi: `IN`, `OUT`, `TRANSFER_OUT/IN`, `ADJUSTMENT`, `RETURN_IN/OUT`, `DESTRUCTION`.
  - Alokasi FEFO otomatis; reservasi saat SO approved dan pelepasan saat DO terbit/batal.
  - Transfer antar gudang dengan status transit (keluar dari asal → diterima di tujuan, selisih tercatat).
  - Stock opname per gudang/batch menghasilkan selisih yang butuh approval sebelum adjustment.
  - Log suhu cold-chain per gudang per hari dan per pengiriman; penyimpangan suhu memicu status karantina untuk batch terkait (dengan disposisi APJ).
  - Recall: penandaan batch recall → daftar customer penerima → status pengembalian per customer.
- **Validasi kunci:** saldo tidak boleh negatif; mutasi atas stok `quarantine/expired/damaged` hanya untuk disposisi yang diizinkan; opname membekukan mutasi batch yang sedang diopname.

### 7.5 Sales & Distribution

- **Aktor:** Sales/Admin Penjualan, APJ, Gudang, Ekspedisi.
- **Entitas:** `sales_orders`, `picking_lists`, `packings`, `delivery_orders`, `sales_invoices`, `sales_returns` beserta detail; `special_order_letters` untuk produk khusus.
- **Perilaku:**
  - SO memvalidasi: customer aktif & izin sesuai golongan, plafon kredit (piutang berjalan + SO baru), harga sesuai daftar harga customer.
  - Picking list dihasilkan dari alokasi FEFO; petugas gudang mengonfirmasi batch & qty aktual; selisih mengurangi alokasi.
  - Packing mencatat koli; DO/surat jalan mencetak daftar batch & ED per item untuk pemeriksaan penerima.
  - Konfirmasi penerimaan customer menutup DO; faktur diterbitkan dari DO yang terkirim (satu DO satu faktur, atau faktur gabungan per periode bila dikonfigurasi).
  - Retur penjualan masuk karantina → QC menentukan kembali ke stok atau musnah.
- **Validasi kunci:** SO narkotika/psikotropika wajib melampirkan nomor surat pesanan khusus; qty kirim tidak melebihi qty picking; faktur tidak dapat diterbitkan dari DO yang belum terkirim.

### 7.6 Produk Khusus & Kepatuhan (Compliance)

- **Aktor:** APJ (penanggung jawab utama), Admin Kepatuhan.
- **Entitas:** `controlled_stock_books` (buku stok khusus), `special_order_letters`, `compliance_reports` (jejak export).
- **Perilaku:**
  - Stok narkotika/psikotropika/prekursor dipisahkan secara logis (zona terkunci) dan tercatat di buku khusus: setiap masuk/keluar terekam dengan dokumen sumber.
  - Export laporan produk khusus per periode: stok awal, penerimaan, penyaluran per customer, stok akhir.
  - Export laporan distribusi umum per produk/batch/customer/periode dan dokumen CDOB (penerimaan, penyimpanan & suhu, pengiriman, retur, recall, pemusnahan).
  - Setiap export tercatat (siapa, kapan, filter) untuk keperluan audit.
- **Validasi kunci:** hanya APJ/peran khusus yang dapat menyetujui transaksi produk khusus; laporan tidak dapat diubah setelah diexport (hanya dapat diexport ulang dengan jejak baru).

### 7.7 CRM

- **Aktor:** Sales, Sales Supervisor, Marketing.
- **Entitas:** `customer_visits`, `sales_targets`, `commission_rules`, `commission_calculations`.
- **Perilaku:** profil customer 360 (izin, piutang, riwayat SO/retur/kunjungan), pencatatan kunjungan & hasilnya, target per sales/cabang/periode, perhitungan komisi dari faktur lunas.
- **Validasi kunci:** komisi hanya dihitung dari faktur berstatus lunas; kunjungan tercatat pada customer dalam wilayah sales terkait.

### 7.8 Finance & Accounting

- **Aktor:** Finance, Accounting, Pimpinan (laporan).
- **Entitas:** `chart_of_accounts`, `journal_entries` + `journal_lines`, `accounts_payable`, `accounts_receivable`, `payments`, `cash_bank_accounts`, `cash_bank_transactions`, `tax_periods`.
- **Perilaku:**
  - Jurnal otomatis dari peristiwa bisnis: penerimaan barang (persediaan/hutang), faktur penjualan (piutang/penjualan/PPN keluaran), retur, pembayaran AP/AR, pemusnahan (kerugian), adjustment stok, payroll.
  - AP/AR dengan umur piutang/hutang (aging), pembayaran parsial, dan status `open/partial/paid/overdue`.
  - Kas/bank: mutasi masuk/keluar terhubung ke pembayaran; rekonsiliasi manual terhadap rekening koran (import CSV mutasi bank bersifat opsional lanjutan).
  - Laporan: buku besar, neraca saldo, neraca, laba rugi, arus kas sederhana; rekap PPN masukan/keluaran per periode untuk pelaporan pajak & export e-Faktur Coretax (XML) + rekap internal (CSV) — lihat Bagian 17.
  - Periode akuntansi dapat ditutup (`closed`); jurnal tidak dapat diubah pada periode tertutup, koreksi lewat jurnal balik.
- **Validasi kunci:** setiap jurnal balance (total debit = total kredit); jurnal posted tidak dapat diedit/dihapus; nomor bukti unik per periode.

### 7.9 HR & Payroll

- **Aktor:** HR, Finance (pembayaran gaji).
- **Entitas:** `employees`, `departments`, `positions`, `salary_components`, `employee_salaries`, `attendances`, `payroll_periods`, `payroll_details`, `payslips`.
- **Perilaku:**
  - Data karyawan terhubung opsional ke `users` (karyawan yang memakai sistem) dan ke cabang penempatan.
  - Komponen gaji terkonfigurasi: gaji pokok, tunjangan tetap/tidak tetap, potongan, BPJS Kesehatan & Ketenagakerjaan (iuran perusahaan/karyawan), PPh 21.
  - Payroll per periode: hitung dari komponen + kehadiran, hasilkan detail per karyawan, slip gaji PDF, dan jurnal payroll ke finance setelah disetujui.
  - Tarif PPh 21 & BPJS disimpan sebagai tabel konfigurasi berversi (efektif per tanggal), bukan konstanta kode.
- **Validasi kunci:** payroll periode yang sama tidak dapat diproses ganda; perubahan komponen tidak mengubah payroll yang sudah `paid`; total payroll pada jurnal sama dengan total detail payroll.

### 7.10 Reporting & BI

- **Aktor:** Pimpinan, APJ, Finance, Sales Supervisor.
- **Entitas:** tidak ada tabel transaksi baru; memakai view/agregasi + `report_exports` untuk jejak export besar.
- **Perilaku:** endpoint dashboard (penjualan per cabang/produk/customer, stok kritis & ED terdekat, piutang jatuh tempo, produk khusus), laporan operasional yang dapat difilter & diexport, export besar dijalankan sebagai background job dengan file hasil yang dapat diunduh.
- **Validasi kunci:** seluruh laporan menghormati scope cabang/gudang peminta; angka laporan stok sama dengan agregasi ledger pada saat yang sama.

### 7.11 System

- **Perilaku:** upload lampiran dokumen (surat pesanan khusus, berita acara, bukti terima) dengan batas tipe/ukuran; antrean job PostgreSQL untuk alert ED, rekalkulasi saldo, dan export besar; notifikasi internal sederhana (daftar tugas/alert per peran, tanpa email/SMS pada tahap awal).

---

## 8. Spesifikasi Data

### 8.1 Konvensi Skema

- Primary key `id UUID` (atau `BIGINT` identity untuk tabel ledger bervolume tinggi); setiap tabel bisnis memiliki `created_at`, `updated_at`, `created_by`, dan soft delete (`deleted_at`) untuk master.
- Uang disimpan sebagai `NUMERIC(19,4)` (tanpa floating point); kuantitas sebagai `NUMERIC(19,4)` untuk mengakomodasi satuan pecahan; tanggal ED sebagai `DATE`.
- Status dokumen & stok memakai enum PostgreSQL atau `TEXT` + check constraint agar migrasi lebih luwes.
- Indeks wajib: stok `(warehouse_id, product_id, expiry_date)`, ledger `(product_id, batch_no)`, dokumen `(branch_id, status, created_at)`, AR/AP `(customer/supplier_id, due_date, status)`.

### 8.2 Daftar Tabel Inti per Modul

| Modul | Tabel inti |
|---|---|
| IAM | `users`, `roles`, `permissions`, `user_roles`, `user_scopes`, `refresh_tokens`, `audit_logs` |
| Master | `companies`, `branches`, `warehouses`, `storage_locations`, `product_categories`, `products`, `product_units`, `product_prices`, `principals`, `suppliers`, `customers`, `regions` |
| Procurement | `purchase_requisitions(+items)`, `purchase_orders(+items)`, `goods_receipts(+items)`, `qc_inspections(+items)`, `purchase_returns(+items)`, `destruction_records(+items)` |
| Inventory | `stock_ledger`, `stock_balances`, `stock_reservations`, `stock_transfers(+items)`, `stock_opnames(+items)`, `temperature_logs`, `recall_records(+items)` |
| Sales | `sales_orders(+items)`, `picking_lists(+items)`, `packings`, `delivery_orders(+items)`, `sales_invoices(+items)`, `sales_returns(+items)`, `special_order_letters` |
| Compliance | `controlled_stock_books`, `compliance_exports` |
| CRM | `customer_visits`, `sales_targets`, `commission_rules`, `commission_calculations` |
| Finance | `chart_of_accounts`, `accounting_periods`, `journal_entries`, `journal_lines`, `accounts_payable`, `accounts_receivable`, `payments`, `payment_allocations`, `cash_bank_accounts`, `cash_bank_transactions` |
| HR | `employees`, `departments`, `positions`, `salary_components`, `tax_brackets`, `employee_salaries`, `attendances`, `payroll_periods`, `payroll_details` |
| System | `attachments`, `job_queue`, `notifications`, `report_exports`, `document_sequences` |

### 8.3 Invariant Data (tidak boleh dilanggar kode)

1. `stock_balances.qty >= 0` untuk status `available` dan `reserved`; setiap perubahan saldo memiliki entri `stock_ledger` yang bersesuaian dalam transaksi yang sama.
2. Setiap `journal_entries` memenuhi `SUM(debit) = SUM(credit)` pada `journal_lines` miliknya.
3. Dokumen `completed` bersifat immutable; perubahan hanya lewat dokumen koreksi/retur yang merujuk dokumen asal.
4. `sales_orders` untuk golongan narkotika/psikotropika/prekursor selalu memiliki `special_order_letter_id` yang valid.
5. Satu `payroll_periods` hanya memiliki satu payroll final per karyawan.

---

## 9. Spesifikasi API

### 9.1 Konvensi Umum

- Base path `/api/v1`; format JSON; penamaan resource jamak (`/products`, `/sales-orders`).
- Response sukses: `{ "data": ..., "meta": { "page", "per_page", "total" } }` untuk daftar.
- Response gagal: `{ "error": { "code": "VALIDATION_ERROR", "message": "...", "details": [...] } }`.
- Pagination `?page=&per_page=` (baku 20, maks 100), sorting `?sort=field:asc|desc`, filter eksplisit per resource (contoh `?branch_id=&status=&search=`).
- Seluruh endpoint (kecuali `POST /auth/login`, `POST /auth/refresh`, `GET /health`) wajib header `Authorization: Bearer <access_token>`.
- Idempotency: pembuatan dokumen menerima header `Idempotency-Key` opsional agar retry jaringan tidak menggandakan dokumen.

### 9.2 Kelompok Endpoint

| Kelompok | Contoh endpoint | Keterangan |
|---|---|---|
| Health & Docs | `GET /health`, `GET /swagger-ui`, `GET /api-docs/openapi.json` | Tanpa auth untuk health & docs |
| Auth | `POST /auth/login`, `POST /auth/refresh`, `POST /auth/logout`, `GET /auth/me` | JWT + refresh rotation |
| IAM | `CRUD /users`, `CRUD /roles`, `GET /permissions`, `GET /audit-logs` | Super Admin / Admin Cabang |
| Master | `CRUD /branches`, `/warehouses`, `/products`, `/suppliers`, `/customers` | Dengan filter scope |
| Procurement | `POST /purchase-orders`, `POST /goods-receipts`, `POST /qc-inspections`, `POST /purchase-returns`, `POST /destructions` + transisi status `submit/approve/cancel` | Approval via endpoint transisi |
| Inventory | `GET /stocks`, `GET /stock-ledger`, `POST /stock-transfers`, `POST /stock-opnames`, `POST /temperature-logs`, `POST /recalls` | Stok hanya dibaca; mutasi lewat dokumen |
| Sales | `POST /sales-orders`, `POST /pickings`, `POST /delivery-orders`, `POST /sales-invoices`, `POST /sales-returns` + transisi status | Validasi izin & kredit di service |
| Compliance | `GET /controlled-stock-books`, `POST /compliance/exports/distribution`, `POST /compliance/exports/controlled-products`, `POST /compliance/exports/cdob` | Menghasilkan file + jejak export |
| CRM | `GET /customers/{id}/overview`, `CRUD /customer-visits`, `CRUD /sales-targets`, `POST /commissions/calculate` | Terhubung sales & finance |
| Finance | `CRUD /chart-of-accounts`, `GET /journals`, `GET /accounts-receivable`, `GET /accounts-payable`, `POST /payments`, `GET /finance/reports/*` | Laporan: ledger, neraca, laba rugi, aging |
| HR | `CRUD /employees`, `CRUD /salary-components`, `POST /payrolls`, `POST /payrolls/{id}/approve`, `GET /payrolls/{id}/payslips` | Slip gaji sebagai file PDF |
| Reporting | `GET /reports/dashboard`, `GET /reports/sales`, `GET /reports/stocks`, `POST /reports/exports` | Export besar via job |

### 9.3 Aturan Transisi Status Dokumen

Semua dokumen bisnis memakai pola yang sama agar konsisten dan mudah diuji:

```text
draft ──submit──▶ submitted ──approve──▶ approved ──process──▶ processed ──▶ completed
  │                   │                        │
  └──────cancel───────┴───────cancel───────────┘ (cancel hanya sebelum processed, dengan alasan)
```

Setiap transisi mencatat pelaku, waktu, dan catatan ke tabel approval/audit dokumen tersebut.

---

## 10. Spesifikasi Non-Fungsional

| Aspek | Persyaratan |
|---|---|
| Keamanan | Argon2id untuk password; JWT ditandatangani dengan secret dari environment; rate limit pada endpoint login; upload dibatasi tipe (PDF/JPG/PNG/XLSX) & ukuran; tidak ada data sensitif pada log |
| Audit | `audit_logs` untuk perubahan master, harga, approval, dan mutasi stok; log aplikasi terstruktur via `tracing` dengan `request_id` |
| Konsistensi | Transaksi database untuk setiap operasi multi-tabel; kunci baris (`SELECT ... FOR UPDATE`) pada saldo stok & jurnal saat posting |
| Performa awal | Target beban single company: ratusan user, ribuan dokumen/hari; indeks sesuai Bagian 8.1; laporan berat dijalankan sebagai job, bukan request sinkron |
| Ketersediaan & backup | Backup PostgreSQL harian (di luar aplikasi, didokumentasikan di README deployment); prosedur restore diuji sebelum rilis pertama |
| Konfigurasi | Semua rahasia & parameter lewat environment (`.env`); contoh lengkap di `.env.example` tanpa nilai asli |
| Observabilitas | `GET /health` memeriksa koneksi database; log error menyertakan kode error API yang sama dengan response |
| Lokalisasi | Pesan error & dokumen cetak Bahasa Indonesia; waktu disimpan UTC, ditampilkan `Asia/Jakarta`; format mata uang IDR |

---

## 11. Panduan Agent & Developer (AGENTS)

Bagian ini adalah kontrak kerja untuk developer maupun AI coding agent yang mengerjakan proyek ini. Ikuti sebelum menulis kode.

### 11.1 Peran & Tanggung Jawab

| Peran sistem | Diwakili oleh | Tanggung jawab dalam pengembangan |
|---|---|---|
| Product Owner | Pemilik bisnis PBF | Menyetujui scope, urutan rilis, dan revisi dokumen ini |
| APJ / Domain Expert | Apoteker penanggung jawab | Memvalidasi aturan CDOB, FEFO, QC, dan produk khusus |
| Backend Developer / Agent | Pengembang (manusia/AI) | Mengimplementasikan per slice, menulis test, menjaga invariant Bagian 8.3 |
| Reviewer | Developer lain / PO | Mereview PR per slice sebelum merge |

Peran pengguna aplikasi (bukan tim pengembang) yang menjadi dasar RBAC: `super_admin`, `admin_cabang`, `apj`, `purchasing`, `kepala_gudang`, `petugas_gudang`, `sales`, `sales_supervisor`, `finance`, `accounting`, `hr`, `pimpinan` (read-only laporan).

### 11.2 Aturan Kerja

1. **Satu slice satu fokus.** Kerjakan slice sesuai urutan Bagian 12; jangan mencampur modul lain ke dalam satu perubahan.
2. **Migrasi dulu, kode kemudian.** Setiap perubahan skema adalah file migrasi baru; dilarang mengubah migrasi yang sudah berjalan di lingkungan mana pun.
3. **Invariant tidak bisa ditawar.** Aturan pada Bagian 4 dan 8.3 ditegakkan di service layer + constraint database, dan dibuktikan dengan test.
4. **Tidak ada logika bisnis di handler.** Handler Axum hanya memvalidasi input, memanggil service, dan memetakan error; logika berada di service modul. Seluruh lapisan mengikuti Bagian 6.4 (handler → service → domain → repository); pelanggaran layering adalah alasan penolakan review.
5. **Kontrak API stabil.** Perubahan endpoint yang merusak (breaking) wajib menaikkan versi path atau dicatat sebagai revisi dokumen ini.
6. **Bahasa kode Inggris (mengikat, lihat Bagian 6.5):** seluruh kode — identifier, komentar, nama file/tabel/kolom/endpoint/field JSON, log internal, nama test & commit message — wajib Bahasa Inggris. Hanya dokumen (berkas Markdown, dokumen cetak, pesan pengguna, dan data input pengguna) yang boleh Bahasa Indonesia. PR yang melanggar ditolak.
7. **Best practice wajib:** ikuti Bagian 6.4 secara keseluruhan — separation of concerns, SOLID pragmatis, transaksi per use case, validasi di batas sistem, test piramida, dan gerbang `cargo test`/`clippy`/`fmt` bersih sebelum merge.
8. **Keamanan:** jangan pernah meng-commit `.env` asli, secret, atau data produksi; data uji hanya data fiktif.
9. **Review sebelum commit (mengikat, lihat Bagian 11.5):** setelah setiap fase/slice selesai, biarkan seluruh perubahan tidak ter-commit di branch `main` untuk direview pengguna terlebih dahulu. Dilarang membuat commit, push, tag, atau branch baru tanpa perintah eksplisit dari pengguna.

### 11.3 Perintah Baku (setelah Fase 0 tersedia)

```bash
docker compose up -d          # PostgreSQL lokal
cargo run                     # menjalankan API
sqlx migrate run              # menerapkan migrasi
cargo test                    # unit + integration test
cargo clippy -- -D warnings   # lint wajib bersih
cargo fmt --check             # format wajib bersih
```

### 11.4 Definition of Done per Slice

Sebuah slice dinyatakan selesai bila: (a) migrasi berjalan dari database kosong, (b) endpoint slice terdokumentasi di OpenAPI, (c) test integrasi skenario utama + kasus validasi kunci lulus, (d) `cargo clippy` & `cargo fmt --check` bersih, (e) scope RBAC slice terverifikasi dengan minimal dua peran berbeda.

### 11.5 Aturan Git & Review Sebelum Commit (Mengikat)

Aturan ini mengikat seluruh eksekusi plan, termasuk pekerjaan oleh AI coding agent maupun developer manusia:

1. **Hanya branch `main`.** Repositori hanya menggunakan branch `main`. Dilarang membuat branch fitur/topik, worktree terpisah untuk publikasi, tag, atau remote push tanpa perintah eksplisit dari pengguna. Seluruh pekerjaan dilakukan dan ditinggalkan di working tree branch `main`.
2. **Tidak ada commit otomatis.** Penyelesaian satu fase atau satu slice BUKAN izin untuk commit. Setelah fase/slice selesai dan lulus Validation Plan (Bagian 14), pelaksana berhenti, membiarkan seluruh perubahan dalam keadaan tidak ter-commit (untracked/modified di `main`), dan melaporkan: ringkasan perubahan per file, hasil test/lint yang dijalankan, serta cara mereview (mis. `git status`, `git diff`).
3. **Review oleh pengguna adalah gerbang.** Pengguna mereview perubahan yang belum ter-commit tersebut. Pelaksana hanya melanjutkan (memperbaiki temuan review atau pindah ke slice berikutnya) sesuai instruksi pengguna setelah review.
4. **Commit hanya atas perintah eksplisit, hanya lokal.** Commit dibuat lokal di branch `main` hanya bila pengguna memerintahkan secara eksplisit (mis. "commit"). Isi dan pesan commit mengikuti perintah tersebut serta konvensi Bahasa Inggris pada Bagian 6.5 (contoh: `feat(inventory): add FEFO allocation`). Satu perintah commit mencakup tepat satu fase/slice yang sudah direview, kecuali pengguna memerintahkan penggabungan.
5. **Push bukan bagian dari commit lokal.** `git push`, pembuatan remote, tag, dan publikasi apa pun memerlukan perintah eksplisit yang terpisah; perintah "commit" tidak pernah ditafsirkan sebagai izin push.
6. **Keadaan sebelum commit pertama.** Hal yang sama berlaku untuk berkas perencanaan ini: `PLAN.md` ditinggalkan tidak ter-commit sampai pengguna memerintahkan commit pertama.

---

## 12. Roadmap & Slice Plan

Roadmap dibagi menjadi fase rilis; setiap fase dipecah menjadi slice vertikal yang dapat diuji ujung-ke-ujung. Urutan slice di dalam fase adalah urutan pengerjaan; slice bertanda ⛓ bergantung pada slice sebelumnya.

### Fase 0 — Fondasi (Rilis: kerangka berjalan)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S0.1 Bootstrap proyek | Inisialisasi Cargo, struktur folder Bagian 6.2, config env, pool sqlx, `GET /health`, Docker Compose, `.env.example` | — |
| S0.2 Kerangka API | Router Axum, middleware request-id/logging/error handler, format response & error Bagian 9.1, OpenAPI + Swagger UI kosong | S0.1 |
| S0.3 IAM & Auth | Migrasi IAM, Argon2id, login/refresh/logout, middleware Auth + RBAC + scope, seed super admin dari environment (Q10), audit log dasar | S0.2 |
| S0.4 Master organisasi | CRUD perusahaan, cabang, gudang, lokasi penyimpanan; penomoran dokumen (`document_sequences`) | S0.3 |

### Fase 1 — Master Data Farmasi (Rilis: master siap pakai)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S1.1 Master produk | Kategori, produk, satuan & konversi, harga, NIE/golongan/suhu simpan | S0.4 |
| S1.2 Master partner | Principal, supplier, customer fasilitas (izin, APJ, SIPA, plafon kredit, flag khusus), wilayah | S0.4 |
| S1.3 Referensi & validasi master | Status aktif/nonaktif, keunikan kode/izin, blokir distribusi produk NIE kedaluwarsa | S1.1, S1.2 |

### Fase 2 — Procurement & Penerimaan (Rilis: barang bisa masuk)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S2.1 Purchase order | PR → PO dengan approval berjenjang dan transisi status Bagian 9.3 | S1.3 |
| S2.2 Goods receipt & QC | Penerimaan per batch/ED, QC lolos/karantina/tolak, stok perdana masuk ledger (prasyarat: ledger S3.1 dikerjakan bersamaan di slice ini) | S2.1 |
| S2.3 Retur beli & pemusnahan | Retur pembelian dari karantina, pemusnahan dengan berita acara | S2.2 |

### Fase 3 — Inventory / Warehouse (Rilis: stok tertelusur penuh)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S3.1 Ledger & saldo stok | `stock_ledger`, `stock_balances`, query stok per gudang/batch/status (dikerjakan sebagai fondasi S2.2, diselesaikan di sini) | S2.2 |
| S3.2 FEFO & reservasi | Alokasi FEFO, reservasi SO, pelepasan reservasi | S3.1 |
| S3.3 Transfer & opname | Transfer antar gudang (transit), stock opname & adjustment berapproval | S3.1 |
| S3.4 Cold-chain & recall | Log suhu, karantina akibat penyimpangan suhu, recall batch & pelacakan customer penerima, alert mendekati ED (job) | S3.1 |

### Fase 4 — Sales, Distribusi & CRM Dasar (Rilis: barang bisa keluar & tertagih)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S4.1 Sales order | SO dengan validasi izin customer, plafon kredit, harga; reservasi FEFO saat approved | S3.2 |
| S4.2 Picking, packing & DO | Picking list, konfirmasi batch aktual, packing koli, surat jalan (PDF), konfirmasi penerimaan | S4.1 |
| S4.3 Faktur & retur jual | Faktur dari DO terkirim, retur penjualan → karantina → disposisi QC | S4.2 |
| S4.4 CRM dasar | Customer 360, kunjungan sales, target penjualan | S4.1 |

### Fase 5 — Produk Khusus & Kepatuhan (Rilis: siap audit CDOB)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S5.1 Produk khusus | Surat pesanan khusus, buku stok khusus, pembatasan peran APJ pada SO/PO produk khusus | S4.3 |
| S5.2 Export kepatuhan | Export distribusi, produk khusus (siap SIPNAP), dan paket dokumen CDOB; jejak export | S5.1, S3.4 |

**🎯 Milestone Rilis 1: Fase 0–5 selesai = sistem distribusi PBF dapat dipakai operasional.**

### Fase 6 — Finance & Accounting

| Slice | Isi | Bergantung pada |
|---|---|---|
| S6.1 CoA & jurnal inti | Chart of accounts, periode akuntansi, jurnal manual & buku besar, penutupan periode | Rilis 1 |
| S6.2 Jurnal otomatis & AP/AR | Jurnal dari penerimaan/faktur/retur, hutang & piutang, pembayaran parsial, aging | S6.1 |
| S6.3 Kas/bank & laporan keuangan | Kas/bank, rekonsiliasi manual, neraca, laba rugi, arus kas, rekap PPN & export e-Faktur Coretax (XML) | S6.2 |

### Fase 7 — HR & Payroll

| Slice | Isi | Bergantung pada |
|---|---|---|
| S7.1 Data kepegawaian | Departemen, jabatan, karyawan, komponen gaji, tabel tarif PPh 21/BPJS berversi | Rilis 1 |
| S7.2 Payroll | Kehadiran, perhitungan payroll, approval, slip gaji PDF, jurnal payroll ke S6.1 | S7.1, S6.1 |

### Fase 8 — Reporting, BI & Hardening (Rilis: ERP penuh)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S8.1 Dashboard & laporan BI | Dashboard pimpinan, laporan penjualan/stok/piutang, komisi sales dari faktur lunas | S6.2, S4.4 |
| S8.2 Hardening & rilis | Optimasi indeks/query laporan, uji backup-restore, seed data demo, dokumentasi deployment & panduan API | Semua fase |

**🎯 Milestone Rilis 2: Fase 6–8 selesai = ERP distribusi penuh sesuai scope Bagian 3.1.**

---

## 13. Todo / Backlog Eksekusi

Gunakan daftar ini sebagai checklist pengerjaan. Centang hanya bila Definition of Done (Bagian 11.4) terpenuhi.

### Fase 0 — Fondasi

- [ ] S0.1 Bootstrap proyek, Docker Compose, health check
- [ ] S0.2 Kerangka API, format error, OpenAPI/Swagger
- [ ] S0.3 IAM: user/role/permission/scope, JWT + Argon2id, audit log, seed super admin
- [ ] S0.4 Master organisasi: perusahaan, cabang, gudang, lokasi, penomoran dokumen

### Fase 1 — Master Data

- [ ] S1.1 Produk: kategori, satuan & konversi, harga, NIE/golongan
- [ ] S1.2 Partner: principal, supplier, customer berizin
- [ ] S1.3 Validasi master & status aktif/nonaktif

### Fase 2–3 — Procurement & Inventory

- [ ] S2.1 PR → PO + approval
- [ ] S2.2 Goods receipt per batch/ED + QC
- [ ] S2.3 Retur pembelian & pemusnahan
- [ ] S3.1 Ledger & saldo stok
- [ ] S3.2 FEFO & reservasi
- [ ] S3.3 Transfer antar gudang & stock opname
- [ ] S3.4 Log suhu cold-chain, recall, alert ED

### Fase 4–5 — Sales, CRM & Kepatuhan

- [ ] S4.1 Sales order + validasi izin & kredit
- [ ] S4.2 Picking, packing, surat jalan, konfirmasi terima
- [ ] S4.3 Faktur & retur penjualan
- [ ] S4.4 CRM: customer 360, kunjungan, target
- [ ] S5.1 Produk khusus: surat pesanan khusus & buku stok khusus
- [ ] S5.2 Export laporan distribusi, produk khusus & CDOB

### Fase 6–8 — Finance, HR, BI

- [ ] S6.1 CoA, jurnal, periode akuntansi
- [ ] S6.2 Jurnal otomatis, AP/AR, pembayaran, aging
- [ ] S6.3 Kas/bank, laporan keuangan, PPN & export e-Faktur Coretax (XML)
- [ ] S7.1 Karyawan, jabatan, komponen gaji, tarif pajak/BPJS
- [ ] S7.2 Payroll, slip gaji, jurnal payroll
- [ ] S8.1 Dashboard BI & komisi sales
- [ ] S8.2 Hardening: indeks, backup-restore, seed demo, dokumentasi deployment

---

## 14. Validation Plan

### 14.1 Gerbang Kualitas Setiap Slice

Jalankan dan pastikan lulus sebelum slice dinyatakan selesai:

```bash
cargo test                    # seluruh test (unit + integrasi)
cargo clippy -- -D warnings
cargo fmt --check
sqlx migrate run              # dari database kosong harus berhasil
```

### 14.2 Bukti Fungsional per Milestone

| Milestone | Skenario bukti (lewat API/Swagger dengan data uji fiktif) | Bukti yang diharapkan |
|---|---|---|
| Fase 0 | Login sebagai super admin & user cabang; akses data cabang lain | Login berhasil; akses lintas cabang ditolak `403` |
| Fase 1 | Buat produk dengan NIE kedaluwarsa; buat dua customer beda jenis izin | Produk terblokir untuk SO; master tersimpan dengan validasi unik |
| Fase 2–3 | PO → penerimaan 2 batch beda ED → QC lolos sebagian | Stok `available` hanya dari batch lolos QC; ledger sesuai |
| Fase 3 | SO disetujui untuk produk multi-batch | Alokasi memilih ED terdekat (FEFO); stok tidak negatif |
| Fase 4 | SO → picking → DO → faktur → retur sebagian | Retur masuk karantina; faktur hanya dari DO terkirim |
| Fase 5 | SO narkotika tanpa & dengan surat pesanan khusus; export laporan periode | Tanpa surat ditolak; export berisi stok awal/masuk/keluar/akhir |
| Fase 6 | Jalankan skenario Fase 4 lalu periksa jurnal & AR | Jurnal balance; piutang berkurang tepat setelah pembayaran |
| Fase 7 | Proses payroll satu periode untuk karyawan uji | Slip gaji terbit; jurnal payroll sama dengan total detail |
| Fase 8 | Buka dashboard & export laporan besar via job | Angka dashboard sama dengan agregasi ledger; file export terunduh |

### 14.3 Kasus Negatif Wajib (test integrasi)

1. Penjualan golongan keras/khusus ke customer tanpa izin sesuai → ditolak.
2. Pengeluaran stok dari status `quarantine`/`expired` untuk penjualan → ditolak.
3. Override FEFO tanpa peran & alasan → ditolak; dengan peran & alasan → berhasil dan teraudit.
4. Approval dilompati (mis. DO tanpa SO approved) → ditolak.
5. Jurnal tidak balance tidak dapat di-posting; jurnal pada periode tertutup ditolak.
6. Payroll ganda pada periode & karyawan yang sama → ditolak.

**Langkah validasi berisiko tertinggi:** konsistensi ledger stok ↔ saldo ↔ jurnal pada skenario gabungan beli–jual–retur–bayar. Bila satu angka tidak cocok, milestone tidak boleh dinyatakan selesai.

---

## 15. Risks, Assumptions & Open Questions

### 15.1 Risks

| Risiko | Dampak | Mitigasi dalam plan |
|---|---|---|
| Scope ERP penuh sangat besar (accounting & payroll setara modul distribusi) | Rilis operasional tertunda | Pemisahan Milestone Rilis 1 (Fase 0–5) dan Rilis 2 (Fase 6–8) |
| Aturan pajak (PPh 21/PPN) & BPJS berubah | Perhitungan payroll/pajak salah | Tarif sebagai tabel konfigurasi berversi efektif per tanggal (S7.1), bukan konstanta |
| Kesalahan FEFO/ledger merusak kepercayaan stok | Produk expired terkirim; temuan audit CDOB | Ledger append-only, invariant Bagian 8.3, kasus negatif wajib Bagian 14.3 |
| Konkurensi: dua SO memesan batch yang sama | Overselling | Reservasi transaksional + kunci baris pada saldo saat alokasi |
| Format laporan pemerintah berubah | Export tidak diterima | Export terpusat di modul compliance/reporting agar satu titik perubahan |

### 15.2 Assumptions

- Satu perusahaan (dapat memiliki banyak cabang/gudang); tidak ada pemisahan data antar perusahaan.
- Seluruh dokumen bisnis berbahasa Indonesia; mata uang baku IDR.
- Pengguna mengakses lewat API (frontend menyusul terpisah); belum ada kebutuhan offline di gudang.
- Data awal (master produk/customer) akan diimpor manual atau lewat endpoint create; impor massal Excel tidak termasuk Fase 1 kecuali diminta terpisah.

### 15.3 Keputusan yang Sudah Dikunci (sebelumnya Open Questions)

Seluruh pertanyaan berikut sudah disetujui pemilik produk untuk mengikuti rekomendasi baku. Perubahan di kemudian hari dicatat sebagai revisi dokumen ini, bukan keputusan lisan di tengah pengerjaan slice.

| # | Keputusan | Status | Berlaku mulai |
|---|---|---|---|
| Q1 | Peran mengikuti Bagian 11.1; approval dua tingkat: pembuat → APJ/kepala fungsi untuk PO, SO, adjustment stok, dan pemusnahan | ✅ Dikunci — setuju rekomendasi | S0.3, S2.1 |
| Q2 | Penomoran dokumen per cabang per bulan, format `PREFIX/BRANCH_CODE/YYYY/MM/NNNN` (contoh `PO/JKT/2026/01/0001`) | ✅ Dikunci — setuju rekomendasi | S0.4 |
| Q3 | Harga jual bertingkat per jenis customer (apotek/RS/klinik/PBF lain), dapat dioverride per customer | ✅ Dikunci — ikut rekomendasi best practice | S1.1 |
| Q4 | Tolak penerimaan ED < 6 bulan tanpa approval APJ; peringatan ED pada 6/3/1 bulan | ✅ Dikunci — ikut rekomendasi best practice | S2.2 |
| Q5 | Komisi sales persentase datar dari faktur lunas, tarif terkonfigurasi per aturan komisi | ✅ Dikunci — ikut rekomendasi best practice | S8.1 |
| Q6 | Komponen payroll baku Bagian 7.9 (pokok, tunjangan, BPJS, PPh 21 terkonfigurasi); lembur & potongan keterlambatan menyusul bila diminta terpisah | ✅ Dikunci — ikut rekomendasi best practice | S7.1 |
| Q7 | Desain skema per kolom (tipe, FK, nullability, index) diserahkan per slice saat migrasi slice tersebut dibuat, mengikuti konvensi Bagian 8.1 & invariant 8.3 | ✅ Dikunci — design per slice | Setiap slice |
| Q8 | Format export SIPNAP/e-Report PBF dan e-Faktur mengikuti contoh best practice pada Bagian 17 (Lampiran) hasil riset sumber resmi; wajib diverifikasi ulang terhadap template resmi terbaru sebelum S5.2/S6.3 diimplementasikan | ✅ Dikunci — contoh dibuatkan dulu (Bagian 17) | S5.2, S6.3 |
| Q9 | Urutan S2.2/S3.1: migrasi inti ledger stok (`stock_ledger`, `stock_balances`) dibuat lebih dulu di awal Fase 2, sebelum logika goods receipt memposting stok | ✅ Dikunci — ikut rekomendasi best practice | S2.2 |
| Q10 | Akun super admin awal dibuat dari environment (`SEED_ADMIN_USERNAME`/`SEED_ADMIN_PASSWORD` pada `.env`), di-hash Argon2id saat seed, tanpa password baku di kode; pengerjaan pertama dimulai dari slice S0.1 saja lalu berhenti untuk review | ✅ Dikunci — pilihan pemilik produk | S0.3 (seed), S0.1 (mulai) |

Tidak ada pertanyaan terbuka yang menghalangi dimulainya Fase 0.

---

## 16. Glosarium

| Istilah | Arti |
|---|---|
| PBF | Pedagang Besar Farmasi — distributor sediaan farmasi berizin Kemenkes |
| APJ | Apoteker Penanggung Jawab cabang/gudang PBF |
| CDOB | Cara Distribusi Obat yang Baik — standar distribusi farmasi (setara GDP) |
| NIE | Nomor Izin Edar produk dari BPOM |
| SIPA | Surat Izin Praktik Apoteker |
| FEFO | First Expired, First Out — batch ED terdekat dikeluarkan lebih dulu |
| ED | Expiry Date, tanggal kedaluwarsa |
| Batch | Kelompok produksi produk dengan nomor & ED yang sama |
| QC | Quality Control — pemeriksaan mutu saat penerimaan/retur |
| DO | Delivery Order / surat jalan |
| SO / PO | Sales Order / Purchase Order |
| PR | Purchase Requisition — permintaan pengadaan |
| SIPNAP | Sistem Informasi Pelaporan Narkotika dan Psikotropika (Kemenkes) |
| AP / AR | Accounts Payable (hutang) / Accounts Receivable (piutang) |
| CoA | Chart of Accounts — bagan akun akuntansi |
| Principal | Pemilik merek/pabrik yang menunjuk distributor |
| Cold-chain | Rantai dingin: produk wajib suhu terkendali (mis. 2–8°C) |

---

---

## 17. Lampiran — Contoh Format Export Best Practice

> Lampiran ini adalah **contoh best practice hasil riset**, bukan salinan formulir resmi. Seluruh data pada contoh adalah **data fiktif/sintetis**. Sebelum S5.2 dan S6.3 diimplementasikan, unduh template resmi terbaru dari sumber primer di Bagian 17.4 dan sesuaikan pemetaan kolomnya; struktur internal sistem tidak berubah karena pemetaan terpusat di modul compliance/finance.

### 17.1 Prinsip Umum Export (berlaku untuk semua format)

1. Export dihasilkan dari ledger & dokumen final (`completed`), tidak pernah dari data draft.
2. Setiap berkas export memiliki header metadata (perusahaan, cabang, periode, waktu generate, pembuat) pada sistem jejak `compliance_exports`/`report_exports`, walaupun tidak seluruh metadata masuk ke dalam berkas yang diunggah.
3. Angka memakai titik sebagai pemisah desimal pada berkas mesin (CSV/XML) tanpa pemisah ribuan; tanggal pada berkas mesin mengikuti format yang disyaratkan penerima (lihat per format).
4. Satu periode export dapat dihasilkan ulang; setiap penghasilan ulang membuat jejak baru dan tidak menimpa jejak sebelumnya.
5. Berkas untuk manusia (rekap manajemen) memakai XLSX/PDF; berkas untuk diunggah ke sistem pemerintah memakai persis format penerima (CSV terstruktur/XML).

### 17.2 Contoh A — Laporan Produk Khusus (Narkotika, Psikotropika, Prekursor) untuk SIPNAP / e-Report PBF

**Dasar riset:** SIPNAP adalah aplikasi Kemenkes untuk pelaporan narkotika dan psikotropika yang dikelola Ditjen Kefarmasian dan Alat Kesehatan (sumber: laman layanan Kemenkes pada Bagian 17.4). Pelaporan bersifat bulanan dan, dari praktik pelaporan yang terdokumentasi pada sumber-sumber pada 17.4, mencakup sekurang-kurangnya: identitas sediaan, persediaan awal, penerimaan, penyaluran/penggunaan, dan persediaan akhir. Peraturan rujukan distribusi & pelaporan golongan ini adalah Permenkes No. 3 Tahun 2015 tentang Peredaran, Penyimpanan, Pemusnahan, dan Pelaporan Narkotika, Psikotropika, dan Prekursor Farmasi. Untuk PBF (distributor), kolom "penyaluran" dirinci per fasilitas penerima agar tertelusur — ini perluasan best practice dari format apotek/fasilitas pelayanan yang berorientasi penggunaan untuk resep.

**Frekuensi & batas waktu (best practice operasional):** bulanan, disiapkan sebelum tanggal 10 bulan berikutnya; sistem menandai periode yang belum diexport sebagai tugas APJ.

**Struktur rekap per produk (satu baris per produk per gudang):**

| Kolom | Arti | Sumber data di sistem |
|---|---|---|
| `period` | Periode laporan (`YYYY-MM`) | Parameter export |
| `warehouse_code` | Kode gudang/cabang pelapor | `warehouses.code` |
| `controlled_category` | `NARCOTIC` / `PSYCHOTROPIC` / `PRECURSOR` | `products.drug_class` |
| `product_code` | Kode produk internal | `products.code` |
| `product_name` | Nama dagang + generik | `products.name` |
| `dosage_form` | Bentuk sediaan (tablet, injeksi, dll) | `products.dosage_form` |
| `strength` | Kekuatan/konsentrasi | `products.strength` |
| `unit` | Satuan terkecil pelaporan | `product_units` (satuan dasar) |
| `opening_stock` | Persediaan awal periode | Agregasi `stock_ledger` sebelum periode |
| `received_qty` | Total penerimaan periode | Ledger `IN` periode berjalan |
| `distributed_qty` | Total penyaluran periode | Ledger `OUT` periode berjalan |
| `destroyed_qty` | Total pemusnahan periode | `destruction_records` |
| `closing_stock` | Persediaan akhir (= awal + diterima − disalurkan − dimusnahkan ± adjustment teraudit) | Agregasi ledger |
| `batch_details` | Rincian batch & ED stok akhir (pada lampiran detail) | `stock_balances` |

**Contoh isi (sintetis, CSV rekap internal — bukan berkas unggah SIPNAP):**

```csv
period,warehouse_code,controlled_category,product_code,product_name,dosage_form,strength,unit,opening_stock,received_qty,distributed_qty,destroyed_qty,closing_stock
2026-01,JKT-01,PSYCHOTROPIC,PSY-ALP-05,Alprazolam 0.5 mg,tablet,0.5 mg,tablet,1200,2000,1800,0,1400
2026-01,JKT-01,NARCOTIC,NAR-MOR-10,Morphine HCl 10 mg,tablet,10 mg,tablet,300,0,120,0,180
```

**Struktur detail penyaluran per transaksi (lampiran wajib untuk traceability PBF):**

| Kolom | Arti |
|---|---|
| `document_number` | Nomor delivery order |
| `document_date` | Tanggal penyaluran |
| `customer_name` / `customer_license_number` | Nama & nomor izin fasilitas penerima |
| `special_order_letter_number` | Nomor surat pesanan khusus dari pemesan |
| `product_code`, `batch_number`, `expiry_date` | Produk & batch yang disalurkan |
| `quantity`, `unit` | Jumlah tersalurkan |

Catatan implementasi S5.2: berkas unggah mengikuti persis templat SIPNAP/e-Report PBF yang berlaku saat itu; kedua struktur di atas adalah bentuk rekap internal & sumber pemetaannya, sehingga perubahan templat hanya mengubah lapisan pemetaan (mapping) tanpa mengubah skema data.

### 17.3 Contoh B — e-Faktur: Coretax XML (utama) + Rekap Internal CSV

**Temuan riset yang mengubah rencana awal:** format CSV warisan e-Faktur Desktop (baris `FK`/`OF`) **tidak lagi menjadi format impor yang berlaku**. Sejak Coretax berjalan (1 Januari 2025), DJP menyatakan format impor berubah dari CSV ke XML, dan DJP menyediakan template XML beserta converter Excel-ke-XML resmi di pajak.go.id (sumber primer Bagian 17.4). Ketentuan penerbitan faktur pada era Coretax mengikuti PER-11/PJ/2025 (berlaku 22 Mei 2025): nomor faktur 17 digit diterbitkan otomatis oleh DJP saat faktur berhasil diunggah & ditandatangani elektronik (2 digit kode transaksi + 2 digit kode status + 13 digit serial DJP), NPWP memakai 16 digit (NIK untuk orang pribadi; NPWP lama 15 digit diberi awalan `0`), dan batas unggah faktur keluaran adalah tanggal 20 bulan berikutnya. Karena scope proyek ini standalone + export (bukan host-to-host/PJAP), sistem menghasilkan berkas XML siap impor Coretax; penandatanganan & penerbitan nomor tetap terjadi di Coretax, bukan di sistem ini.

**Konsekuensi desain untuk S6.3 (wajib):**

- Kolom `tax_invoice_number` pada faktur penjualan disimpan sebagai teks, boleh kosong saat draft, dan diisi dari hasil Coretax setelah unggah berhasil; jangan mengarang nomor seri sendiri.
- NPWP customer & perusahaan disimpan & divalidasi sebagai teks 16 digit tanpa pemisah; dilarang menyimpan sebagai angka.
- Export utama: satu berkas XML `TaxInvoiceBulk` berisi banyak `TaxInvoice` (satu per faktur). Export pendamping: rekap CSV internal untuk rekonsiliasi finance (bukan untuk diunggah).

**Struktur XML (penyederhanaan best practice — wajib dicocokkan ke template XSD resmi terbaru saat implementasi):**

```xml
<?xml version="1.0" encoding="UTF-8"?>
<TaxInvoiceBulk>
  <TIN>0123456789123456</TIN>
  <TaxInvoice>
    <KD_JENIS_TRANSAKSI>01</KD_JENIS_TRANSAKSI>
    <FG_PENGGANTI>0</FG_PENGGANTI>
    <NOMOR_FAKTUR></NOMOR_FAKTUR>
    <MASA_PAJAK>1</MASA_PAJAK>
    <TAHUN_PAJAK>2026</TAHUN_PAJAK>
    <TANGGAL_FAKTUR>15/01/2026</TANGGAL_FAKTUR>
    <NPWP_PEMBELI>0987654321098765</NPWP_PEMBELI>
    <NAMA_PEMBELI>APOTEK SEHAT DEMO</NAMA_PEMBELI>
    <ALAMAT_PEMBELI>Jl. Demo No. 1, Jakarta</ALAMAT_PEMBELI>
    <JUMLAH_DPP>1000000</JUMLAH_DPP>
    <JUMLAH_PPN>110000</JUMLAH_PPN>
    <JUMLAH_PPNBM>0</JUMLAH_PPNBM>
    <ID_KETERANGAN_TAMBAHAN></ID_KETERANGAN_TAMBAHAN>
    <FG_UANG_MUKA>0</FG_UANG_MUKA>
    <REFERENSI>INV/JKT/2026/01/0001</REFERENSI>
    <DetailTransaksi>
      <NAMA>Paracetamol 500 mg tablet</NAMA>
      <HARGA_SATUAN>10000</HARGA_SATUAN>
      <JUMLAH_BARANG>100</JUMLAH_BARANG>
      <HARGA_TOTAL>1000000</HARGA_TOTAL>
      <DISKON>0</DISKON>
      <DPP>1000000</DPP>
      <PPN>110000</PPN>
      <TARIF_PPNBM>0</TARIF_PPNBM>
      <PPNBM>0</PPNBM>
    </DetailTransaksi>
  </TaxInvoice>
</TaxInvoiceBulk>
```

**Struktur rekap internal CSV (untuk rekonsiliasi finance, BUKAN berkas unggah DJP):**

Satu baris per detail faktur dengan kolom: `invoice_number, invoice_date, tax_period, customer_npwp, customer_name, product_code, product_name, unit_price, quantity, line_total, line_taxable_base (DPP), line_vat (PPN), invoice_taxable_base, invoice_vat`. Sebagai referensi historis, format warisan e-Faktur Desktop memakai 16 field header `FK` + 9 field detail `OF` per faktur (bentuk PER-24/PJ/2019); bentuk itu dipertahankan hanya sebagai referensi pemetaan bila DJP/aplikasi pendamping masih memerlukannya, dan tidak boleh dianggap sebagai format unggah Coretax.

### 17.4 Sumber Riset (diakses & dibaca pada sesi perencanaan ini)

- Kementerian Kesehatan — laman layanan Informasi Farmasi dan Alat Kesehatan (menyebut SIPNAP & e-Report PBF sebagai aplikasi Ditjen Kefarmasian dan Alat Kesehatan): https://kemkes.go.id/eng/layanan/pharmaceuticals-and-medical-devices-information
- Aplikasi SIPNAP Kemenkes: https://sipnap.kemkes.go.id/
- Direktorat Jenderal Pajak — Template XML dan Converter Excel ke XML Coretax (pernyataan resmi perubahan format impor CSV → XML beserta template faktur keluaran): https://www.pajak.go.id/en/get-to-know-coretax/annual-tax-return/xml-template
- Ringkasan teknis Coretax untuk pengembang ERP (NPWP 16 digit, nomor faktur 17 digit otomatis menurut PER-11/PJ/2025, impor XML): https://www.matthewswong.com/en/blog/coretax-djp-tax-integration-indonesia-developer/
- Referensi struktur warisan e-Faktur CSV `FK`/`OF` (16 + 9 field, bentuk PER-24/PJ/2019) pada dokumentasi crate `backbone-l10n`: https://docs.rs/backbone-l10n/latest/backbone_l10n/

---

*Dokumen ini adalah plan yang disetujui untuk dieksekusi per slice. Perubahan scope, urutan fase, atau keputusan Bagian 5 dicatat sebagai revisi dokumen ini sebelum kode terkait diubah.*
