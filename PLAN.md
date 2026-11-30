# PLAN — Sistem ERP Pedagang Besar Farmasi (PBF) Distributor

> Backend/API saja. Stack: Rust + PostgreSQL. Status: **Baseline Revisi Final (Pasca-Review Putaran 2) — Seluruh temuan P0-1..P0-6 dan P1 telah ditutup. S0.1–S0.3 selesai; S0.3.1 security hardening selesai menunggu review; S0.4 dst mengikuti gerbang Bagian 15.4.**
> Dokumen ini adalah sumber kebenaran perencanaan. Implementasi mengikuti urutan slice di dokumen ini.
> Prinsip pembuktian: sistem tidak hanya mencatat transaksi; setiap transaksi harus dapat dibuktikan dilakukan oleh pihak berwenang, berdasarkan dokumen yang benar, terhadap produk dan batch yang memang boleh didistribusikan.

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
- [15. Risks, Assumptions, Keputusan Terkunci & Gerbang Sebelum Coding](#15-risks-assumptions-keputusan-terkunci--gerbang-sebelum-coding)
- [16. Glosarium](#16-glosarium)
- [17. Lampiran — Contoh Format Export Best Practice](#17-lampiran--contoh-format-export-best-practice)

---

## 1. Goal

Membangun backend/API ERP untuk perusahaan PBF distributor yang mampu menjalankan seluruh rantai distribusi farmasi secara patuh regulasi: pengadaan dari principal/supplier, penerimaan dan QC, penyimpanan per batch & tanggal kedaluwarsa, penjualan ke fasilitas kefarmasian, pengiriman, penagihan, sampai pencatatan akuntansi, penggajian, dan pelaporan manajemen.

Sistem melayani satu perusahaan dengan banyak cabang dan gudang, dipakai oleh peran yang berbeda (apoteker penanggung jawab, gudang, sales, finance, HR, pimpinan) dengan hak akses dan scope data yang terpisah.

## 2. Success Criteria

Kriteria berikut harus terpenuhi agar pekerjaan dinyatakan selesai per fase rilisnya:

1. Alur ujung-ke-ujung berjalan lewat API per batas rilisnya (lihat Bagian 3.3): Rilis 1 = master produk & cakupan usaha (`business_activities`) → purchase order ( atau *opening inventory* saat cutover) → penerimaan & QC (`quarantine → released`) → stok batch/ED per lokasi → surat pesanan customer (dengan alokasi kuantitas per item) → sales order (validasi kepatuhan & kontrol plafon kredit) → picking/packing → surat jalan (revalidasi kepatuhan saat *dispatch* → `in_transit` → `customer_received`) → tagihan komersial (*sales invoice*) → piutang operasional (*minimal operational AR*) & penerimaan pembayaran customer (*payment*). Akuntansi penuh (CoA, jurnal buku besar, *three-way matching* tagihan supplier/AP, laporan keuangan) dan faktur pajak Coretax adalah Rilis 2 (Fase 6).
2. Stok akurat secara matematis per gudang, lokasi penyimpanan, batch, dan ED dengan prinsip FEFO fisik ($\text{Available} = \text{ReleasedOnHand} - \text{Reserved} - \text{Picked} \ge 0$); stok tidak pernah negatif, stok `quarantine/rejected/expired` tidak bisa terjual, posisi `in_transit` ($\text{Dispatched} - \text{Received} - \text{Returned}$) terlacak penuh, dan saldo materialisasi selalu sama dengan agregasi ledger pada uji rekonsiliasi.
3. Produk narkotika, psikotropika, dan prekursor tercatat terpisah dengan surat pesanan khusus yang tervalidasi serta terkunci alokasi kuantitasnya per dokumen dan per item (Bagian 4.5) dan siap diexport untuk pelaporan bulanan.
4. Penjualan **dan pengiriman (*dispatch*)** terblokir bila izin customer/cabang/cakupan usaha tidak sesuai kategori produk, wilayah tidak sesuai, cabang tidak memiliki APJ sah pada tanggal transaksi maupun tanggal pengiriman, NIE kedaluwarsa, atau plafon kredit ($\text{UnpaidAR} + \text{BindingSO}$) terlampaui — termasuk pada dua transaksi yang berjalan bersamaan.
5. Setiap mutasi penting (stok, harga, approval, disposisi mutu, pembayaran, jurnal) tercatat di audit trail tahan manipulasi (pemisahan role DB + rantai hash `prev_hash`/`entry_hash` + arsip eksternal append-only): pelaku, waktu, nilai sebelum/sesudah, request ID, dan alasan.
6. Laporan distribusi, stok, penjualan, piutang, keuangan, dan kepatuhan CDOB (termasuk keluhan, penyimpangan, disposisi mutu, CAPA, inspeksi diri, kualifikasi transportasi, dan pelatihan) dapat diexport ke CSV/XLSX/PDF tanpa integrasi eksternal.
7. API terdokumentasi OpenAPI dan dapat diuji dari Swagger UI dengan peran yang berbeda-beda di lingkungan non-production; Swagger UI dibatasi/dinonaktifkan di production.

## 3. Scope & Non-Goals

### 3.1 In Scope (versi penuh, dikerjakan bertahap per roadmap)

- Identity & Access Management (IAM), RBAC, scope cabang/gudang, maker-checker, audit trail berantai hash.
- Master data: organisasi, cakupan kegiatan usaha (`business_activities`), izin fasilitas & APJ, produk farmasi & profil regulasi, partner (supplier & customer beserta entitas izin), referensi.
- Procurement: purchase requisition, purchase order, penerimaan, QC, retur pembelian, pemusnahan.
- Inventory/Warehouse: dokumen saldo awal (*opening inventory*), ledger stok, FEFO fisik, reservasi (`reserved`/`picked`), custody pengiriman (`in_transit`), transfer antar gudang, opname, cold-chain berkelanjutan (berbasis histori lokasi batch × waktu), recall.
- Sales & Distribution: surat pesanan customer (umum & khusus, dengan alokasi kuantitas per item), sales order, picking, packing, delivery order (dengan revalidasi izin saat *dispatch*), tagihan komersial (*sales invoice*), piutang operasional & pembayaran customer (*minimal operational AR*), retur penjualan.
- Produk khusus & kepatuhan: narkotika/psikotropika/prekursor, export laporan CDOB & produk khusus.
- Quality Management System (QMS/CDOB), dibagi menjadi **QMS Core** (Deviation, CAPA dasar, `quality_dispositions` terpisah dari penutupan CAPA, penguncian batch, pelatihan & kompetensi dasar, kualifikasi transporter/kendaraan/rute — dibangun lebih awal sebelum proses gudang/pengiriman yang membutuhkannya) dan **QMS Extended** (pengendalian dokumen/SOP lengkap, keluhan, produk diduga palsu, inspeksi diri, paket pelaporan CDOB — di Fase 5).
- CRM dasar: profil customer 360, kunjungan sales, target, komisi.
- Finance & Accounting: chart of accounts, jurnal otomatis, *three-way matching* (`supplier_invoices`), AP/AR lengkap, kas/bank, laporan keuangan, PPN & Coretax XML.
- HR & Payroll: karyawan, jabatan, payroll, PPh 21 & BPJS terkonfigurasi, slip gaji.
- Reporting & BI: dashboard agregat dan export laporan.

### 3.2 Non-Goals (tahap awal)

- Frontend/web UI dan aplikasi mobile — proyek ini backend/API saja.
- Integrasi real-time ke SIPNAP, e-Reporting Kemenkes, e-Faktur DJP, sistem accounting eksternal (Accurate/Jurnal/dll), e-Catalog LKPP, marketplace, dan jasa logistik. Semua kebutuhan tersebut dipenuhi lewat export file.
- Multi-tenant SaaS untuk banyak perusahaan PBF.
- Sistem absensi real-time (fingerprint/face recognition) — kehadiran dicatat manual/import untuk keperluan payroll.
- Point of Sales (POS) ritel — PBF menjual ke fasilitas, bukan ke konsumen akhir.

### 3.3 Urutan Rilis yang Direkomendasikan

Meskipun scope akhirnya ERP penuh, rilis pertama yang dipakai operasional adalah distribusi + QMS/kepatuhan + piutang operasional (Fase 0–5 pada roadmap). Accounting buku besar & pajak (Fase 6), HR/payroll (Fase 7), dan BI lanjutan (Fase 8) menyusul tanpa perombakan arsitektur. Mengubah urutan ini adalah keputusan pemilik produk dan harus dicatat sebagai revisi dokumen ini.

**Batas Rilis 1 (mengikat, menyelesaikan konsistensi kontrol plafon kredit & pemisahan dokumen keuangan):** konsep berikut wajib dipisahkan sejak skema dirancang — dilarang membuat satu tabel faktur yang menangani semuanya. Agar kontrol plafon kredit pada `S4.1` ($\text{CreditExposure} = \text{UnpaidAR} + \text{BindingSO} \le \text{CreditLimit}$) bekerja di atas data nyata sejak hari pertama, **Minimal Operational AR** disertakan dalam Rilis 1:

| Konsep | Arti | Rilis |
|---|---|---|
| *Sales Invoice* (`sales_invoices`) | Tagihan komersial kepada customer dari DO yang diterima (`customer_received`) | **Rilis 1 (S4.3)** |
| *Minimal Operational AR* (`opening_ar_balances`, `accounts_receivable`, `payments`, `payment_allocations`) | Saldo awal piutang cutover, pencatatan piutang otomatis dari *sales invoice*, penerimaan pembayaran customer, dan alokasi pelunasan parsial/penuh untuk perhitungan eksposur kredit nyata | **Rilis 1 (S4.3)** |
| *Tax Invoice* (`tax_invoices`) | Dokumen perpajakan; nomor 17 digit dari Coretax setelah unggah XML berhasil | **Rilis 2 (S6.3)** |
| *Supplier Invoice & Three-Way Matching* (`supplier_invoices`, `accounts_payable`) | Pencocokan 3 arah (PO ↔ Goods Receipt/QC ↔ Tagihan Supplier) dan hutang dagang | **Rilis 2 (S6.2)** |
| *Journal Entry & General Ledger* (`chart_of_accounts`, `journal_entries`, `journal_lines`) | Pencatatan akuntansi double-entry dari peristiwa bisnis & laporan keuangan | **Rilis 2 (Fase 6)** |

**Pemisahan FEFO fisik vs Costing finansial (D21):**
- **FEFO (*First Expired, First Out*)** adalah aturan operasional gudang untuk memilih batch fisik mana yang dialokasikan dan dikeluarkan lebih dulu berdasarkan `expiry_date` terdekat.
- **Metode penilaian persediaan (*costing* — Moving Average atau FIFO)** adalah aturan finansial/akuntansi untuk menghitung nilai persediaan dan Harga Pokok Penjualan (HPP/COGS), yang tidak boleh dicampuradukkan dengan urutan ED fisik FEFO. Metode costing finansial **wajib diputuskan dan dicatat pada D21 (Bagian 5) sebelum migration inventory bernilai dan sebelum Fase 6 dimulai**.

---

## 4. Konteks Domain & Regulasi PBF

Bagian ini merangkum aturan bisnis farmasi yang wajib menjadi invariant sistem. Bila regulasi berubah, invariant diperbarui di sini terlebih dahulu sebelum kode diubah.

**Regulasi adalah aturan berversi, bukan asumsi permanen.** Setiap aturan bisnis yang berasal dari regulasi wajib dicatat di matriks regulasi (Bagian 4.7) dengan sumber primer, nomor, tanggal efektif, ruang lingkup pencabutan bila ada, dan slice yang terdampak. Format export pemerintah (e-Report PBF/SIPNAP, Coretax DJP) tidak stabil: contoh di Bagian 17 adalah pemetaan internal, bukan kontrak format, dan wajib diverifikasi ulang ke template resmi yang berlaku tepat sebelum slice export diimplementasikan (Q8).

### 4.1 Profil Perusahaan, Cakupan Kegiatan Usaha & Fasilitas

Konsep berikut wajib dipisahkan; mencampurnya adalah cacat desain master data:

- **Legal entity (`companies`):** badan hukum perusahaan.
- **Cakupan kegiatan usaha (`business_activities`):** satu badan hukum atau cabang tidak boleh diasumsikan otomatis boleh menyalurkan semua jenis komoditas hanya karena memiliki satu izin PBF. Regulasi (termasuk Permenkes 11/2025 dan PerBPOM 16/2026) membedakan secara tegas antara **PBF**, **PBF Cabang**, dan **PBF Bahan Obat**, serta memisahkan perizinan penyaluran obat dari alat kesehatan (PAK/cabang PAK), PKRT, kosmetik, obat bahan alam, dan suplemen. Entitas `business_activities` menghubungkan `companies`, `branches`, jenis kegiatan usaha (`PBF_OBAT`, `PBF_CABANG_OBAT`, `PBF_BAHAN_OBAT`, `DISTRIBUTOR_ALKES`, `DISTRIBUTOR_PKRT`, `DISTRIBUTOR_KOSMETIK`, `DISTRIBUTOR_OBA_SUPLEMEN`), kategori produk yang diizinkan, serta izin dan sertifikat yang wajib aktif untuk kegiatan tersebut.
- **PBF Cabang / fasilitas operasional berizin (`branches`):** unit operasional yang menjalankan satu atau lebih `business_activities` berdasarkan izin fasilitas dan sertifikat yang relevan. Satu cabang dapat memiliki beberapa gudang; cakupan izin tidak otomatis sama dengan gudang.
- **Gudang & lokasi penyimpanan fisik (`warehouses`, `storage_locations`):** zona ambient, cold 2–8°C, beku, terkunci/narkotika, area penerimaan/karantina, area reject/retur, rak/bin. Lokasi fisik tidak menggantikan izin.
- **Izin & sertifikat (`facility_licenses`, `cdob_certificates`):** izin usaha (termasuk izin PBF/PBF Cabang/PAK dan izin khusus narkotika) serta sertifikat CDOB disimpan sebagai entitas tersendiri yang terhubung ke `business_activities`, dengan nomor, penerbit, cakupan kategori produk, wilayah penyaluran, `effective_from`, dan `expiry_date`. Masa berlaku dimonitor; izin/sertifikat kedaluwarsa memblokir pengadaan dan penyaluran dalam cakupan `business_activities` tersebut.
- **APJ (`apj_assignments`):** apoteker penanggung jawab (atau penanggung jawab teknis sesuai `business_activities`) per cabang/fasilitas dan cakupan kegiatan. Riwayat penugasan disimpan dengan `effective_from` dan `effective_to`, termasuk penugasan sementara sesuai ketentuan yang berlaku. **Distribusi diblokir baik saat persetujuan SO maupun saat penyerahan pengiriman (*DO dispatch*) bila cabang tidak mempunyai APJ yang sah pada tanggal tersebut.** Identitas APJ yang sah tercatat sebagai snapshot pada dokumen SO dan DO.
- Perusahaan beroperasi mengikuti CDOB: manajemen mutu, organisasi & personel, dokumentasi, penerimaan, penyimpanan, pengiriman/transportasi, retur, keluhan, produk diduga palsu, recall, pemusnahan, kegiatan alih daya, dan inspeksi diri semuanya terdokumentasi dan tertelusur (lihat modul QMS Core & QMS Extended, Bagian 7.7).

### 4.2 Produk

- Jenis produk: obat, bahan obat, alat kesehatan (alkes), perbekalan kesehatan rumah tangga (PKRT), kosmetik, obat bahan alam, suplemen/makanan kesehatan. Setiap kategori memiliki `product_regulatory_profiles` yang mendefinisikan: jenis `business_activities` cabang yang wajib dimiliki untuk mengadakan/menyalurkan kategori tersebut, persyaratan izin edar (NIE), golongan, jenis fasilitas penerima yang diizinkan, kebutuhan surat pesanan, dan standar penyimpanan/distribusi (mis. CDOB). Validasi produk membaca profil ini dan mencocokkannya dengan `business_activities` cabang; dilarang menumpuk validasi dalam satu fungsi `validate_product()` generik tanpa profil.
- Setiap produk yang mensyaratkan izin edar memiliki Nomor Izin Edar (NIE) beserta masa berlakunya; produk dengan NIE kedaluwarsa tidak boleh dijual maupun dikirim (*dispatch*).
- Golongan obat: bebas, bebas terbatas, keras, narkotika, psikotropika, dan prekursor farmasi. Golongan menentukan siapa boleh membeli dan surat pesanan apa yang wajib menyertai.
- Atribut wajib produk: nama dagang & generik, kekuatan/konsentrasi, bentuk sediaan, kemasan & satuan bertingkat (mis. box → strip → tablet) dengan faktor konversi, principal/pabrik, suhu simpan (ruang / 2–8°C / beku), flag cold-chain, harga, dan status PPN.
- Satuan: setiap produk memiliki satuan dasar (base UOM); seluruh kuantitas ledger disimpan dalam satuan dasar. Presisi kuantitas per produk (`quantity_precision`) dan aturan pembulatan konversi (`rounding_mode`) didefinisikan pada master produk (Bagian 8.1).

### 4.3 Model Matematis Stok, Batch, Cold-Chain & Kedaluwarsa

- **Entitas Batch (`product_batches`):** stok selalu terikat pada entitas `product_batches` (produk, `batch_no`, manufacturer/pabrik, tanggal produksi bila tersedia, `expiry_date` / ED, dan NIE). Tidak ada konsep stok produk tanpa batch.
- **Saldo Awal (*Opening Inventory*):** pemasukan stok awal saat go-live/cutover wajib menggunakan dokumen resmi `opening_inventory_documents(+items)` per cabang, gudang, lokasi penyimpanan, `product_batches`, dan harga pokok awal, dengan verifikasi APJ dan approval maker-checker yang memposting mutasi `OPENING_BALANCE` ke `stock_ledger`. Dilarang melakukan `INSERT` manual ke `stock_balances`.
- **FEFO Fisik:** pengeluaran stok memakai FEFO (*First Expired, First Out*): batch dengan ED terdekat yang berstatus `released` dialokasikan lebih dulu. Override FEFO hanya oleh peran berwenang dengan alasan tertulis dan teraudit.
- **Pemisahan Empat Dimensi Stok Secara Matematis (P0-2 — wajib ditegakkan sebelum migration inventory):**
  Karena satu batch di lokasi yang sama (mis. 100 tablet) dapat berada dalam beberapa kondisi alokasi secara bersamaan (mis. 50 belum dialokasikan, 30 *reserved*, 20 *picked*), maka *physical on-hand*, *allocation*, dan *in-transit custody* **dilarang** digabung menjadi satu kolom enum status tunggal, melainkan dipisahkan ke dalam struktur data dan rumus berikut:
  1. **Physical On-Hand Inventory (`stock_balances`):** menyimpan kuantitas fisik yang benar-benar masih berada di dalam gudang (`on_hand_qty`) dengan kunci unik:
     `(warehouse_id, storage_location_id, product_id, batch_id, quality_status)`
     di mana `quality_status` $\in \{\text{quarantine}, \text{released}, \text{rejected}, \text{damaged}, \text{recalled}, \text{expired}\}$. Hanya baris dengan `quality_status = 'released'` yang membentuk $\text{ReleasedOnHand}$.
  2. **Allocation (`stock_reservations`):** menyimpan rincian alokasi stok untuk baris Sales Order terhadap kunci fisik `(warehouse_id, storage_location_id, product_id, batch_id)` dengan kolom kuantitas terpisah `reserved_qty` (terikat saat SO approved) dan `picked_qty` (terikat saat picking dikonfirmasi, sebelum DO *dispatched*).
  3. **Custody / In-Transit (`shipment_items`):** menyimpan kuantitas barang yang sudah keluar dari saldo fisik gudang karena diserahkan ke ekspedisi (DO *dispatch* atau transfer antar gudang) dengan kolom `dispatched_qty`, `customer_received_qty` (atau `transfer_received_qty`), dan `delivery_returned_qty`.
     - Saat DO di-*dispatch* ke ekspedisi, `stock_ledger` mengurangi $\text{ReleasedOnHand}$ di `stock_balances`, melepas `picked_qty` di `stock_reservations`, dan menambah `dispatched_qty` pada `shipment_items`.
     - `customer_received` adalah **catatan penyelesaian distribusi pada DO / `shipment_items`** (sebagai dasar penerbitan `sales_invoices` dan pelacakan recall ke customer), **bukan** stok gudang yang masih on-hand atau dapat dijual kembali.
  4. **Rumus & Invariant Matematis Eksplisit (per `warehouse_id + storage_location_id + product_id + batch_id`):**
     $$\text{AvailableToPromise (ATP)} = \text{ReleasedOnHand} - \sum \text{Reserved} - \sum \text{Picked}$$
     $$\text{ReleasedOnHand} \ge 0, \quad \text{Reserved} \ge 0, \quad \text{Picked} \ge 0, \quad \sum \text{Reserved} + \sum \text{Picked} \le \text{ReleasedOnHand}$$
     $$\text{InTransit} = \text{Dispatched} - \text{CustomerReceived} - \text{DeliveryReturned} \ge 0$$
- **QC penerimaan adalah gerbang stok:** barang dari `goods_receipts` masuk ke lokasi penerimaan dengan `quality_status = 'quarantine'`; hanya hasil `qc_inspections` oleh APJ yang memindahkannya menjadi `released` (sekaligus pindah ke lokasi simpan), `rejected`, atau tetap `quarantine` untuk investigasi.
- **Pemisahan `quality_dispositions` dari penutupan CAPA:** keputusan disposisi mutu atas batch yang dikarantina (`quality_dispositions`: pelepasan kembali ke `released`, penolakan ke `rejected`, atau lanjut ke pemusnahan oleh APJ dengan justifikasi risiko) adalah entitas keputusan tersendiri yang merujuk ke `deviations`/`qc_inspections`, terpisah dari penyelesaian jangka panjang `capa_records`.
- **Cold-Chain Berbasis Histori Lokasi × Waktu & Fail-Safe Sensor:**
  - Setiap perpindahan lokasi batch membentuk riwayat penempatan bertimestamp (`batch_location_history`: `batch_id`, `warehouse_id`, `storage_location_id`, `entered_at`, `exited_at`), dan setiap sensor suhu (`temperature_sensors`) terikat pada `storage_location_id` atau kontainer pengiriman.
  - Saat terjadi penyimpangan suhu `temperature_excursions(storage_location_id, start_at, end_at)`, sistem **secara otomatis** mencari seluruh batch yang memiliki irisan waktu di lokasi tersebut ($\text{entered\_at} \le \text{end\_at} \land (\text{exited\_at IS NULL} \lor \text{exited\_at} \ge \text{start\_at})$), memindahkan `quality_status` batch terdampak ke `quarantine`, dan menautkannya ke catatan `deviations` untuk dinilai APJ lewat `quality_dispositions` — tidak bergantung pada pemilihan batch manual oleh petugas.
  - **Fail-safe sensor & kalibrasi:** seluruh waktu pembacaan disinkronkan dalam UTC; bila sensor offline/kehilangan heartbeat melebihi ambang, terjadi gap data, atau `equipment_calibrations` alat/lokasi/kendaraan sudah kedaluwarsa, sistem menerbitkan alert prioritas tinggi, memblokir alokasi/pengiriman baru dari lokasi/kendaraan tersebut, dan mewajibkan prosedur pencatatan suhu manual darurat teraudit (`is_manual_fallback = true` + alasan + verifikasi APJ).
- Produk mendekati ED masuk daftar peringatan (ambang baku 6/3/1 bulan). Produk lewat ED otomatis berstatus `expired` dan hanya dapat diproses untuk pemusnahan.

### 4.4 Customer (Penerima Distribusi) & Pemasok

- Penerima adalah fasilitas kefarmasian/kesehatan: apotek, rumah sakit, klinik, puskesmas, toko obat berizin, PBF lain, dan fasilitas lain yang diizinkan menurut `product_regulatory_profiles` (Bagian 4.2).
- Data wajib customer: jenis fasilitas, alamat, wilayah penyaluran, nama APJ/penanggung jawab & nomor SIPA/STRTTK, termin pembayaran, plafon kredit, dan entitas izin `customer_licenses` (jenis izin, kategori produk yang dicakup, nomor, penerbit, `effective_from`, `expiry_date` — bukan boolean `has_special_license`).
- **Validasi kepatuhan dua gerbang (SO Approval & DO Dispatch — P0-4):**
  1. **Gerbang 1 — Saat SO Approval:** sistem memvalidasi kesesuaian `business_activities` & izin cabang, APJ cabang aktif, `customer_licenses` aktif per item terhadap `product_regulatory_profiles`, wilayah penyaluran, NIE produk, dan ketersediaan kuota surat pesanan pada tanggal persetujuan SO, lalu menyimpan **`so_compliance_snapshot`**.
  2. **Gerbang 2 — Saat DO Dispatch (penyerahan barang ke ekspedisi / distribusi fisik):** sistem **memvalidasi ulang** seluruh syarat kepatuhan di atas ditambah kualifikasi kendaraan/rute (`route_qualifications`) dan status `released` batch pada **tanggal aktual dispatch**, lalu menyimpan **`dispatch_compliance_snapshot`**. Apabila izin customer, izin cabang, penugasan APJ, atau NIE produk kedaluwarsa di antara tanggal SO approval dan tanggal DO dispatch, maka **dispatch otomatis diblokir**.
  3. **Gerbang 3 — Saat Konfirmasi Penerimaan Customer:** sistem mencatat waktu terima, identitas penerima, lampiran bukti terima, dan kuantitas aktual (`customer_received_qty`).
  *(Catatan regulasi: penetapan peristiwa hukum yang diakui sebagai tanggal penyaluran dalam pelaporan — apakah tanggal DO dispatch atau tanggal serah-terima — dikonfigurasi konsisten dan wajib dikonfirmasi bersama APJ sebelum S4.2/S5.2).*
- Pemasok divalidasi dengan cara yang sama: status kualifikasi pemasok dan `supplier_licenses` (jenis izin, cakupan kategori, masa berlaku) divalidasi saat penerbitan PO maupun saat penerimaan barang (`goods_receipts`).
- PBF tidak menjual langsung ke pasien/konsumen perorangan.

### 4.5 Rantai Dokumen Distribusi & Alokasi Surat Pesanan

- Pengadaan: Purchase Requisition → Purchase Order → Goods Receipt (masuk lokasi penerimaan, `quality_status = 'quarantine'`) → QC Inspection → `released`/`rejected`/tetap `quarantine` (+ Deviation/Disposisi Mutu). Pada Fase 6 dilengkapi `supplier_invoices` dengan *three-way matching* (PO ↔ Goods Receipt/QC ↔ Supplier Invoice).
- Penjualan (Rilis 1): surat pesanan customer (umum atau khusus) → Sales Order (alokasi kuota SP + kunci plafon kredit + reservasi FEFO `reserved` + `so_compliance_snapshot`) → Picking (`picked`) → Packing → DO Dispatch (revalidasi kepatuhan + `dispatch_compliance_snapshot` + pindah ke `shipment_items` `in_transit`) → konfirmasi penerimaan customer (`customer_received`) → Tagihan Komersial (`sales_invoices`) → Piutang Operasional (`accounts_receivable`) & Pembayaran (`payments` + `payment_allocations`). Pengiriman gagal masuk jalur `delivery_returns` dari `in_transit` ke `quarantine` gudang + QC, bukan penghapusan DO.
- **Surat pesanan & penguncian kuota per item (`customer_order_letters` + `customer_order_letter_items`):**
  - Surat pesanan adalah entitas dokumen mandiri (header + detail per produk/jumlah/satuan/kategori) dengan nomor, tanggal, penerbit, penerima, lampiran private, dan verifikasi APJ.
  - Setiap baris `customer_order_letter_items` menyimpan `ordered_qty`, `allocated_qty` (terikat oleh SO aktif), dan `fulfilled_qty` (terkirim pada DO). Saat SO dibuat/disetujui, baris `customer_order_letter_items` dikunci (`SELECT ... FOR UPDATE`) dalam transaksi yang sama dan divalidasi $\text{allocated\_qty} + \text{so\_item\_qty} \le \text{ordered\_qty}$, sehingga **dua SO yang berjalan bersamaan tidak pernah dapat memakai sisa kuantitas surat pesanan yang sama melebihi `ordered_qty`**.
  - Aturan surat pesanan khusus yang ditegakkan di level dokumen dan item: (a) surat pesanan `narcotic` hanya untuk tepat satu jenis narkotika; (b) surat pesanan `psychotropic` atau `precursor` dapat mencakup satu atau beberapa jenis dalam kategori masing-masing; (c) surat pesanan ketiga kategori tersebut harus terpisah satu sama lain dan dari pesanan barang lain.
  - Surat pesanan umum customer juga wajib tersimpan serta tertaut ke SO/DO sebagai bukti distribusi.
- Setiap jenis dokumen memiliki state machine sendiri (Bagian 9.3), nomor resmi, dan approval trail dengan aturan maker-checker (Bagian 6.4). Dokumen yang sudah terposting/`completed` bersifat immutable; koreksi hanya lewat dokumen reversal/retur yang merujuk dokumen asal.
- Penarikan kembali (recall) produk per batch melacak secara menyeluruh: saldo gudang (`stock_balances`), barang dalam perjalanan (`shipment_items` `in_transit`), dan barang yang sudah diterima customer (`shipment_items` `customer_received` per customer/DO).

### 4.6 Pelaporan Kepatuhan

- Laporan distribusi: per produk, batch, customer, dan periode (untuk kebutuhan Kemenkes/BPOM dan audit CDOB).
- Laporan produk khusus (narkotika/psikotropika/prekursor): bulanan, memuat penerimaan dan penyaluran, nomor dokumen, sumber dan tujuan, nomor batch, dan kedaluwarsa, serta stok awal/akhir per periode; batas penyampaian yang diatur adalah tanggal 10 bulan berikutnya (lihat matriks regulasi Bagian 4.7). Format export siap unggah/rekap e-Report PBF/SIPNAP mengikuti template resmi yang berlaku saat export dibuat, bukan contoh Bagian 17.
- Dokumentasi CDOB yang harus dapat dihasilkan: catatan penerimaan, penyimpanan (termasuk pemantauan suhu cold-chain & histori lokasi batch × waktu), pengiriman dan kualifikasi transportasi, retur, keluhan, produk diduga palsu, penyimpangan, disposisi mutu (`quality_dispositions`), CAPA, inspeksi diri, pelatihan personel, recall, dan berita acara pemusnahan.

### 4.7 Matriks Regulasi (berversi)

Matriks ini adalah satu-satunya rujukan normatif aktif. Baris yang dicabut penuh hanya dipertahankan sebagai riwayat, sedangkan regulasi yang dicabut sebagian dicatat batas berlakunya secara presisi.

| Aturan / sumber | Status | Cakupan yang mengikat sistem | Terdampak |
|---|---|---|---|
| Permenkes 5 Tahun 2023 tentang Narkotika, Psikotropika, dan Prekursor Farmasi | **Aktif**; mencabut Permenkes 3 Tahun 2015 | Pemisahan surat pesanan per kategori; narkotika satu jenis per surat pesanan; psikotropika/prekursor multi-jenis dalam kategori; pelaporan bulanan (penerimaan, penyaluran, nomor dokumen, sumber/tujuan, batch, ED) paling lambat tanggal 10 bulan berikutnya | S4.0, S5.1, S5.2 |
| Permenkes 3 Tahun 2015 | **Dicabut penuh** oleh Permenkes 5/2023 — riwayat saja | Tidak ada; dilarang sebagai rujukan normatif | — |
| Permenkes 11 Tahun 2025 (standar kegiatan usaha PBF) | **Aktif** | Tanggung jawab APJ (termasuk larangan distribusi tanpa APJ sah dan penugasan sementara), kewajiban sertifikat CDOB, perizinan khusus narkotika, kualifikasi pemasok & penerima yang diperbolehkan, batasan dan wilayah penyaluran, cakupan kegiatan usaha (`business_activities`) | S0.4, S1.1, S1.2, S4.1, S4.2 |
| PerBPOM 20 Tahun 2025 tentang Standar CDOB | **Aktif (berlaku untuk ketentuan yang tidak dicabut PerBPOM 16/2026)** | Mengatur standar teknis operasional CDOB (manajemen mutu, bangunan/peralatan, operasional penerimaan/penyimpanan/pengiriman, cold-chain, keluhan, obat diduga palsu, recall, retur, inspeksi diri). Hanya ketentuan mengenai penerapan standar CDOB yang dibuktikan dengan Sertifikat CDOB sebagaimana dimaksud Pasal 98 huruf c PerBPOM 16/2026 yang dicabut | S2.0b, S3.4, S5.0, S5.2 |
| PerBPOM 16 Tahun 2026 tentang Sertifikasi CPOB dan CDOB (berlaku 29 September 2026) | **Aktif**; Pasal 98 huruf c mencabut sebagian PerBPOM 20/2025 | Mengatur tata cara & penyelenggaraan **sertifikasi CPOB dan CDOB**, pembedaan entitas/kegiatan PBF, PBF Cabang, dan PBF Bahan Obat (serta pengecualian alkes dan kategori bahan obat tertentu dari definisi PBF), masa berlaku & ruang lingkup sertifikat CDOB per fasilitas/kegiatan usaha (`business_activities`) | S0.4, S1.1, S1.3, S5.0, S5.2 |
| Pengumuman penyesuaian format e-Report PBF (portal resmi, November 2026) | Format tidak stabil | Format pelaporan narkotika/psikotropika dapat berubah; pemetaan export terpusat dan wajib diverifikasi ulang sebelum S5.2 | S5.2 |
| Template & validasi Coretax DJP yang berlaku saat S6.3 dimulai | Format tidak stabil | Export XML e-Faktur mengikuti template/XSD DJP terbaru saat itu; contoh Bagian 17.3 bukan spesifikasi permanen | S6.3 |

Sebelum slice yang terdampak dimulai, penanggung jawab slice wajib memeriksa teks primer terbaru (JDIH Kemenkes/BPK, BPOM, DJP) dan mencatat tanggal pemeriksaan serta versi yang dipakai pada dokumen slice. Bila teks primer tidak dapat diakses, slice kepatuhan tidak dinyatakan siap.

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
| D14 | Pola arsitektur | Hexagonal/layered modular monolith: Handler → Application/Use Case → Domain; port (trait) didefinisikan di lapisan dalam, adapter infrastruktur (SQLx, file, job) mengimplementasikannya di luar (lihat Bagian 6.4). Domain tidak bergantung pada repository, SQLx, Axum, atau HTTP | Domain dapat diuji tanpa database; arah dependensi benar menurut Clean/Hexagonal Architecture | Arah `Domain → Repository` (domain bergantung pada implementasi repository); logika menyebar di handler/SQL ad-hoc |
| D15 | Alur Git | Hanya branch `main`; tanpa commit otomatis — review pengguna dulu, commit lokal hanya atas perintah eksplisit (Bagian 11.5) | Pengguna memegang kendali penuh atas riwayat commit; tidak ada perubahan yang terlanjur ter-commit sebelum direview | Commit otomatis per slice / branch fitur — riwayat terlanjur terbentuk sebelum review |
| D16 | Model matematis stok | Pemisahan fisik (`stock_balances` per lokasi & `quality_status`), alokasi (`stock_reservations` dengan `reserved_qty` & `picked_qty`), dan custody perjalanan (`shipment_items` dengan `dispatched_qty`, `customer_received_qty`, `delivery_returned_qty`) + entitas `product_batches` & rumus eksplisit $\text{ATP} = \text{ReleasedOnHand} - \text{Reserved} - \text{Picked}$ (Bagian 4.3) | Satu batch bisa memiliki qty unallocated, reserved, dan picked secara bersamaan; `customer_received` adalah riwayat distribusi selesai, bukan stok gudang | Satu enum status campuran; menaruh allocation/custody sebagai status tunggal seluruh saldo batch |
| D17 | Surat pesanan & kuota item | Entitas dokumen mandiri (umum & khusus) dengan detail item (`ordered_qty`, `allocated_qty`, `fulfilled_qty`) yang dikunci (`SELECT ... FOR UPDATE`) saat alokasi SO; validasi dokumen + item; revalidasi & snapshot izin di 2 gerbang (SO Approval & DO Dispatch) | Mencegah dua SO bersamaan memakai sisa kuota surat pesanan yang sama dan mencegah pengiriman barang ketika izin sudah kedaluwarsa setelah SO disetujui | `special_order_letter_id` tunggal di header `sales_orders`; validasi izin hanya saat SO dibuat tanpa revalidasi saat dispatch |
| D18 | Regulasi & cakupan usaha | Matriks regulasi berversi (Bagian 4.7: Permenkes 5/2023, Permenkes 11/2025, PerBPOM 20/2025 untuk standar teknis CDOB + PerBPOM 16/2026 untuk sertifikasi CDOB) + entitas `business_activities` per fasilitas/izin | Satu izin PBF tidak otomatis mencakup alkes/bahan obat/kosmetik; pencabutan PerBPOM 20/2025 oleh PerBPOM 16/2026 bersifat sebagian (Pasal 98 huruf c) | Menganggap satu izin PBF mencakup semua komoditas; menganggap PerBPOM 20/2025 dicabut seluruhnya |
| D19 | Idempotensi | `Idempotency-Key` **wajib** untuk posting stok, alokasi surat pesanan, pembayaran, approval, dan penerbitan faktur/tagihan; record menyimpan key, user, operasi, hash payload, status, dan hasil; key sama dengan payload berbeda ditolak (`409`) | Retry jaringan pada operasi kritis tidak boleh menggandakan stok/kuota SP/pembayaran/faktur | Idempotency-Key opsional untuk semua dokumen |
| D20 | Pemecahan QMS Core vs QMS Extended | **QMS Core** (`S2.0b`: Deviation, CAPA dasar, `quality_dispositions` terpisah dari penutupan CAPA, penguncian batch, pelatihan dasar, kualifikasi transportasi/rute) dibangun di Fase 2 sebelum proses gudang/pengiriman yang membutuhkannya; **QMS Extended** (`S5.0`: Document Control lengkap, Complaint, Suspected Falsified, Self Inspection) di Fase 5 | Menghilangkan siklus dependensi `S3.4/S4.2 ↔ S5.0` dan memisahkan keputusan pelepasan batch APJ dari penutupan CAPA jangka panjang | Menumpuk seluruh QMS di Fase 5 setelah Inventory & Sales selesai |
| D21 | FEFO fisik vs Costing finansial | **FEFO** selalu dipakai untuk pemilihan batch fisik yang keluar gudang; **metode costing finansial (Moving Average atau FIFO)** dipakai terpisah untuk nilai persediaan & HPP dan **wajib dikunci sebelum migration inventory bernilai & sebelum Fase 6** | Urutan kedaluwarsa fisik (FEFO) tidak sama dengan lapisan biaya akuntansi (FIFO/Moving Average) | Menganggap FEFO otomatis sama dengan FIFO akuntansi; memutuskan costing setelah Fase 6 berjalan |
| D22 | Minimal Operational AR di Rilis 1 | Menyertakan `opening_ar_balances`, `accounts_receivable` (dari `sales_invoices`), `payments`, dan `payment_allocations` di Rilis 1 (`S4.3`), sedangkan CoA, `journal_entries`, `supplier_invoices` (*three-way matching*), AP, dan `tax_invoices` Coretax tetap di Rilis 2 (Fase 6) | Kontrol plafon kredit otomatis di `S4.1` ($\text{UnpaidAR} + \text{BindingSO} \le \text{CreditLimit}$) membutuhkan saldo piutang dan pelunasan nyata sejak Rilis 1 | Menunda AR & pembayaran ke Rilis 2 tetapi menjanjikan blokir plafon kredit otomatis di Rilis 1 |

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
│  │ Inventory │ Compliance │ Quality (QMS)  │ │
│  ├───────────┴────────────┼─────────┬──────┤ │
│  │  CRM │ Reporting/BI    │ Finance │  HR  │ │
│  ├──────┴─────────────────┴─────────┴──────┤ │
│  │  System (job queue, private file, idemp)│ │
│  └─────────────────────────────────────────┘ │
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
│   │   ├── quality/            # QMS: dokumen/SOP, deviation & CAPA, keluhan, produk diduga palsu, inspeksi diri, pelatihan, kualifikasi transportasi
│   │   ├── crm/                # customer 360, kunjungan, target, komisi
│   │   ├── finance/            # CoA, jurnal, AP/AR, kas/bank, laporan keuangan
│   │   ├── hr/                 # karyawan, jabatan, payroll
│   │   ├── reporting/          # dashboard & export laporan
│   │   └── system/             # file upload, job queue, notifikasi internal
│   └── shared/                 # pagination, validasi, penomoran dokumen, export helper
└── tests/                      # integration tests per modul
```

### 6.3 Aliran Data Kunci

1. **Stok masuk & saldo awal:** Goods Receipt (atau `opening_inventory_documents` saat cutover) → entri ledger masuk ke lokasi penerimaan dengan `quality_status = 'quarantine'` per `product_batches` → `qc_inspections` / `quality_dispositions` oleh APJ menentukan `released` (pindah ke lokasi penyimpanan, menambah $\text{ReleasedOnHand}$), `rejected`, atau tetap `quarantine`. Tidak ada jalur penerimaan yang langsung menghasilkan stok layak.
2. **Stok keluar & revalidasi dispatch:** Surat pesanan customer (`customer_order_letter_items` dikunci kuotanya) → SO disetujui (`so_compliance_snapshot` + kunci plafon kredit + reservasi FEFO menambah `reserved_qty` di `stock_reservations`, sehingga $\text{ATP} = \text{ReleasedOnHand} - \text{Reserved} - \text{Picked}$ berkurang) → picking (`reserved_qty → picked_qty`) → packing → **DO Dispatch** (revalidasi izin customer/cabang/APJ/NIE/kualifikasi rute pada tanggal kirim + `dispatch_compliance_snapshot` → mengurangi $\text{ReleasedOnHand}$ di `stock_balances`, melepas `picked_qty`, dan menambah `dispatched_qty` di `shipment_items` sebagai `in_transit`) → konfirmasi customer (menambah `customer_received_qty` di `shipment_items`). Kegagalan pengiriman masuk jalur `delivery_returns` (menambah `delivery_returned_qty` di `shipment_items` dan memposting stok kembali ke lokasi `quarantine` gudang + QC).
3. **Keuangan (Rilis 1 vs Rilis 2):**
   - **Rilis 1 (Minimal Operational AR):** *Sales invoice* terbit dari DO yang `customer_received` → otomatis membentuk piutang di `accounts_receivable` (ditambah `opening_ar_balances` untuk piutang cutover); pembayaran customer dicatat di `payments` + `payment_allocations` sehingga menurunkan $\text{UnpaidAR}$ untuk kontrol plafon kredit `S4.1`.
   - **Rilis 2 (Fase 6 Full Accounting & Tax):** setiap peristiwa di atas memposting `journal_entries` (nilai HPP/persediaan mengikuti metode costing finansial D21 yang terpisah dari FEFO fisik); pengadaan dicocokkan lewat *three-way matching* (`supplier_invoices` ↔ PO ↔ GR/QC) ke `accounts_payable`; faktur pajak dikelola di `tax_invoices` dan diexport ke XML Coretax.
4. **Kepatuhan, QMS & cold-chain:** Setiap perpindahan batch memperbarui `stock_ledger` dan `batch_location_history`. Penyimpangan suhu (`temperature_excursions`) secara otomatis meng-query `batch_location_history` pada lokasi & interval waktu paparan, mengunci seluruh batch terdampak ke `quarantine`, dan membuka `deviations`. Pelepasan/penolakan batch diputuskan APJ melalui `quality_dispositions` (terpisah dari penutupan `capa_records`).

### 6.4 Prinsip Arsitektur & Software Engineering Best Practice

Arsitektur wajib mengikuti best practice berikut. Pelanggaran terhadap prinsip ini adalah alasan penolakan review, bukan preferensi gaya.

**A. Layered architecture per modul (wajib, tanpa pengecualian)**

Setiap modul mengikuti lapisan yang sama dengan arah dependensi **ke dalam** (Clean/Hexagonal Architecture). Domain adalah pusat dan tidak bergantung pada implementasi apa pun di luarnya:

```text
HTTP Handler (Axum)          → validasi transport, auth context, mapping request/response
        │  bergantung pada
Application / Use Case       → orkestrasi, batas transaksi, koordinasi antar modul
        │  bergantung pada
Domain                       → entitas, value object, aturan bisnis murni, invariant (tanpa I/O)
        ▲  port (trait) didefinisikan di sini / di application
        │  diimplementasikan oleh
Infrastructure Adapter       → repository SQLx, file storage, job queue, exporter (detail teknis)
```

- Handler tidak mengandung logika bisnis dan tidak menulis SQL.
- Domain tidak bergantung pada Axum, sqlx, HTTP, database, maupun repository; aturan FEFO, validasi izin, dan jurnal balance hidup di domain dan dapat di-unit-test tanpa database.
- Port/interface (trait repository, storage, clock, dsb.) didefinisikan pada lapisan dalam; adapter SQLx adalah implementasinya, bukan tempat domain bergantung. Repository tidak mengandung keputusan bisnis.
- Application service mengatur transaksi dan koordinasi lintas modul, serta menerapkan otorisasi, kontrol konkurensi, dan idempotensi.
- Dependensi antar modul hanya melalui application service modul tujuan (public interface modul), tidak pernah query langsung ke tabel modul lain.
- Tidak perlu memaksakan seluruh taksonomi DDD; yang mengikat adalah arah dependensi di atas dan kesederhanaan modular monolith.

**B. Prinsip desain**

- **Separation of concerns & single responsibility:** satu modul/fungsi bertanggung jawab atas satu konsep; DTO transport (`CreateProductRequest`) terpisah dari entitas domain (`Product`) dan dari model database.
- **SOLID secara pragmatis:** terutama single responsibility, dependency inversion (service bergantung pada abstraksi repository/trait bila memudahkan test), dan interface segregation pada trait repository.
- **Explicit over implicit:** tidak ada magic global state; semua dependensi dilewatkan lewat `AppState`/constructor; konfigurasi hanya dari environment.
- **Fail fast & error terstruktur:** validasi di batas sistem (handler), invariant ditegakkan di service + constraint database; error memakai tipe terpusat (`AppError`) dan tidak pernah `panic!`/`unwrap()` pada jalur request.
- **Immutability bila memungkinkan:** dokumen `completed` dan ledger tidak dimutasi; koreksi selalu dokumen/entri baru.

**C. Transaksi, konsistensi & konkurensi**

- Satu use case = satu transaksi database; seluruh validasi dan perubahan dalam use case itu (termasuk lintas modul) berjalan dalam transaksi yang sama. Tidak ada validasi baca-di-luar-transaksi lalu tulis-di-dalam.
- Agregat yang wajib dilindungi dari balapan, beserta mekanismenya (dipilih konsisten per agregat dan didokumentasikan di kode):
  - *Saldo fisik & reservasi stok* per kunci `(warehouse_id, storage_location_id, product_id, batch_id)`: lock baris `stock_balances` (`SELECT ... FOR UPDATE`) saat menghitung dan memutakhirkan $\text{ATP} = \text{ReleasedOnHand} - \text{Reserved} - \text{Picked}$ di `stock_reservations` maupun saat posting ledger. Dua SO bersamaan tidak boleh mereservasi melebihi $\text{ReleasedOnHand}$ (dibuktikan Bagian 14.3).
  - *Kuota item surat pesanan customer (`customer_order_letter_items`):* lock baris item surat pesanan (`SELECT ... FOR UPDATE`) saat mengikat `allocated_qty` ke SO dan menegakkan $\text{allocated\_qty} \le \text{ordered\_qty}$. Dua SO bersamaan tidak boleh memakai sisa kuota surat pesanan yang sama melebihi jumlah yang dipesan.
  - *Kontrol kredit customer:* lock baris kontrol kredit customer (`SELECT ... FOR UPDATE`); eksposur dihitung secara deterministik dari $\text{UnpaidAR}$ (saldo belum lunas pada `accounts_receivable` + `opening_ar_balances` dikurangi `payment_allocations`) ditambah $\text{BindingSO}$ (SO yang sudah approved/reserved namun belum menjadi invoice) di dalam transaksi persetujuan SO. Dua SO bersamaan tidak boleh bersama-sama melewati plafon kredit.
  - *Posting jurnal:* lock periode/buku terkait dan penomoran dalam transaksi yang sama.
- `Idempotency-Key` **wajib** pada operasi kritis: posting stok, alokasi surat pesanan/persetujuan SO, pembayaran, approval, dan penerbitan faktur/tagihan (D19). Server menyimpan key, identitas pengguna, jenis operasi, hash payload, status, dan hasil operasi. Pengulangan key + payload yang sama mengembalikan hasil pertama tanpa transaksi baru; key yang sama dengan payload berbeda ditolak (`409`). Untuk operasi non-kritis, key tetap diterima dan diperlakukan sama bila diberikan.
- Penomoran dokumen (Q2) harus aman konkurensi: alokasi nomor di dalam transaksi dengan lock pada `document_sequences` per cabang/periode atau constraint unik + retry terbatas; batas digit format ditentukan per jenis dokumen dan aturan nomor batal/rusak dicatat (nomor batal tidak dipakai ulang tanpa jejak). Keunikan nomor ditegakkan constraint database, bukan hanya aplikasi.

**D. Keamanan by design**

- Semua input divalidasi (tipe, panjang, rentang); query selalu parameterized lewat `sqlx` (tidak ada string concatenation SQL).
- Otorisasi diperiksa di service, bukan hanya di handler/middleware; scope cabang/gudang diterapkan pada setiap query data bisnis.
- Secret tidak pernah di kode/log; password Argon2id; token tidak ditulis ke log.
- Refresh token disimpan sebagai hash, dirotasi setiap pemakaian, dengan deteksi reuse (token lama yang dipakai ulang mencabut seluruh keluarga token) dan pencabutan eksplisit saat logout/perubahan peran.
- MFA wajib untuk peran berisiko tinggi: Super Admin, APJ, dan Finance. Akun privileged tanpa MFA tidak dapat melakukan approval/posting.
- **Maker-checker & segregation of duties:** pembuat dokumen tidak boleh menyetujui dokumennya sendiri untuk PO, dokumen *opening inventory*, SO produk khusus, adjustment stok, disposisi mutu/pemusnahan, jurnal, dan payroll. Matriks persetujuan per jenis dokumen (peran maker, peran checker, ambang nilai bila ada) didefinisikan di konfigurasi peran dan ditegakkan di service.
- Swagger UI dan OpenAPI publik dibatasi atau dinonaktifkan di production (hanya health yang publik); di non-production tetap memerlukan auth sesuai peran.
- Upload: validasi tipe dari konten (bukan hanya ekstensi), batas ukuran, malware scanning, penyimpanan private (bukan URL publik langsung), dan akses file lewat endpoint berotorisasi scope.
- **Audit trail tahan manipulasi (termasuk terhadap perubahan langsung di database):**
  1. Pemisahan role database: role runtime aplikasi hanya memiliki privilege `SELECT, INSERT` (tanpa `UPDATE, DELETE, TRUNCATE, ALTER`) pada `audit_logs` dan `stock_ledger`; akses DDL/migrasi menggunakan role migrator terpisah.
  2. Rantai hash kriptografis (*tamper-evident hash chain*): setiap baris `audit_logs` menyimpan `sequence_no`, `prev_hash`, dan `entry_hash = SHA256(prev_hash || payload_canonical)` beserta `request_id`, actor, alasan, dan nilai sebelum/sesudah, sehingga modifikasi atau penghapusan baris oleh administrator database sekalipun akan merusak verifikasi rantai hash.
  3. Pengarsipan eksternal append-only: job periodik mengekspor batch `audit_logs` dan *checkpoint hash*-nya ke penyimpanan arsip eksternal yang bersifat WORM / *object lock* (immutable archive).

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
- **Entitas:** `users`, `roles`, `permissions`, `user_roles`, `user_scopes` (cabang/gudang), `user_mfa`, `refresh_tokens`, `approval_matrices`, `audit_logs`, `audit_checkpoints`.
- **Perilaku:**
  - Login dengan username/email + password (Argon2id), menerbitkan access token (umur pendek) + refresh token yang disimpan sebagai hash, dirotasi setiap pemakaian, dilengkapi deteksi reuse (pemakaian ulang token lama mencabut seluruh keluarga token) dan pencabutan eksplisit saat logout atau perubahan peran.
  - MFA wajib untuk peran berisiko tinggi (Super Admin, APJ, Finance); akun privileged tanpa MFA aktif tidak dapat melakukan approval atau posting.
  - CRUD user & role; assignment peran dan scope cabang/gudang per user; konfigurasi matriks maker-checker & segregation of duties (`approval_matrices`) per jenis dokumen.
  - Middleware & service layer menolak request tanpa token valid (`401`) dan tanpa izin/scope (`403`).
  - Audit log tahan manipulasi tingkat lanjut: pemisahan role DB (role aplikasi hanya `SELECT, INSERT`), rantai hash kriptografis (`sequence_no`, `prev_hash`, `entry_hash`), serta ekspor periodik `audit_checkpoints` ke arsip eksternal append-only/WORM. Mencatat login, perubahan master, approval, mutasi stok, disposisi mutu, override, dan perubahan harga beserta `request_id`, actor, alasan, dan nilai sebelum/sesudah.
- **Validasi kunci:** password minimal 8 karakter; user nonaktif tidak dapat login; pembuat dokumen tidak dapat menyetujui dokumennya sendiri (maker-checker); user tidak dapat melihat atau memodifikasi data cabang/gudang di luar scopenya di seluruh endpoint; verifikasi rantai hash `audit_logs` mendeteksi perubahan/penghapusan baris secara langsung di database.

### 7.2 Master Data

- **Aktor:** Admin Master, APJ.
- **Entitas:** `companies` (legal entity), `branches` (fasilitas operasional berizin), `business_activities` (cakupan kegiatan usaha per fasilitas), `facility_licenses`, `cdob_certificates`, `apj_assignments`, `warehouses`, `storage_locations`, `product_categories`, `product_regulatory_profiles`, `products`, `product_units`, `product_prices`, `principals`, `suppliers`, `supplier_licenses`, `customers`, `customer_licenses`, `regions`, `tax_types`.
- **Perilaku:**
  - Organisasi, kegiatan usaha & perizinan fasilitas: pemisahan tegas antara `companies` (badan hukum), `branches` (fasilitas cabang), `business_activities` (jenis kegiatan usaha yang diizinkan pada cabang tersebut: mis. `PBF_OBAT`, `PBF_CABANG_OBAT`, `PBF_BAHAN_OBAT`, `DISTRIBUTOR_ALKES`, `DISTRIBUTOR_PKRT`, `DISTRIBUTOR_KOSMETIK`, `DISTRIBUTOR_OBA_SUPLEMEN` sesuai PerBPOM 16/2026 & Permenkes 11/2025), `warehouses` (gudang fisik), dan `storage_locations` (zona ambient, cold 2–8°C, beku, narkotika/terkunci, area penerimaan/karantina, rak/bin). Satu izin PBF tidak pernah dianggap otomatis mencakup seluruh kategori produk di luar `business_activities`-nya.
  - Izin & sertifikat cabang: `facility_licenses` dan `cdob_certificates` terhubung ke `business_activities`, menyimpan nomor, penerbit, cakupan kategori produk, wilayah distribusi, `effective_from`, dan `expiry_date`. Sistem memonitor masa berlaku dan memblokir pengadaan maupun distribusi dalam cakupan `business_activities` yang izin/sertifikatnya kedaluwarsa.
  - Penugasan APJ: `apj_assignments` per cabang dan `business_activities` dengan nomor STRA/SIPA, `effective_from`, `effective_to`, dan status penugasan (tetap/sementara). Distribusi otomatis terblokir baik saat persetujuan SO maupun saat penyerahan pengiriman (*DO dispatch*) bila cabang tidak memiliki APJ sah pada tanggal tersebut.
  - Produk & profil regulasi: setiap kategori (obat, bahan obat, alkes, PKRT, kosmetik, obat bahan alam, suplemen/makanan kesehatan) diatur oleh `product_regulatory_profiles` (jenis `business_activities` yang disyaratkan, persyaratan NIE, golongan, cakupan penerima yang diizinkan, syarat surat pesanan, standar penyimpanan/distribusi) — bukan satu fungsi `validate_product()` generik. Produk mencatat satuan dasar (base UOM), presisi kuantitas (`quantity_precision`), aturan pembulatan konversi (`rounding_mode`), satuan bertingkat, harga beli/jual bertingkat, NIE + masa berlaku, golongan, suhu simpan, dan stok minimum.
  - Supplier/principal: data perusahaan, kualifikasi pemasok (status kualifikasi, tanggal evaluasi, dokumen kualifikasi), dan `supplier_licenses` (izin, cakupan kategori, masa berlaku).
  - Customer: jenis fasilitas, alamat & wilayah penyaluran, APJ customer + SIPA, termin, plafon kredit, serta `customer_licenses` (entitas izin per jenis izin, cakupan kategori produk, nomor, penerbit, `effective_from`, `expiry_date` — menggantikan flag boolean `has_special_license`).
  - Semua master memiliki status aktif/nonaktif (soft delete); master nonaktif tidak dapat dipakai di dokumen baru.
- **Validasi kunci:** NIE, `business_activities`, izin cabang, sertifikat CDOB, penugasan APJ, kualifikasi/izin pemasok, atau izin customer yang kedaluwarsa/tidak mencakup kategori produk memblokir transaksi terkait (baik pada SO approval maupun DO dispatch); wilayah penyaluran divalidasi terhadap cakupan izin; konversi satuan harus konsisten terhadap base UOM (faktor > 0).

### 7.3 Procurement (Pengadaan)

- **Aktor:** Purchasing, APJ, Kepala Gudang, Finance (melihat harga & *three-way matching*).
- **Entitas:** `purchase_requisitions`, `purchase_orders`, `goods_receipts`, `qc_inspections`, `purchase_returns`, `destruction_records` (pemusnahan) beserta tabel detail masing-masing (dan `supplier_invoices` pada Fase 6).
- **Perilaku:**
  - PR dibuat manual atau dari usulan stok minimum; PO diterbitkan ke supplier terkualifikasi setelah validasi `business_activities` cabang & `supplier_licenses`, serta approval maker-checker (termasuk persetujuan APJ sesuai kategori produk).
  - Penerimaan (`goods_receipts`) memvalidasi ulang keaktifan izin pemasok & cabang pada tanggal terima, mendukung penerimaan sebagian (partial receipt) terhadap PO, dan membuat/merujuk entitas `product_batches` (produk, `batch_no`, manufacturer, tanggal produksi, ED, NIE). Barang yang diterima **wajib** masuk ke `storage_location` area penerimaan dengan `quality_status = 'quarantine'` melalui entri `stock_ledger` dan memulai pencatatan `batch_location_history` — dilarang langsung masuk stok layak (`released`).
  - QC penerimaan (`qc_inspections`) oleh APJ/apoteker adalah satu-satunya gerbang keluar dari karantina penerimaan: lolos → memindahkan `quality_status` ke `released` dan lokasi ke area penyimpanan sesuai suhu simpan; ditolak → `rejected` untuk retur ke supplier/pemusnahan; meragukan → tetap `quarantine` dan membuka catatan `deviations` di QMS Core untuk diputuskan lewat `quality_dispositions`.
  - Retur pembelian dari stok `quarantine`/`rejected`; pemusnahan produk `expired`/`damaged`/`rejected` dengan berita acara resmi (nomor, saksi, metode, lampiran, otorisasi APJ).
- **Validasi kunci:** PO & Goods Receipt ditolak bila supplier tidak terkualifikasi atau izinnya/izin cabang tidak mencakup kategori produk; qty diterima kumulatif tidak melebihi qty PO (toleransi terkonfigurasi); penerimaan ED < 6 bulan ditolak tanpa override teraudit APJ (Q4).

### 7.4 Inventory / Warehouse & Cold-Chain

- **Aktor:** Kepala Gudang, Petugas Gudang, APJ.
- **Entitas:** `product_batches`, `opening_inventory_documents(+items)`, `stock_ledger`, `stock_balances`, `stock_reservations`, `shipment_items`, `batch_location_history`, `stock_transfers(+items)`, `stock_opnames(+items)`, `temperature_sensors`, `temperature_readings`, `equipment_calibrations`, `temperature_mappings`, `temperature_excursions(+batches)`, `recall_records(+items)`.
- **Perilaku:**
  - **Saldo Awal (*Opening Inventory*):** pemasukan stok awal go-live/cutover menggunakan `opening_inventory_documents(+items)` per gudang, lokasi, `product_batches`, dan harga pokok awal, dengan verifikasi QC/APJ & maker-checker untuk memposting mutasi ke `stock_ledger`.
  - **Model matematis 4 dimensi stok (P0-2):**
    1. *Physical On-Hand (`stock_balances`):* menyimpan `on_hand_qty` fisik di gudang per kunci unik `(warehouse_id, storage_location_id, product_id, batch_id, quality_status)` dengan `quality_status` $\in \{\text{quarantine}, \text{released}, \text{rejected}, \text{damaged}, \text{recalled}, \text{expired}\}$.
    2. *Allocation (`stock_reservations`):* menyimpan `reserved_qty` dan `picked_qty` per baris SO terhadap `(warehouse_id, storage_location_id, product_id, batch_id)`. Satu batch fisik dapat memiliki porsi belum dialokasikan, *reserved*, dan *picked* secara bersamaan.
    3. *Custody / In-Transit (`shipment_items`):* melacak barang yang sudah diserahkan ke ekspedisi pada DO atau transfer antar gudang (`dispatched_qty`, `customer_received_qty`, `delivery_returned_qty`). `customer_received_qty` adalah catatan distribusi selesai (untuk tagihan & traceability recall), bukan stok gudang yang bisa dijual.
    4. *Rumus eksplisit:* $\text{ATP} = \text{ReleasedOnHand} - \sum \text{Reserved} - \sum \text{Picked} \ge 0$, $\sum \text{Reserved} + \sum \text{Picked} \le \text{ReleasedOnHand}$, dan $\text{InTransit} = \text{Dispatched} - \text{CustomerReceived} - \text{DeliveryReturned} \ge 0$.
  - `stock_ledger` append-only mencatat lokasi asal, lokasi tujuan, perubahan `quality_status`, `source_document_type`, `source_document_id`, dan `source_line_id` untuk setiap mutasi (`OPENING_BALANCE`, `RECEIPT_QUARANTINE`, `QC_RELEASE`, `QC_REJECT`, `QUALITY_DISPOSITION`, `INTERNAL_PUTAWAY`, `DISPATCH_OUT`, `DELIVERY_FAILED_RETURN_QUARANTINE`, `TRANSFER_DISPATCH_OUT`, `TRANSFER_RECEIPT_QUARANTINE`, `OPNAME_ADJUSTMENT`, `SALES_RETURN_QUARANTINE`, `PURCHASE_RETURN_OUT`, `RECALL_QUARANTINE`, `DESTRUCTION`), serta memperbarui `batch_location_history(entered_at, exited_at)`.
  - Alokasi FEFO fisik otomatis memilih batch dengan `expiry_date` terdekat yang memiliki $\text{ATP} > 0$.
  - Transfer antar gudang memindahkan stok dari lokasi asal ke `shipment_items` (`in_transit`) → diterima di lokasi karantina gudang tujuan → QC tujuan; selisih kuantitas/kondisi otomatis membuka `deviations` QMS Core.
  - Stock opname per gudang/lokasi/batch membekukan mutasi batch yang sedang diopname dan menghasilkan selisih yang butuh approval maker-checker sebelum adjustment ledger.
  - **Cold-chain berbasis histori lokasi × waktu & fail-safe:**
    - Pembacaan data logger (`temperature_readings`) terikat pada `temperature_sensors` di lokasi/kendaraan dengan timestamp UTC tersinkronisasi.
    - Saat terjadi `temperature_excursions(storage_location_id, start_at, end_at)`, sistem meng-query `batch_location_history` untuk menemukan secara otomatis seluruh batch yang berada di lokasi tersebut selama interval `[start_at, end_at]`, memindahkan `quality_status` batch terdampak ke `quarantine`, dan membuka `deviations` QMS Core. Pelepasan kembali atau penolakan batch diputuskan oleh APJ melalui `quality_dispositions` (terpisah dari penutupan `capa_records`).
    - **Fail-safe sensor:** bila sensor offline/kehilangan heartbeat, terjadi data gap, atau `equipment_calibrations` telah kedaluwarsa, sistem menerbitkan alert kritis, memblokir alokasi/pengiriman baru dari lokasi/kendaraan tersebut, dan mewajibkan pencatatan suhu manual darurat teraudit (`is_manual_fallback = true`).
  - Recall: penandaan batch `recalled` → pelacakan otomatis seluruh posisi batch di `stock_balances` gudang, `shipment_items` yang sedang `in_transit`, dan `shipment_items` yang sudah `customer_received` per customer/DO → rekonsiliasi penarikan kembali.
- **Validasi kunci:** $\text{ReleasedOnHand} \ge 0$, $\text{Reserved} + \text{Picked} \le \text{ReleasedOnHand}$, $\text{InTransit} \ge 0$; agregasi `stock_ledger` harus selalu identik dengan `stock_balances` dan posisi `shipment_items` (uji rekonsiliasi otomatis Bagian 14.4).

### 7.5 Sales & Distribution (termasuk Minimal Operational AR Rilis 1)

- **Aktor:** Sales/Admin Penjualan, APJ, Gudang, Ekspedisi, Finance Operasional.
- **Entitas:** `customer_order_letters` + `customer_order_letter_items` (umum & khusus), `sales_orders` + `sales_order_items` + `sales_order_source_letters`, `picking_lists`, `packings`, `delivery_orders`, `shipment_items`, `delivery_returns`, `sales_invoices`, `opening_ar_balances`, `accounts_receivable`, `payments`, `payment_allocations`, `sales_returns` beserta detail.
- **Perilaku:**
  - **Surat pesanan customer & kunci kuota per item (`customer_order_letters`, `customer_order_letter_items`):** entitas dokumen sumber mandiri (kategori: `general`, `narcotic`, `psychotropic`, `precursor`) dengan header (nomor surat customer, tanggal, customer penerbit, cabang penerima, APJ penandatangan, lampiran private, status verifikasi APJ) dan detail item (`product_id`, `ordered_qty`, `allocated_qty`, `fulfilled_qty`, satuan, kategori). Saat SO mengalokasikan item surat pesanan, baris `customer_order_letter_items` dikunci (`SELECT ... FOR UPDATE`) dan divalidasi $\text{allocated\_qty} + \text{so\_qty} \le \text{ordered\_qty}$ agar dua SO bersamaan tidak pernah memakai kuota surat pesanan melebihi `ordered_qty`.
  - Validasi surat pesanan khusus di level dokumen dan item: (a) surat pesanan `narcotic` hanya boleh berisi tepat satu jenis produk narkotika; (b) surat pesanan `psychotropic` atau `precursor` hanya boleh berisi satu atau beberapa produk dalam kategori yang sama; (c) ketiga kategori khusus tidak boleh dicampur satu sama lain maupun dengan produk umum. Surat pesanan umum juga wajib tercatat dan tertaut ke SO/DO.
  - **Gerbang 1 — Persetujuan SO:** memvalidasi pada setiap item: customer aktif, `business_activities` & izin cabang aktif, cabang memiliki APJ aktif (`apj_assignments`), `customer_licenses` aktif dan mencakup kategori produk sesuai `product_regulatory_profiles` pada tanggal persetujuan, wilayah penyaluran sesuai, NIE produk aktif, kuota `customer_order_letter_items` cukup, serta kontrol plafon kredit konkurensi-aman ($\text{CreditExposure} = \text{UnpaidAR} + \text{BindingSO} \le \text{CreditLimit}$). Saat SO disetujui, sistem menyimpan **`so_compliance_snapshot`** (snapshot izin customer, izin cabang, dan APJ cabang) serta mereservasi stok FEFO (`reserved_qty` di `stock_reservations`).
  - Picking list mengubah `reserved_qty → picked_qty` di `stock_reservations`; petugas gudang mengonfirmasi lokasi, batch, dan qty aktual.
  - Packing mencatat koli dan memeriksa `route_qualifications` / `transport_vehicles` + masa berlaku kalibrasi bila cold-chain.
  - **Gerbang 2 — DO Dispatch (Revalidasi Kepatuhan Saat Pengiriman — P0-4):** mendukung pengiriman sebagian (partial delivery). Tepat saat barang diserahkan ke ekspedisi (*dispatch*), sistem **memvalidasi ulang** izin customer, izin cabang & sertifikat CDOB, penugasan APJ cabang, NIE produk, status `released` batch (tidak sedang terkena excursion/recall/expired), dan kualifikasi transportasi pada **tanggal aktual dispatch**, lalu menyimpan **`dispatch_compliance_snapshot`**. Bila ada izin/APJ/NIE yang kedaluwarsa setelah SO disetujui, *dispatch* otomatis ditolak! Bila lolos, stok dikurangi dari `stock_balances`, `picked_qty` dilepas, dan posisi dicatat di `shipment_items` sebagai `in_transit`.
  - **Gerbang 3 — Konfirmasi Penerimaan Customer & Gagal Kirim:** saat customer menerima barang, `customer_received_qty` pada `shipment_items` diperbarui beserta bukti terima. Bila pengiriman gagal/ditolak, barang wajib diproses lewat `delivery_returns` yang mengurangi `in_transit` dan memposting stok kembali ke lokasi `quarantine` gudang untuk QC — penghapusan DO yang sudah *dispatched* dilarang.
  - **Tagihan Komersial & Minimal Operational AR (Rilis 1 — P0-3):** `sales_invoices` diterbitkan dari `customer_received_qty` pada DO dan secara otomatis mencatat piutang pada `accounts_receivable` (ditambah `opening_ar_balances` untuk saldo piutang awal cutover). Penerimaan pembayaran customer dicatat pada `payments` dan dialokasikan lewat `payment_allocations`, sehingga menurunkan $\text{UnpaidAR}$ secara akurat. (`tax_invoices` Coretax dan `journal_entries` buku besar tetap di Rilis 2 / Fase 6).
  - Retur penjualan dari customer masuk lokasi karantina (`quarantine`) → QC/disposisi APJ menentukan kembali ke `released` atau `rejected`/musnah.
- **Validasi kunci:** SO **maupun DO Dispatch** ditolak bila `business_activities`/izin cabang, APJ cabang, izin customer, atau NIE produk tidak sah/kedaluwarsa pada tanggal aksi tersebut; kuota `customer_order_letter_items` dan plafon kredit tidak dapat dilampaui oleh transaksi konkuren; `sales_invoices` tidak dapat diterbitkan dari kuantitas yang masih `in_transit`.

### 7.6 Produk Khusus & Kepatuhan (Compliance)

- **Aktor:** APJ (penanggung jawab utama), Admin Kepatuhan.
- **Entitas:** `controlled_stock_books` (buku stok khusus), `regulatory_rules` (matriks aturan berversi), `compliance_exports` (jejak export).
- **Perilaku:**
  - Stok narkotika/psikotropika/prekursor disimpan di `storage_locations` terkunci dan setiap mutasinya tercatat di buku stok khusus dengan rujukan surat pesanan khusus, nomor dokumen sumber, sumber/tujuan, `batch_id`, ED, serta snapshot izin & APJ.
  - Export laporan bulanan produk khusus (penerimaan, penyaluran, nomor dokumen, sumber/tujuan, nomor batch, ED, stok awal/akhir) dengan pengingat batas pelaporan tanggal 10 bulan berikutnya (Permenkes 5/2023). Pemetaan export membaca template e-Report PBF/SIPNAP yang terverifikasi.
  - Export laporan distribusi umum per produk/batch/customer/periode dan paket dokumen CDOB/QMS (mengacu pada standar teknis PerBPOM 20/2025 dan sertifikasi PerBPOM 16/2026: penerimaan, penyimpanan & cold-chain lokasi×waktu, kualifikasi transportasi, retur, keluhan, produk diduga palsu, penyimpangan, disposisi mutu, CAPA, inspeksi diri, pelatihan, recall, pemusnahan).
  - Setiap export tercatat (siapa, kapan, versi aturan/template, parameter filter, hash file) untuk audit.
- **Validasi kunci:** hanya APJ yang dapat memverifikasi surat pesanan khusus dan menyetujui transaksi/pengiriman produk khusus; jejak export bersifat append-only.

### 7.7 Quality Management System (QMS / CDOB — QMS Core & QMS Extended)

Untuk menghilangkan siklus dependensi antara QMS, Inventory, dan Sales (P0-1), modul `quality` dibangun dalam dua tahap berurutan:

- **Aktor:** APJ, Quality Assurance / Kepatuhan, Kepala Gudang, Pimpinan.
- **Entitas QMS Core (dibangun di Fase 2 `S2.0b`, sebelum QC penerimaan, cold-chain, dan DO dispatch):**
  `deviations(+batches)`, `quality_dispositions`, `capa_records`, `training_programs`, `training_records`, `employee_competencies`, `transporters`, `transport_vehicles`, `route_qualifications`.
- **Entitas QMS Extended (dibangun di Fase 5 `S5.0`):**
  `qms_documents`, `qms_document_versions`, `product_complaints`, `suspected_falsified_products`, `self_inspections`, `self_inspection_findings`.
- **Perilaku QMS Core (`S2.0b`):**
  - **Deviation & Penguncian Batch Otomatis:** pencatatan penyimpangan operasional (anomali QC penerimaan, excursion suhu cold-chain, selisih transit) yang secara otomatis mengunci `product_batches` terdampak ke `quality_status = 'quarantine'`.
  - **Pemisahan `quality_dispositions` dari `capa_records` (P1):** keputusan pelepasan/penolakan batch (`quality_dispositions`: `release_to_stock`, `reject_for_return`, `send_to_destruction` oleh APJ dengan kajian risiko tertulis) dipisahkan dari penyelesaian `capa_records` (analisis akar masalah, tindakan korektif & pencegahan jangka panjang, verifikasi efektivitas). Dengan demikian, APJ dapat menetapkan disposisi mutu atas suatu batch (mis. menolak batch untuk dimusnahkan, atau melepas batch berdasarkan data stabilitas) tanpa harus menunggu proyek CAPA jangka panjang selesai, namun setiap disposisi wajib merujuk kajian penyimpangannya.
  - **Training & Competency Dasar:** pencatatan pelatihan CDOB/cold-chain/produk khusus dan status kompetensi personel (`employee_competencies`) untuk APJ, petugas gudang, dan ekspedisi (tanpa menunggu Fase 7 HR/Payroll).
  - **Transport Qualification:** kualifikasi transporter/ekspedisi, kendaraan (`transport_vehicles`), kontainer pendingin, dan rute pengiriman (`route_qualifications`) yang divalidasi oleh DO packing/dispatch pada `S4.2`.
- **Perilaku QMS Extended (`S5.0`):**
  - **Kebijakan Mutu & Document Control:** pengelolaan SOP, instruksi kerja, dan formulir berversi (`draft → approved → effective → superseded/obsolete`), tanggal efektif, dan distribusi dokumen per cabang.
  - **Complaint Management:** pencatatan keluhan mutu/kemasan/distribusi/efek samping dari customer, investigasi terhubung ke batch/DO, dan eskalasi ke deviation/CAPA/recall.
  - **Suspected Falsified Product:** isolasi/karantina segera pada batch diduga palsu/ilegal, pembekuan distribusi, investigasi, dan dokumentasi pelaporan ke BPOM/pemegang NIE.
  - **Self Inspection (Inspeksi Diri):** jadwal inspeksi diri berkala per cabang/gudang terhadap daftar periksa CDOB, pencatatan temuan (`self_inspection_findings`), dan penautan ke CAPA.
- **Validasi kunci:** batch yang terhubung ke deviation terbuka atau produk diduga palsu tidak dapat berpindah dari `quarantine` ke `released` tanpa `quality_dispositions` yang disetujui APJ; pengiriman cold-chain menolak kendaraan/transporter/rute yang belum terkualifikasi di `route_qualifications` atau yang kalibrasinya kedaluwarsa.

### 7.8 CRM

- **Aktor:** Sales, Sales Supervisor, Marketing.
- **Entitas:** `customer_visits`, `sales_targets`, `commission_rules`, `commission_calculations`.
- **Perilaku:** profil customer 360 (entitas izin & masa berlaku, eksposur kredit & piutang dari Minimal Operational AR, riwayat surat pesanan/SO/retur/keluhan/kunjungan), pencatatan kunjungan & hasilnya, target per sales/cabang/periode, perhitungan komisi dari invoice yang pembayarannya sudah lunas.
- **Validasi kunci:** komisi hanya dihitung dari `sales_invoices` yang berstatus `paid` berdasarkan `payment_allocations`; kunjungan tercatat pada customer dalam wilayah sales terkait.

### 7.9 Finance & Accounting

- **Aktor:** Finance, Accounting, Pimpinan (laporan).
- **Entitas:**
  - *Sudah hadir sejak Rilis 1 (`S4.3` — Minimal Operational AR):* `opening_ar_balances`, `accounts_receivable`, `payments`, `payment_allocations`.
  - *Ditambahkan pada Rilis 2 (Fase 6 — Full Accounting & Tax):* `chart_of_accounts`, `accounting_periods`, `journal_entries` + `journal_lines`, `supplier_invoices(+items)` (*three-way matching*), `accounts_payable`, `tax_invoices(+items)`, `cash_bank_accounts`, `cash_bank_transactions`, `tax_periods`.
- **Perilaku:**
  - Pemisahan tegas entitas keuangan (Bagian 3.3): `sales_invoices` (tagihan komersial), `accounts_receivable` & `payments` (piutang operasional & pelunasan sejak Rilis 1), `supplier_invoices` & `accounts_payable` (tagihan pemasok & hutang dagang Rilis 2), `tax_invoices` (faktur pajak dengan nomor 17 digit dari Coretax setelah unggah), dan `journal_entries` (pencatatan buku besar Rilis 2).
  - **Three-Way Matching Pengadaan (Fase 6 — P1):** tagihan pemasok (`supplier_invoices`) wajib dicocokkan tiga arah terhadap `purchase_orders` (harga & qty pesanan) dan `goods_receipts`/`qc_inspections` (qty aktual diterima & status mutu) sebelum diakui sebagai `accounts_payable` yang siap dibayar; selisih di luar toleransi memerlukan approval khusus.
  - **FEFO Fisik vs Costing Finansial (D21):** pengeluaran barang fisik di gudang selalu mengikuti FEFO (`expiry_date`), sedangkan nilai persediaan dan HPP (COGS) pada buku besar dihitung terpisah menggunakan metode costing finansial yang dikunci pada D21 (**Moving Average** atau **FIFO**) sebelum migration inventory bernilai dan sebelum Fase 6 dimulai.
  - Jurnal otomatis dari peristiwa bisnis: saldo awal, penerimaan barang & tagihan supplier, tagihan penjualan & HPP, retur, pembayaran AP/AR, pemusnahan, adjustment stok opname, payroll.
  - AP/AR dengan umur piutang/hutang (aging), alokasi pembayaran parsial (`payment_allocations`), dan status `open/partial/paid/overdue`.
  - Kas/bank: mutasi masuk/keluar terhubung ke pembayaran; rekonsiliasi manual terhadap rekening koran.
  - Laporan: buku besar, neraca saldo, neraca, laba rugi, arus kas; rekap PPN masukan/keluaran per periode & export e-Faktur Coretax (XML, diverifikasi ke template/XSD DJP terbaru sebelum S6.3) + rekap internal (CSV) — lihat Bagian 17.
  - Periode akuntansi dapat ditutup (`closed`); jurnal tidak dapat diubah pada periode tertutup, koreksi hanya lewat jurnal balik (reversal).
- **Validasi kunci:** setiap jurnal balance (`SUM(debit) = SUM(credit)`); jurnal posted bersifat immutable (koreksi lewat reversal); pembayaran supplier diblokir bila *three-way matching* belum lolos; nomor bukti unik per periode.

### 7.10 HR & Payroll

- **Aktor:** HR, Finance (pembayaran gaji).
- **Entitas:** `employees`, `departments`, `positions`, `salary_components`, `tax_brackets`, `employee_salaries`, `attendances`, `payroll_periods`, `payroll_details`, `payslips`.
- **Perilaku:**
  - Data karyawan terhubung opsional ke `users` (karyawan yang memakai sistem), ke catatan kompetensi/pelatihan QMS Core (`employee_competencies`), dan ke cabang penempatan.
  - Komponen gaji terkonfigurasi: gaji pokok, tunjangan tetap/tidak tetap, potongan, BPJS Kesehatan & Ketenagakerjaan (iuran perusahaan/karyawan), PPh 21.
  - Payroll per periode: hitung dari komponen + kehadiran, hasilkan detail per karyawan, slip gaji PDF, dan jurnal payroll ke finance setelah disetujui dengan maker-checker.
  - Tarif PPh 21 & BPJS disimpan sebagai tabel konfigurasi berversi (efektif per tanggal), bukan konstanta kode.
- **Validasi kunci:** payroll periode yang sama tidak dapat diproses ganda; perubahan komponen tidak mengubah payroll yang sudah `paid`; total payroll pada jurnal sama dengan total detail payroll.

### 7.11 Reporting & BI

- **Aktor:** Pimpinan, APJ, Finance, Sales Supervisor.
- **Entitas:** tidak ada tabel transaksi baru; memakai view/agregasi + `report_exports` untuk jejak export besar.
- **Perilaku:** endpoint dashboard (penjualan per cabang/produk/customer, stok kritis & ED terdekat, piutang jatuh tempo & eksposur kredit, produk khusus, indikator QMS/deviation/disposisi/CAPA terbuka), laporan operasional yang dapat difilter & diexport, export besar dijalankan sebagai background job dengan file hasil private yang dapat diunduh sesuai scope.
- **Validasi kunci:** seluruh laporan menghormati scope cabang/gudang peminta; angka laporan stok sama dengan agregasi ledger pada titik waktu yang sama.

### 7.12 System

- **Perilaku:**
  - Upload lampiran dokumen (surat pesanan umum & khusus, sertifikat/izin, bukti kalibrasi, berita acara, bukti terima) dengan inspeksi tipe dari konten (magic bytes, bukan hanya ekstensi), batas ukuran, malware scanning, penyimpanan di private storage (bukan URL publik), dan pengunduhan lewat endpoint berotorisasi scope.
  - Antrean job PostgreSQL (`job_queue`) dengan mekanisme lease/visibility timeout, klaim pekerja via `SELECT ... FOR UPDATE SKIP LOCKED`, retry bertahap (exponential backoff), batas percobaan maksimum menuju status/antrean `dead_letter`, dan kunci idempotensi per job untuk alert ED/izin/kalibrasi kedaluwarsa, pemantauan heartbeat sensor suhu, pengarsipan `audit_checkpoints` eksternal, rekonsiliasi saldo, dan export besar.
  - Tabel `idempotency_records` untuk menegakkan idempotensi request mutasi kritis (key, user, operasi, hash payload, status, snapshot response).
  - Notifikasi internal sederhana (daftar tugas/alert per peran, tanpa email/SMS pada tahap awal).

---

## 8. Spesifikasi Data

### 8.1 Konvensi Skema

- Primary key `id UUID` (atau `BIGINT` identity untuk tabel ledger/reading/audit bervolume tinggi); setiap tabel bisnis memiliki `created_at`, `updated_at`, `created_by`, dan soft delete (`deleted_at`) untuk master.
- Uang disimpan sebagai `NUMERIC(19,4)` (tanpa floating point).
- Kuantitas disimpan dalam **satuan dasar (base UOM)** produk pada `NUMERIC(19,4)`, tetapi **presisi desimal yang diizinkan (`quantity_precision`, mis. `0` untuk tablet/botol utuh) dan aturan pembulatan konversi (`rounding_mode`) didefinisikan per produk pada master produk** dan divalidasi di domain sebelum masuk database.
- Tanggal ED disimpan sebagai `DATE` pada entitas `product_batches`.
- **Struktur tabel stok & alokasi (mengikuti model matematis Bagian 4.3):**
  - `stock_balances`: menyimpan kuantitas fisik di gudang (`on_hand_qty`) dengan kunci unik `(warehouse_id, storage_location_id, product_id, batch_id, quality_status)`.
  - `stock_reservations`: menyimpan `reserved_qty` dan `picked_qty` per baris SO terhadap `(warehouse_id, storage_location_id, product_id, batch_id)`.
  - `shipment_items`: menyimpan `dispatched_qty`, `customer_received_qty` (atau `transfer_received_qty`), dan `delivery_returned_qty` untuk barang yang sudah keluar dari saldo fisik gudang menuju ekspedisi.
  - `batch_location_history`: menyimpan `(batch_id, warehouse_id, storage_location_id, entered_at, exited_at)` untuk penelusuran otomatis batch yang terpapar excursion suhu cold-chain pada interval waktu tertentu.
- Penomoran dokumen (`document_sequences`) menggunakan penguncian baris transaksional + constraint `UNIQUE` pada nomor dokumen; nomor yang dibatalkan sebelum posting tetap tercatat berstatus void/cancelled dan tidak dipakai ulang tanpa jejak.
- Indeks wajib:
  - saldo fisik unik `stock_balances (warehouse_id, storage_location_id, product_id, batch_id, quality_status)`
  - reservasi `stock_reservations (warehouse_id, storage_location_id, product_id, batch_id, status)`
  - histori lokasi×waktu `batch_location_history (storage_location_id, entered_at, exited_at)` dan `(batch_id, entered_at)`
  - pencarian FEFO `product_batches (product_id, expiry_date, batch_no)`
  - ledger `stock_ledger (product_id, batch_id, created_at)` dan `(source_document_type, source_document_id)`
  - dokumen `(branch_id, status, created_at)`
  - izin, sertifikat & kalibrasi `(expiry_date, status)`
  - AR/AP `(customer_id/supplier_id, due_date, status)`.

### 8.2 Daftar Tabel Inti per Modul

| Modul | Tabel inti |
|---|---|
| IAM | `users`, `roles`, `permissions`, `user_roles`, `user_scopes`, `user_mfa`, `refresh_tokens`, `approval_matrices`, `audit_logs` (dengan `prev_hash`, `entry_hash`), `audit_checkpoints` |
| Master | `companies`, `branches`, `business_activities`, `facility_licenses`, `cdob_certificates`, `apj_assignments`, `warehouses`, `storage_locations`, `product_categories`, `product_regulatory_profiles`, `products`, `product_units`, `product_prices`, `principals`, `suppliers`, `supplier_licenses`, `customers`, `customer_licenses`, `regions`, `tax_types` |
| Procurement | `purchase_requisitions(+items)`, `purchase_orders(+items)`, `goods_receipts(+items)`, `qc_inspections(+items)`, `purchase_returns(+items)`, `destruction_records(+items)` |
| Inventory | `product_batches`, `opening_inventory_documents(+items)`, `stock_ledger`, `stock_balances`, `stock_reservations`, `shipment_items`, `batch_location_history`, `stock_transfers(+items)`, `stock_opnames(+items)`, `temperature_sensors`, `temperature_readings`, `equipment_calibrations`, `temperature_mappings`, `temperature_excursions(+batches)`, `recall_records(+items)` |
| Sales | `customer_order_letters(+items: ordered_qty, allocated_qty, fulfilled_qty)`, `sales_orders(+items, +source_letters, +so_compliance_snapshot)`, `picking_lists(+items)`, `packings`, `delivery_orders(+items, +dispatch_compliance_snapshot)`, `delivery_returns(+items)`, `sales_invoices(+items)`, `sales_returns(+items)` |
| Compliance | `regulatory_rules`, `controlled_stock_books`, `compliance_exports` |
| Quality (QMS Core — `S2.0b`) | `deviations(+batches)`, `quality_dispositions`, `capa_records`, `training_programs`, `training_records`, `employee_competencies`, `transporters`, `transport_vehicles`, `route_qualifications` |
| Quality (QMS Extended — `S5.0`) | `qms_documents`, `qms_document_versions`, `product_complaints`, `suspected_falsified_products`, `self_inspections`, `self_inspection_findings` |
| CRM | `customer_visits`, `sales_targets`, `commission_rules`, `commission_calculations` |
| Finance (Rilis 1 Minimal AR — `S4.3`) | `opening_ar_balances`, `accounts_receivable`, `payments`, `payment_allocations` |
| Finance (Rilis 2 Full Accounting & Tax — Fase 6) | `chart_of_accounts`, `accounting_periods`, `journal_entries`, `journal_lines`, `supplier_invoices(+items)`, `accounts_payable`, `tax_invoices(+items)`, `cash_bank_accounts`, `cash_bank_transactions`, `tax_periods` |
| HR | `employees`, `departments`, `positions`, `salary_components`, `tax_brackets`, `employee_salaries`, `attendances`, `payroll_periods`, `payroll_details`, `payslips` |
| System | `attachments`, `job_queue`, `idempotency_records`, `notifications`, `report_exports`, `document_sequences` |

### 8.3 Invariant Data (tidak boleh dilanggar kode)

1. **Rumus matematis saldo fisik, alokasi & in-transit (P0-2):**
   - Untuk setiap kunci `(warehouse_id, storage_location_id, product_id, batch_id, quality_status)`, `stock_balances.on_hand_qty >= 0`.
   - Untuk setiap `(warehouse_id, storage_location_id, product_id, batch_id)`, berlaku $\text{Reserved} \ge 0$, $\text{Picked} \ge 0$, $\sum \text{Reserved} + \sum \text{Picked} \le \text{ReleasedOnHand}$, dan $\text{ATP} = \text{ReleasedOnHand} - \sum \text{Reserved} - \sum \text{Picked} \ge 0$.
   - Untuk setiap baris `shipment_items`, berlaku $\text{InTransit} = \text{Dispatched} - \text{CustomerReceived} - \text{DeliveryReturned} \ge 0$.
   - Setiap perubahan `stock_balances` dan `shipment_items` wajib memiliki entri `stock_ledger` yang mencantumkan lokasi asal/tujuan, dokumen sumber, dan baris sumber dalam transaksi yang sama, serta memperbarui `batch_location_history`.
2. **Gerbang QC penerimaan & pemisahan disposisi mutu dari CAPA:** `goods_receipts` hanya boleh menghasilkan stok dengan `quality_status = 'quarantine'` di lokasi penerimaan. Hanya `qc_inspections` atau `quality_dispositions` yang disetujui APJ yang dapat memindahkan stok ke `quality_status = 'released'` atau `'rejected'`. Keputusan `quality_dispositions` atas batch terpisah dari penutupan `capa_records`.
3. **Alokasi kuota surat pesanan per item:** pada setiap `customer_order_letter_items`, berlaku $0 \le \text{fulfilled\_qty} \le \text{allocated\_qty} \le \text{ordered\_qty}$. Surat pesanan `narcotic` hanya berisi tepat 1 jenis narkotika, `psychotropic`/`precursor` hanya berisi produk dalam kategorinya masing-masing, dan ketiganya terpisah dari produk lain.
4. **Revalidasi kepatuhan dua gerbang (SO Approval & DO Dispatch — P0-4):**
   - `sales_orders` yang disetujui wajib memiliki `so_compliance_snapshot` yang membuktikan keaktifan `business_activities` cabang, izin cabang, APJ cabang, `customer_licenses`, wilayah, dan NIE produk pada tanggal approval.
   - `delivery_orders` yang di-*dispatch* wajib melewati revalidasi ulang dan menyimpan `dispatch_compliance_snapshot` pada tanggal aktual *dispatch* (termasuk `route_qualifications` & kalibrasi aktif untuk cold-chain). Bila izin/APJ/NIE kedaluwarsa saat *dispatch*, pengiriman wajib ditolak.
5. **Kontrol plafon kredit berbasis Minimal Operational AR (P0-3):** persetujuan SO wajib mengunci kontrol kredit customer dan menegakkan $\text{UnpaidAR} + \text{BindingSO} \le \text{CreditLimit}$, di mana $\text{UnpaidAR}$ dihitung secara nyata dari `opening_ar_balances` + `accounts_receivable` dikurangi `payment_allocations`.
6. **Immutability, reversal & audit berantai hash:** dokumen yang sudah terposting/`completed`, `stock_ledger`, dan `audit_logs` bersifat immutable (role database aplikasi hanya memiliki `SELECT, INSERT` tanpa `UPDATE, DELETE`). Setiap entri `audit_logs` terhubung secara kriptografis melalui `prev_hash` dan `entry_hash`. Pembatalan atau koreksi setelah posting hanya boleh dilakukan lewat dokumen reversal/retur yang merujuk dokumen asal.
7. **Pemisahan entitas keuangan, *three-way matching* & keseimbangan jurnal:** `sales_invoices`, `tax_invoices`, `supplier_invoices`, `accounts_receivable`, `accounts_payable`, `payments`, dan `journal_entries` adalah entitas terpisah. Pengakuan `accounts_payable` dari pengadaan pada Fase 6 wajib lulus *three-way matching* (PO ↔ GR/QC ↔ Supplier Invoice). Setiap `journal_entries` memenuhi `SUM(debit) = SUM(credit)` pada `journal_lines` miliknya.
8. **Ketunggalan payroll:** satu `payroll_periods` hanya memiliki satu payroll aktif/final per karyawan.

---

## 9. Spesifikasi API

### 9.1 Konvensi Umum

- Base path `/api/v1`; format JSON; penamaan resource jamak (`/products`, `/sales-orders`).
- Response sukses: `{ "data": ..., "meta": { "page", "per_page", "total" } }` untuk daftar.
- Response gagal: `{ "error": { "code": "VALIDATION_ERROR", "message": "...", "details": [...] } }`.
- Pagination `?page=&per_page=` (baku 20, maks 100), sorting `?sort=field:asc|desc`, filter eksplisit per resource (contoh `?branch_id=&status=&search=`).
- Seluruh endpoint (kecuali `POST /auth/login`, `POST /auth/refresh`, `GET /health`, `GET /api/v1/health`) wajib header `Authorization: Bearer <access_token>`. Swagger UI & OpenAPI dinonaktifkan atau dibatasi auth di production.
- **Idempotency (mengikat, D19):** header `Idempotency-Key` **wajib** untuk operasi kritis: posting mutasi stok (saldo awal, penerimaan, QC release/reject, disposisi mutu, pengiriman/dispatch, opname adjustment, retur, pemusnahan), alokasi surat pesanan/approval dokumen, penerbitan faktur/tagihan, dan pencatatan pembayaran. Untuk endpoint tulis lainnya header ini bersifat opsional tetapi diproses dengan mekanisme yang sama bila dikirim. Server menyimpan `(idempotency_key, user_id, operation, payload_hash, status, response_snapshot)` di `idempotency_records`: retry dengan key + payload sama mengembalikan hasil semula; key sama dengan payload berbeda ditolak dengan `409 CONFLICT`.

### 9.2 Kelompok Endpoint

| Kelompok | Contoh endpoint | Keterangan |
|---|---|---|
| Health & Docs | `GET /health`, `GET /api/v1/health`, `GET /swagger-ui`, `GET /api-docs/openapi.json` | Di production hanya health yang publik; Swagger/OpenAPI dimatikan atau wajib auth non-prod |
| Auth | `POST /auth/login`, `POST /auth/mfa/verify`, `POST /auth/refresh`, `POST /auth/logout`, `GET /auth/me` | JWT + refresh token hash/rotation/reuse detection + MFA privileged |
| IAM | `CRUD /users`, `CRUD /roles`, `GET /permissions`, `CRUD /approval-matrices`, `GET /audit-logs`, `POST /audit-logs/verify-chain` | Super Admin / Admin Cabang + verifikasi integritas rantai hash audit |
| Master | `CRUD /branches`, `/business-activities`, `/facility-licenses`, `/cdob-certificates`, `/apj-assignments`, `/warehouses`, `/storage-locations`, `/product-regulatory-profiles`, `/products`, `/suppliers`, `/supplier-licenses`, `/customers`, `/customer-licenses` | Dengan filter scope, validasi cakupan usaha & monitoring masa berlaku |
| Procurement | `POST /purchase-orders`, `POST /goods-receipts`, `POST /qc-inspections`, `POST /purchase-returns`, `POST /destructions` + transisi status & reversal | Maker-checker + `Idempotency-Key` wajib saat posting/approve |
| Inventory | `GET /stocks`, `GET /product-batches`, `GET /batch-location-history`, `POST /opening-inventories`, `GET /stock-ledger`, `POST /stock-reconciliations/run`, `POST /stock-transfers`, `POST /stock-opnames`, `POST /temperature-readings`, `POST /equipment-calibrations`, `POST /temperature-excursions`, `POST /recalls` | Stok hanya dibaca; mutasi lewat dokumen ber-idempotency |
| Sales & Minimal AR (Rilis 1) | `CRUD /customer-order-letters`, `POST /sales-orders`, `POST /pickings`, `POST /delivery-orders`, `POST /delivery-orders/{id}/dispatch`, `POST /delivery-returns`, `POST /sales-invoices`, `POST /opening-ar-balances`, `GET /accounts-receivable`, `POST /payments`, `POST /sales-returns` + transisi status & reversal | Kunci kuota SP per item, revalidasi compliance saat dispatch, kunci kredit berbasis Minimal AR |
| Compliance | `GET /regulatory-rules`, `GET /controlled-stock-books`, `POST /compliance/exports/distribution`, `POST /compliance/exports/controlled-products`, `POST /compliance/exports/cdob` | Menghasilkan file private + jejak export |
| Quality (QMS Core & Extended) | `POST /qms/deviations`, `POST /qms/quality-dispositions`, `POST /qms/capas`, `CRUD /qms/trainings`, `CRUD /qms/transport-qualifications`, `CRUD /qms/documents`, `POST /qms/complaints`, `POST /qms/suspected-falsified`, `POST /qms/self-inspections` | Terhubung ke penguncian batch lokasi×waktu & disposisi APJ terpisah dari CAPA |
| CRM | `GET /customers/{id}/overview`, `CRUD /customer-visits`, `CRUD /sales-targets`, `POST /commissions/calculate` | Terhubung sales & Minimal Operational AR |
| Finance (Rilis 2) | `CRUD /chart-of-accounts`, `GET /journals`, `POST /journals/{id}/reverse`, `POST /supplier-invoices`, `GET /accounts-payable`, `CRUD /tax-invoices`, `GET /finance/reports/*` | *Three-way matching* AP, ledger, neraca, laba rugi, aging, export Coretax XML |
| HR | `CRUD /employees`, `CRUD /salary-components`, `POST /payrolls`, `POST /payrolls/{id}/approve`, `GET /payrolls/{id}/payslips` | Slip gaji sebagai file PDF private |
| Reporting | `GET /reports/dashboard`, `GET /reports/sales`, `GET /reports/stocks`, `POST /reports/exports` | Export besar via job queue |

### 9.3 Aturan Transisi Status Dokumen & Reversal

Dilarang memaksakan satu state machine generik untuk semua dokumen. Setiap keluarga dokumen memiliki state machine sendiri, aturan maker-checker, titik posting yang jelas, dan mekanisme **reversal** (karena pembatalan langsung dilarang setelah dokumen memposting mutasi stok/keuangan):

1. **Opening Inventory (`opening_inventory_documents`):**
   `draft → submitted → verified_by_apj → approved_posted` (memposting `OPENING_BALANCE` ke `stock_ledger` dan `batch_location_history`). Koreksi setelah `approved_posted` wajib melalui `opening_inventory_reversal` atau `stock_opnames`.
2. **Purchase Order (`purchase_orders`):**
   `draft → submitted → approved (maker-checker + APJ) → partially_received / received → closed`.
   `cancel` hanya diizinkan pada `draft`/`submitted`/`approved` sebelum ada `goods_receipts`.
3. **Goods Receipt, QC & Quality Disposition (`goods_receipts`, `qc_inspections`, `quality_dispositions`):**
   - Goods Receipt: `draft → posted_quarantine` (memposting ledger ke lokasi penerimaan dengan `quality_status = quarantine` dan membuka `batch_location_history`). Koreksi setelah `posted_quarantine` wajib melalui dokumen `goods_receipt_reversal` atau `purchase_returns` setelah QC.
   - QC Inspection: `pending → in_review → released / rejected / escalated_to_deviation` (oleh APJ; memposting perpindahan status mutu/lokasi atau membuka `deviations`).
   - Quality Disposition (terpisah dari penutupan CAPA): `pending_apj → approved_release / approved_reject / approved_destruction` (oleh APJ atas batch yang dikarantina karena anomali QC, excursion suhu, atau retur).
4. **Surat Pesanan Customer (`customer_order_letters`):**
   `draft → submitted → verified_by_apj → partially_allocated / fully_allocated → partially_fulfilled / fulfilled`. Dapat ditolak (`rejected`) oleh APJ bila format/kategori/izin tidak sah.
5. **Sales Order (`sales_orders`):**
   `draft → submitted → approved (kunci kuota SP + kunci kredit Minimal AR + reservasi FEFO + so_compliance_snapshot) → picking / partially_delivered / delivered → closed`.
   `cancel` setelah `approved` wajib melepas `reserved_qty` di `stock_reservations` dan `allocated_qty` di `customer_order_letter_items` secara atomik, dan hanya boleh dilakukan sebelum DO berstatus `dispatched_in_transit`.
6. **Delivery Order (`delivery_orders`):**
   `draft → picked → packed → dispatched_in_transit (revalidasi izin/APJ/NIE/rute pada tanggal kirim + dispatch_compliance_snapshot + kurangi ReleasedOnHand + catat shipment_items in_transit) → partially_delivered / customer_received`.
   Bila gagal kirim sebagian/seluruhnya: `dispatched_in_transit → delivery_failed → returned_to_quarantine` melalui dokumen `delivery_returns` + pemeriksaan QC. Tidak ada penghapusan DO yang sudah `dispatched_in_transit`.
7. **Sales Invoice (`sales_invoices`), Minimal Operational AR & Tax Invoice (`tax_invoices`):**
   - Sales Invoice & AR (Rilis 1): `draft → issued (otomatis membentuk accounts_receivable) → partially_paid / paid` (melalui `payments` + `payment_allocations`; koreksi tagihan yang sudah `issued` wajib lewat `credit_note` / `sales_invoice_reversal`).
   - Supplier Invoice (Rilis 2): `draft → matched_three_way (PO ↔ GR/QC ↔ Invoice) → approved_ap → partially_paid / paid`.
   - Tax Invoice (Rilis 2): `draft → exported_coretax → number_assigned → reported` (penggantian/pembatalan mengikuti alur faktur pengganti/batal Coretax).
8. **Stock Opname, Transfer, Adjustment, Retur & Pemusnahan:**
   Semua dokumen mutasi stok memiliki pemisahan tegas antara `draft/submitted` (belum memengaruhi ledger) dan `approved/posted` (menulis `stock_ledger`). Setelah `posted`, koreksi hanya melalui dokumen reversal yang menulis entri ledger lawan.
9. **Journal Entry (`journal_entries`):**
   `draft → posted → reversed` (oleh dokumen `reversal_journal_entry_id`).

Setiap transisi mencatat pelaku, peran, waktu, `request_id`, dan catatan/alasan ke tabel histori approval & `audit_logs`.

---

## 10. Spesifikasi Non-Fungsional

| Aspek | Persyaratan |
|---|---|
| Keamanan & IAM | Argon2id untuk password; JWT access token berumur pendek; refresh token disimpan sebagai hash, dirotasi setiap pemakaian, dilengkapi reuse detection & pencabutan keluarga token; MFA wajib untuk Super Admin, APJ, dan Finance; matriks maker-checker & segregation of duties ditegakkan di service; rate limit pada endpoint auth; Swagger UI/OpenAPI dinonaktifkan atau dibatasi di production; tidak ada data sensitif/token pada log |
| Upload & Penyimpanan File | Validasi tipe file dari konten (magic bytes, bukan hanya ekstensi), batas ukuran ketat, malware scanning wajib sebelum file tersedia, disimpan di private storage (tanpa URL publik langsung), dan hanya dapat diunduh lewat endpoint yang memeriksa izin & scope cabang/gudang |
| Audit Tahan Manipulasi (Termasuk Terhadap DBA) | (1) Pemisahan role database: role aplikasi hanya memiliki privilege `SELECT, INSERT` (tanpa `UPDATE, DELETE, TRUNCATE`) pada `audit_logs` dan `stock_ledger`; (2) Rantai hash kriptografis (`sequence_no`, `prev_hash`, `entry_hash = SHA256(prev_hash \|\| payload)`) pada `audit_logs` yang diverifikasi via endpoint/job; (3) Ekspor periodik `audit_checkpoints` ke penyimpanan arsip eksternal bersifat WORM / append-only; setiap entri mencatat `request_id`, actor, peran, waktu UTC, alasan, dan nilai sebelum/sesudah |
| Konsistensi, Konkurensi & Idempotensi | Satu use case = satu transaksi database; penguncian baris (`SELECT ... FOR UPDATE`) pada kunci saldo fisik `stock_balances`, kuota item surat pesanan `customer_order_letter_items`, eksposur kredit customer ($\text{UnpaidAR} + \text{BindingSO}$), penomoran dokumen, dan periode jurnal; `Idempotency-Key` wajib dengan validasi hash payload untuk seluruh operasi posting stok, alokasi SP, approval, faktur, dan pembayaran |
| Cold-Chain & Fail-Safe Sensor | Sinkronisasi waktu UTC/NTP untuk seluruh sensor & server; penelusuran otomatis batch terdampak excursion lewat irisan `batch_location_history` × interval waktu excursion; deteksi sensor offline/data gap & blokir otomatis lokasi/kendaraan dengan `equipment_calibrations` kedaluwarsa; prosedur fallback pencatatan manual darurat teraudit (`is_manual_fallback = true`) |
| Antrean Background Job | Tabel `job_queue` PostgreSQL dengan lease/visibility timeout, klaim pekerja `SELECT ... FOR UPDATE SKIP LOCKED`, exponential backoff retry, batas retry menuju `dead_letter`, dan eksekusi job yang idempotent |
| Performa Awal | Target beban single company: ratusan user, ribuan dokumen/hari; indeks sesuai Bagian 8.1; laporan berat dan rekonsiliasi dijalankan sebagai background job |
| Ketersediaan, Backup & DR | Backup PostgreSQL harian terenkripsi ke lokasi terpisah dari host utama + pengarsipan WAL untuk Point-in-Time Recovery (PITR); target RPO ≤ 15 menit dan RTO ≤ 4 jam; prosedur restore & uji rekonsiliasi saldo + verifikasi rantai hash audit pasca-restore wajib diuji dan didokumentasikan sebelum Rilis 1 go-live |
| Konfigurasi | Semua rahasia & parameter lewat environment (`.env`); contoh lengkap di `.env.example` tanpa nilai asli |
| Observabilitas | `GET /health` dan `GET /api/v1/health` memeriksa koneksi database; log error menyertakan `request_id` dan kode error API yang sama dengan response |
| Lokalisasi | Pesan error pengguna & dokumen cetak Bahasa Indonesia; waktu disimpan UTC, ditampilkan `Asia/Jakarta`; format mata uang IDR |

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
4. **Tidak ada logika bisnis di handler & arah dependensi ke dalam.** Handler Axum hanya memvalidasi transport, memanggil application/use case service, dan memetakan error. Seluruh lapisan mengikuti Bagian 6.4 A (`Handler → Application/Use Case → Domain`, sedangkan adapter infrastruktur SQLx/file/job mengimplementasikan port dari luar dan domain tidak pernah bergantung pada repository/SQLx/Axum); pelanggaran layering adalah alasan penolakan review.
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

Roadmap dibagi menjadi fase rilis; setiap fase dipecah menjadi slice vertikal yang dapat diuji ujung-ke-ujung. Urutan slice adalah **sepenuhnya akiklik (DAG tanpa siklus)**:
- Skema inventori matematis (`S2.0`) dan **QMS Core** (`S2.0b`: Deviation, `quality_dispositions`, CAPA dasar, pelatihan dasar, kualifikasi transportasi/rute) dibangun di awal Fase 2 **sebelum** penerimaan/QC (`S2.2`), cold-chain (`S3.4`), dan pengiriman (`S4.2`) yang membutuhkannya.
- Fondasi surat pesanan & skema piutang operasional (`S4.0`) mendahului Sales Order & kontrol plafon kredit (`S4.1`).
- **QMS Extended** (`S5.0`: Document Control lengkap, Complaint, Suspected Falsified Product, Self Inspection) dibangun di Fase 5 di atas QMS Core.

### Fase 0 — Fondasi (Rilis: kerangka berjalan)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S0.1 Bootstrap proyek | Inisialisasi Cargo, struktur folder Bagian 6.2 (termasuk `quality/`), config env, pool sqlx, `GET /health` & `GET /api/v1/health`, Docker Compose, `.env.example` | — |
| S0.2 Kerangka API & layering | Router Axum, kontrak lapisan Hexagonal/Clean Bagian 6.4 A (`Handler → Application/Use Case → Domain`), middleware request-id/logging/error handler, format response & error Bagian 9.1, OpenAPI + Swagger UI (dibatasi/nonaktif di prod) | S0.1 |
| S0.3 IAM, Security, Audit Hash-Chain & Idempotency | Migrasi IAM, Argon2id, login/refresh (hash, rotation, reuse detection)/logout, MFA peran risiko tinggi (Super Admin, APJ, Finance), middleware Auth + RBAC + scope, matriks maker-checker (`approval_matrices`), `idempotency_records`, seed super admin dari environment (Q10), `audit_logs` berantai hash (`prev_hash`, `entry_hash`) + `audit_checkpoints` & pemisahan role DB | S0.2 |
| S0.4 Master organisasi, cakupan kegiatan usaha, izin fasilitas & APJ | CRUD `companies` (legal entity), `branches`, `business_activities` (`PBF_OBAT`, `PBF_CABANG_OBAT`, `PBF_BAHAN_OBAT`, `DISTRIBUTOR_ALKES`, dst.), `facility_licenses`, `cdob_certificates`, `apj_assignments` (`effective_from`/`effective_to`), `warehouses`, `storage_locations`; penomoran dokumen aman-konkurensi (`document_sequences`) | S0.3 |

### Fase 1 — Master Data Farmasi (Rilis: master & kelayakan regulasi siap pakai)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S1.1 Master produk & profil regulasi | Kategori, `product_regulatory_profiles` per kategori (obat, bahan obat, alkes, PKRT, kosmetik, obat bahan alam, suplemen — terhubung ke `business_activities` yang disyaratkan), produk, base UOM + presisi kuantitas (`quantity_precision`) & aturan pembulatan (`rounding_mode`), satuan bertingkat & konversi, harga bertingkat, NIE/golongan/suhu simpan | S0.4 |
| S1.2 Master partner & entitas izin | Principal, supplier + kualifikasi pemasok & `supplier_licenses`, customer fasilitas + `customer_licenses` (jenis izin, cakupan kategori, masa berlaku — tanpa boolean `has_special_license`), wilayah penyaluran | S0.4 |
| S1.3 Referensi & validasi kelayakan master | Status aktif/nonaktif, keunikan kode/izin, fungsi evaluator kepatuhan (`business_activities` cabang + izin fasilitas + sertifikat CDOB + `apj_assignments` aktif + NIE + `customer_licenses` + wilayah) yang akan dipanggil baik pada gerbang SO Approval maupun DO Dispatch | S1.1, S1.2 |

### Fase 2 — Fondasi Ledger Matematis, QMS Core, Procurement & Penerimaan (Rilis: barang masuk lewat gerbang QC)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S2.0 Core inventory schema & ledger matematis | Entitas `product_batches` (produk, `batch_no`, manufacturer, tgl produksi, ED, NIE), `stock_ledger` append-only, `stock_balances` (fisik on-hand per `warehouse_id + storage_location_id + product_id + batch_id + quality_status`), `stock_reservations` (`reserved_qty`, `picked_qty`), `shipment_items` (`dispatched_qty`, `customer_received_qty`, `delivery_returned_qty`), dan `batch_location_history` (`entered_at`, `exited_at`) | S1.3 |
| S2.0b QMS Core (Fondasi Mutu & Transportasi) | `deviations(+batches)` dengan penguncian batch otomatis ke `quarantine`, `quality_dispositions` oleh APJ (**terpisah** dari penutupan CAPA), `capa_records` dasar, `training_programs` + `training_records` + `employee_competencies` dasar, serta `transporters` + `transport_vehicles` + `route_qualifications` | S0.4, S2.0 |
| S2.1 Purchase order | PR → PO dengan validasi `business_activities` cabang, kualifikasi & `supplier_licenses` terhadap kategori produk, approval maker-checker (+ APJ), dan state machine PO Bagian 9.3 | S1.3 |
| S2.2 Goods receipt & QC gate | Penerimaan (termasuk partial receipt) ke lokasi penerimaan dengan `quality_status = 'quarantine'` per `product_batches` + pencatatan `batch_location_history`; `qc_inspections` oleh APJ sebagai satu-satunya gerbang menuju `released` (pindah ke lokasi simpan), `rejected`, atau eskalasi ke `deviations` / `quality_dispositions` (`S2.0b`) | S2.0, S2.0b, S2.1 |
| S2.3 Retur beli & pemusnahan | Retur pembelian dari stok `quarantine`/`rejected`, pemusnahan dengan berita acara, saksi, otorisasi APJ (`quality_dispositions`), dan reversal/posting ledger | S2.2 |

### Fase 3 — Inventory, Opening Stock, Cold-Chain Lokasi×Waktu & Traceability (Rilis: stok tertelusur & terrekonsiliasi penuh)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S3.1 Opening inventory, query matematis & rekonsiliasi | Dokumen saldo awal `opening_inventory_documents(+items)` ber-approval APJ & maker-checker; query stok ($\text{ReleasedOnHand}$, $\text{Reserved}$, $\text{Picked}$, $\text{ATP}$, $\text{InTransit}$); endpoint & job rekonsiliasi otomatis `stock_ledger` vs `stock_balances` & `shipment_items` | S2.2 |
| S3.2 FEFO fisik & reservasi | Alokasi FEFO fisik konkurensi-aman atas batch dengan $\text{ATP} = \text{ReleasedOnHand} - \text{Reserved} - \text{Picked} > 0$, pengelolaan `stock_reservations` (`reserved_qty`, `picked_qty`), pelepasan reservasi atomik | S3.1 |
| S3.3 Transfer & opname | Transfer antar gudang via `shipment_items` (`in_transit`) & QC tujuan (selisih membuka `deviations` `S2.0b`), stock opname (membekukan batch) & adjustment ber-maker-checker | S3.1, S2.0b |
| S3.4 Cold-chain lokasi×waktu, fail-safe sensor & recall | `temperature_sensors`, `temperature_readings` (UTC), `equipment_calibrations`, `temperature_mappings`, `temperature_excursions(start_at, end_at)` yang otomatis meng-query irisan waktu `batch_location_history` → mengunci batch terdampak ke `quarantine` + membuka `deviations` (`S2.0b`); fail-safe sensor offline/data gap/kalibrasi kedaluwarsa & fallback manual darurat; recall batch (gudang, `in_transit`, `customer_received`); job alert ED & izin | S3.1, S2.0b |

### Fase 4 — Surat Pesanan, Sales, Revalidasi Dispatch & Minimal Operational AR (Rilis: barang keluar patuh regulasi, tertagih & terkontrol kreditnya)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S4.0 Fondasi surat pesanan customer (kunci kuota item) & skema Minimal AR | Entitas `customer_order_letters` + `customer_order_letter_items` (`ordered_qty`, `allocated_qty`, `fulfilled_qty` dengan row lock `SELECT ... FOR UPDATE`), validasi narkotika 1 jenis & pemisahan kategori, lampiran private + malware scan, verifikasi APJ; skema `opening_ar_balances`, `accounts_receivable`, `payments`, `payment_allocations` untuk eksposur kredit nyata | S1.3, S3.2 |
| S4.1 Sales order, Gerbang Kepatuhan 1 & kontrol plafon kredit | SO merujuk satu/banyak surat pesanan sumber (`sales_order_source_letters`), mengunci kuota `customer_order_letter_items`, Gerbang Kepatuhan 1 (validasi `business_activities` cabang, izin cabang, APJ cabang, `customer_licenses`, wilayah, NIE) + simpan **`so_compliance_snapshot`**, kontrol plafon kredit konkurensi-aman ($\text{UnpaidAR} + \text{BindingSO} \le \text{CreditLimit}$), reservasi FEFO (`reserved_qty`) | S4.0, S3.2 |
| S4.2 Picking, packing & DO Dispatch (Gerbang Kepatuhan 2) | Picking list (`reserved_qty → picked_qty`), konfirmasi lokasi & batch aktual, packing koli & validasi `route_qualifications` + kalibrasi (`S2.0b`/`S3.4`), **Gerbang Kepatuhan 2 saat DO Dispatch** (revalidasi izin customer/cabang/APJ/NIE/batch `released` pada tanggal kirim + simpan **`dispatch_compliance_snapshot`**), pengiriman sebagian, mutasi ke `shipment_items` (`in_transit`), konfirmasi terima (`customer_received_qty`), jalur gagal kirim → `delivery_returns` + QC | S4.1, S2.0b, S3.4 |
| S4.3 Tagihan komersial (*sales invoice*), Minimal Operational AR & retur jual | Penerbitan `sales_invoices` dari `customer_received_qty` yang otomatis mencatat piutang di `accounts_receivable`; pencatatan `payments` & `payment_allocations` customer (pelunasan penuh/parsial & penurunan $\text{UnpaidAR}$); credit note/reversal tagihan; retur penjualan → `quarantine` → `qc_inspections`/`quality_dispositions` | S4.2 |
| S4.4 CRM dasar | Customer 360 (termasuk eksposur kredit & aging Minimal AR), kunjungan sales, target penjualan | S4.3 |

### Fase 5 — QMS Extended, Produk Khusus & Export Kepatuhan (Rilis: siap audit CDOB & pelaporan bulanan)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S5.0 QMS Extended (Dokumen, Keluhan, Produk Palsu & Inspeksi Diri) | Melengkapi modul `quality` di atas QMS Core (`S2.0b`): Document Control lengkap (`qms_documents` + `qms_document_versions`), Complaint Management (`product_complaints`), Suspected Falsified Product (`suspected_falsified_products` + karantina darurat), Self Inspection (`self_inspections` + `self_inspection_findings` → CAPA) | S2.0b, S3.4, S4.3 |
| S5.1 Buku stok khusus & pengawasan APJ | `controlled_stock_books` otomatis dari ledger + surat pesanan khusus + snapshot izin/APJ, pengawasan lokasi penyimpanan terkunci, audit kelengkapan dokumen khusus per transaksi | S4.3 |
| S5.2 Export kepatuhan & matriks regulasi | Tabel `regulatory_rules` berversi (Permenkes 5/2023, Permenkes 11/2025, PerBPOM 20/2025 standar teknis CDOB, PerBPOM 16/2026 sertifikasi CDOB), verifikasi ulang format primer e-Report PBF/SIPNAP terbaru sebelum implementasi mapper, export laporan distribusi umum, laporan bulanan produk khusus (batas tanggal 10 bulan berikutnya), dan paket dokumen CDOB/QMS beserta jejak export | S5.0, S5.1, S3.4 |

**🎯 Milestone Rilis 1: Fase 0–5 selesai = sistem distribusi PBF, QMS Core & Extended (CDOB), produk khusus, tagihan komersial (*sales invoice*), dan piutang operasional (*Minimal Operational AR* + pembayaran customer) dapat dipakai operasional secara utuh.**

### Fase 6 — Full Accounting, Three-Way Matching & Tax (Gerbang prasyarat: keputusan metode costing finansial D21 — Moving Average vs FIFO, terpisah dari FEFO fisik — wajib dikunci sebelum slice ini dimulai)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S6.1 CoA, periode & jurnal inti | Chart of accounts, periode akuntansi, jurnal manual + reversal (`POST /journals/{id}/reverse`), buku besar, penutupan periode | Rilis 1 + keputusan D21 |
| S6.2 Valuasi persediaan/HPP (D21), *Three-Way Matching* AP & jurnal otomatis | Implementasi metode costing finansial D21 (Moving Average atau FIFO, terpisah dari FEFO fisik) pada ledger bernilai & HPP; entitas `supplier_invoices(+items)` dengan **three-way matching** (PO ↔ Goods Receipt/QC ↔ Supplier Invoice) → `accounts_payable` & pembayaran supplier; integrasi jurnal otomatis dari `sales_invoices`, `payments`, penerimaan, retur, pemusnahan, dan opname | S6.1 |
| S6.3 Kas/bank, *tax invoice* Coretax & laporan keuangan | Kas/bank, rekonsiliasi manual, neraca, laba rugi, arus kas, entitas `tax_invoices` terpisah, rekap PPN & export e-Faktur Coretax (XML, wajib diverifikasi ulang ke template/XSD DJP terbaru sebelum slice dimulai) | S6.2 |

### Fase 7 — HR & Payroll

| Slice | Isi | Bergantung pada |
|---|---|---|
| S7.1 Data kepegawaian | Departemen, jabatan, karyawan (terhubung ke `employee_competencies` QMS Core), komponen gaji, tabel tarif PPh 21/BPJS berversi | Rilis 1 |
| S7.2 Payroll | Kehadiran, perhitungan payroll, approval maker-checker, slip gaji PDF private, jurnal payroll ke S6.1 | S7.1, S6.1 |

### Fase 8 — Reporting, BI & Hardening (Rilis: ERP penuh)

| Slice | Isi | Bergantung pada |
|---|---|---|
| S8.1 Dashboard & laporan BI | Dashboard pimpinan (penjualan, stok/ED, piutang/aging, indikator QMS/CAPA), laporan analitik, komisi sales dari invoice yang pembayarannya sudah lunas | S6.2, S4.4, S5.0 |
| S8.2 Hardening, DR drill & rilis | Optimasi indeks/query laporan, uji backup terenkripsi + PITR/WAL restore, rekonsiliasi saldo & verifikasi rantai hash audit pasca-restore, seed data demo fiktif, dokumentasi deployment & panduan API | Semua fase |

**🎯 Milestone Rilis 2: Fase 6–8 selesai = ERP distribusi penuh sesuai scope Bagian 3.1.**

---

## 13. Todo / Backlog Eksekusi

Gunakan daftar ini sebagai checklist pengerjaan. Centang hanya bila Definition of Done (Bagian 11.4) dan gerbang pra-coding (Bagian 15.4) terpenuhi.

### Fase 0 — Fondasi

- [x] S0.1 Bootstrap proyek, struktur modul (termasuk `quality`), Docker Compose, health check (`GET /health` & `GET /api/v1/health`)
- [x] S0.2 Kerangka API, kontrak layering Hexagonal/Clean, format error, OpenAPI/Swagger non-prod
- [x] S0.3 IAM & Security: user/role/permission/scope, Argon2id, JWT + refresh token hash/rotation/reuse detection, MFA peran risiko tinggi, matriks maker-checker, `idempotency_records`, `audit_logs` berantai hash (`prev_hash`, `entry_hash`) + `audit_checkpoints` & pemisahan role DB, seed super admin
- [x] S0.3.1 Security hardening korektif: scope di application service, role grant matrix, audit atomik, session revocation, refresh rotation atomik, MFA terenkripsi/one-time, maker role, role aktif, audit scope cabang, idempotency HMAC/lease, runtime-migrator DB roles, signed checkpoint, integration test negatif
- [ ] S0.4 Master organisasi, `business_activities`, izin fasilitas (`facility_licenses`), sertifikat CDOB (`cdob_certificates`), penugasan APJ (`apj_assignments`), gudang, lokasi penyimpanan, penomoran dokumen aman-konkurensi

### Fase 1 — Master Data Farmasi

- [ ] S1.1 Produk & profil regulasi: kategori, `product_regulatory_profiles` (terhubung ke `business_activities`), produk, base UOM + presisi & pembulatan, satuan & konversi, harga bertingkat, NIE/golongan/suhu simpan
- [ ] S1.2 Partner & entitas izin: principal, supplier + kualifikasi & `supplier_licenses`, customer fasilitas + `customer_licenses`, wilayah
- [ ] S1.3 Evaluator kelayakan kepatuhan master (untuk Gerbang SO Approval & Gerbang DO Dispatch), monitoring kedaluwarsa NIE/izin/sertifikat/SIPA, blokir cabang tanpa APJ sah

### Fase 2–3 — Fondasi Ledger Matematis, QMS Core, Procurement & Inventory

- [ ] S2.0 Core inventory schema & ledger matematis: `product_batches`, `stock_ledger`, `stock_balances` (fisik on-hand), `stock_reservations` (`reserved_qty`, `picked_qty`), `shipment_items` (`in_transit`), `batch_location_history` (`entered_at`, `exited_at`)
- [ ] S2.0b QMS Core: `deviations(+batches)`, `quality_dispositions` (terpisah dari penutupan CAPA), `capa_records` dasar, pelatihan & kompetensi dasar (`training_programs`, `training_records`, `employee_competencies`), kualifikasi transportasi (`transporters`, `transport_vehicles`, `route_qualifications`)
- [ ] S2.1 PR → PO + validasi `business_activities` & kualifikasi pemasok + maker-checker approval
- [ ] S2.2 Goods receipt (masuk `quarantine` di lokasi penerimaan + `batch_location_history`, dukung partial receipt) + QC gate oleh APJ (`released`/`rejected`/eskalasi ke `deviations` & `quality_dispositions`)
- [ ] S2.3 Retur pembelian & pemusnahan dengan berita acara
- [ ] S3.1 Dokumen saldo awal `opening_inventory_documents(+items)`, query matematis stok ($\text{ATP}$, $\text{InTransit}$) & uji rekonsiliasi otomatis
- [ ] S3.2 Alokasi FEFO fisik konkurensi-aman & pengelolaan `stock_reservations`
- [ ] S3.3 Transfer antar gudang (`shipment_items` `in_transit`) & stock opname ber-approval
- [ ] S3.4 Cold-chain lokasi×waktu (`temperature_excursions` × `batch_location_history` → blokir batch otomatis + `deviations`), fail-safe sensor offline/kalibrasi kedaluwarsa & fallback manual, recall batch (gudang, `in_transit`, customer), alert ED/izin

### Fase 4–5 — Surat Pesanan, Sales, Minimal AR, QMS Extended & Kepatuhan

- [ ] S4.0 Fondasi surat pesanan customer (`customer_order_letter_items`: `ordered_qty`, `allocated_qty`, `fulfilled_qty` dengan row lock, aturan per kategori, lampiran private, verifikasi APJ) + skema Minimal Operational AR (`opening_ar_balances`, `accounts_receivable`, `payments`, `payment_allocations`)
- [ ] S4.1 Sales order + kunci kuota SP per item + Gerbang Kepatuhan 1 (`so_compliance_snapshot`) + kunci plafon kredit ($\text{UnpaidAR} + \text{BindingSO} \le \text{CreditLimit}$) + reservasi FEFO
- [ ] S4.2 Picking (`picked_qty`), packing + validasi `route_qualifications`, **Gerbang Kepatuhan 2 saat DO Dispatch** (revalidasi izin/APJ/NIE/rute pada tanggal kirim + `dispatch_compliance_snapshot`), mutasi ke `shipment_items` (`in_transit`), pengiriman sebagian, konfirmasi terima (`customer_received_qty`), jalur gagal kirim → `delivery_returns` + QC
- [ ] S4.3 Tagihan komersial (`sales_invoices` → `accounts_receivable`), penerimaan pembayaran customer (`payments` + `payment_allocations`), credit note/reversal & retur penjualan
- [ ] S4.4 CRM: customer 360, kunjungan, target
- [ ] S5.0 QMS Extended: Document Control (`qms_documents` + versi), Complaint Management (`product_complaints`), Suspected Falsified Product (`suspected_falsified_products`), Self Inspection (`self_inspections` + temuan)
- [ ] S5.1 Buku stok khusus (`controlled_stock_books`) & pengawasan lokasi terkunci APJ
- [ ] S5.2 Matriks `regulatory_rules` berversi, verifikasi format primer terbaru, export laporan distribusi, laporan bulanan produk khusus (batas tgl 10) & paket dokumen CDOB/QMS

### Fase 6–8 — Full Accounting, Three-Way Matching, Tax, HR, BI

- [ ] S6.1 CoA, periode akuntansi, jurnal manual & reversal jurnal (setelah keputusan costing finansial D21 dikunci)
- [ ] S6.2 Valuasi persediaan/HPP (sesuai D21, terpisah dari FEFO fisik), `supplier_invoices` dengan *three-way matching* (PO ↔ GR/QC ↔ Invoice) → `accounts_payable`, jurnal otomatis penuh
- [ ] S6.3 Kas/bank, laporan keuangan, entitas `tax_invoices` & export e-Faktur Coretax (XML terverifikasi)
- [ ] S7.1 Karyawan, jabatan, komponen gaji, tarif pajak/BPJS berversi
- [ ] S7.2 Payroll, approval maker-checker, slip gaji PDF private, jurnal payroll
- [ ] S8.1 Dashboard BI & komisi sales dari invoice lunas
- [ ] S8.2 Hardening: indeks, backup terenkripsi + PITR/WAL restore drill + verifikasi rantai hash audit, seed demo, dokumentasi deployment

---

## 14. Validation Plan

### 14.1 Gerbang Kualitas Setiap Slice

Jalankan dan pastikan lulus sebelum slice dinyatakan selesai:

```bash
cargo test                    # seluruh test (unit + integrasi + rekonsiliasi)
cargo clippy -- -D warnings
cargo fmt --check
sqlx migrate run              # dari database kosong harus berhasil
```

### 14.2 Bukti Fungsional per Milestone

| Milestone | Skenario bukti (lewat API dengan data uji fiktif) | Bukti yang diharapkan |
|---|---|---|
| Fase 0 | Login super admin (dengan MFA) & user cabang; akses data cabang lain; periksa cabang dengan `business_activities` obat vs alkes dan cabang tanpa APJ aktif; verifikasi rantai hash audit | Login berhasil; akses lintas cabang ditolak `403`; cabang tanpa `business_activities` sesuai atau tanpa APJ aktif ditandai tidak layak; rantai hash valid |
| Fase 1 | Buat produk obat, bahan obat, alkes, kosmetik sesuai `product_regulatory_profiles` termasuk NIE kedaluwarsa; buat customer dengan entitas `customer_licenses` berbeda | Validasi mencocokkan `product_regulatory_profiles` dengan `business_activities` cabang & `customer_licenses`; produk NIE kedaluwarsa terblokir |
| Fase 2 | Kualifikasi rute di QMS Core (`S2.0b`); PO ke supplier terkualifikasi → penerimaan sebagian 2 batch beda ED → masuk lokasi penerimaan `quarantine` → QC lolos sebagian (`released`), tolak sebagian (`rejected`), dan eskalasi 1 batch ke `deviations` → diputuskan lewat `quality_dispositions` tanpa menunggu CAPA ditutup | Sebelum QC tidak ada stok `released`; `quality_dispositions` dapat melepas/menolak batch secara independen dari status `capa_records`; rekonsiliasi ledger = saldo |
| Fase 3 | Posting `opening_inventory_documents`; SO mereservasi batch ($\text{ATP} = \text{ReleasedOnHand} - \text{Reserved} - \text{Picked}$); simulasi excursion suhu pada interval `[14:00, 16:00]` dan sensor kalibrasi kedaluwarsa; simulasi recall batch | `batch_location_history` otomatis mengidentifikasi & mengkarantina batch yang berada di lokasi saat `[14:00, 16:00]`; lokasi dengan kalibrasi kedaluwarsa memblokir alokasi baru; recall menampilkan saldo gudang, `in_transit`, dan `customer_received` |
| Fase 4 | Surat pesanan khusus 100 unit → SO → picking → **izin customer kedaluwarsa sebelum DO Dispatch** (harus terblokir!) → perbarui izin → DO Dispatch (`in_transit`) → pengiriman sebagian & gagal kirim sebagian → `customer_received` → `sales_invoice` → `accounts_receivable` → `payment` parsial | Revalidasi saat DO Dispatch memblokir pengiriman ketika izin kedaluwarsa setelah SO approval; barang gagal kirim kembali ke `quarantine` lewat `delivery_returns` + QC; pembayaran menurunkan $\text{UnpaidAR}$ untuk SO berikutnya |
| Fase 5 | Siklus QMS Extended (SOP berversi, keluhan customer, produk diduga palsu → karantina darurat, inspeksi diri); export laporan bulanan produk khusus & paket CDOB | Produk diduga palsu langsung mengunci batch; export berisi penerimaan/penyaluran/dokumen/sumber-tujuan/batch/ED sesuai Permenkes 5/2023 |
| Fase 6 | Jalankan *three-way matching* (`supplier_invoices` ↔ PO ↔ GR/QC), valuasi HPP menurut metode costing D21 (terpisah dari FEFO fisik), terbitkan `tax_invoice` Coretax XML, dan periksa jurnal | Selisih tagihan supplier di luar toleransi tertahan; jurnal balance; nilai persediaan & HPP akurat sesuai D21 |
| Fase 7 | Proses payroll satu periode untuk karyawan uji dengan maker-checker | Slip gaji terbit; jurnal payroll sama dengan total detail |
| Fase 8 | Buka dashboard & export laporan besar via job queue | Angka dashboard sama dengan agregasi ledger; job idempotent & file private hanya dapat diunduh peran berwenang |

### 14.3 Kasus Negatif & Skenario Konkurensi/Operasional Wajib (Test Integrasi)

**A. Kasus negatif kepatuhan & invariant dasar (6 skenario):**

1. Penjualan/pengadaan produk yang tidak tercakup dalam `business_activities` cabang, ke customer tanpa entitas `customer_licenses` aktif yang mencakup kategori produk, di luar wilayah, atau saat cabang tidak memiliki APJ aktif (`apj_assignments`) → ditolak.
2. Pengeluaran/alokasi stok dari `quality_status` selain `released` (`quarantine`/`rejected`/`damaged`/`recalled`/`expired`) untuk penjualan → ditolak.
3. Override FEFO tanpa peran berwenang & alasan tertulis → ditolak; dengan peran berwenang & alasan → berhasil dan tercatat di `audit_logs`.
4. Tahapan dokumen atau maker-checker dilompati (mis. pembuat menyetujui dokumennya sendiri, stok langsung `released` saat Goods Receipt tanpa QC, atau `sales_invoice` dari kuantitas yang masih `in_transit`) → ditolak.
5. Jurnal tidak balance tidak dapat di-posting; jurnal pada periode tertutup ditolak; surat pesanan narkotika dengan >1 jenis produk atau tercampur kategori lain ditolak.
6. Payroll ganda pada periode & karyawan yang sama → ditolak.

**B. Skenario wajib hasil review kritis Putaran 1 & Putaran 2 (16 skenario):**

7. **Balapan batch terakhir (ATP konkurensi):** dua request persetujuan SO berjalan bersamaan memperebutkan sisa $\text{ATP} = \text{ReleasedOnHand} - \text{Reserved} - \text{Picked}$ pada batch terakhir → tepat satu berhasil mereservasi, tidak pernah terjadi $\text{Reserved} + \text{Picked} > \text{ReleasedOnHand}$.
8. **Balapan kuota surat pesanan per item (P1):** satu baris `customer_order_letter_items` dengan sisa kuota 100 unit dipakai oleh dua SO bersamaan masing-masing 100 unit → penguncian baris memastikan tepat satu SO berhasil mengalokasikan (`allocated_qty = 100`) dan SO kedua ditolak.
9. **Balapan plafon kredit berbasis Minimal Operational AR (P0-3):** customer dengan plafon Rp100 juta memiliki `accounts_receivable` belum dibayar Rp70 juta; dua SO baru masing-masing Rp20 juta disetujui bersamaan → penguncian eksposur kredit memastikan SO pertama lolos ($\text{eksposur} = 90\text{ juta}$) dan SO kedua ditolak ($\text{eksposur} = 110\text{ juta} > 100\text{ juta}$); setelah `payment` Rp30 juta diterima, SO kedua dapat disetujui.
10. **Revalidasi kepatuhan saat DO Dispatch (P0-4):** SO disetujui pada tanggal 10 saat izin customer/APJ/NIE masih aktif, namun pada tanggal 15 saat `POST /delivery-orders/{id}/dispatch` dipanggil izin customer atau APJ cabang atau NIE telah kedaluwarsa → *dispatch* wajib ditolak walaupun `so_compliance_snapshot` saat tanggal 10 valid.
11. **Idempotensi posting ulang:** pengiriman ulang request posting stok / alokasi SP / approval / penerbitan invoice / pembayaran dengan `Idempotency-Key` dan payload yang sama mengembalikan response pertama tanpa duplikasi ledger/dokumen; key yang sama dengan payload berbeda ditolak `409 CONFLICT`.
12. **Penerimaan sebagian (partial receipt) & Opening Inventory:** pemasukan stok awal lewat `opening_inventory_documents` dan satu PO yang diterima dalam beberapa `goods_receipts` bertahap serta melewati QC (`released` sebagian, `rejected` sebagian); akumulasi penerimaan tidak dapat melampaui batas toleransi PO.
13. **Pengiriman sebagian (partial delivery):** satu SO/DO dikirim sebagian; kuantitas yang dikirim mengurangi $\text{ReleasedOnHand}$ dan tercatat pada `shipment_items` (`dispatched_qty` → `customer_received_qty`), sedangkan sisa pesanan tetap terlacak dengan benar.
14. **Pengiriman gagal (failed delivery):** DO yang sudah *dispatched* (`in_transit`) gagal diterima customer → tidak boleh dihapus; wajib melalui `delivery_returns` yang menambah `delivery_returned_qty` pada `shipment_items` dan memposting batch kembali ke lokasi `quarantine` gudang sampai QC selesai.
15. **Cold-chain lokasi×waktu & fail-safe sensor (P1):** ketika `temperature_excursions` tercatat pada lokasi L untuk interval `[14:00, 16:00]`, sistem otomatis meng-query `batch_location_history` dan mengkarantina hanya batch yang berada di lokasi L selama interval tersebut (bukan batch yang baru masuk pukul 16:05); dan bila sensor mengalami kalibrasi kedaluwarsa atau offline melampaui ambang, lokasi/kendaraan tersebut memblokir pengiriman baru sampai fallback manual teraudit/kalibrasi diselesaikan.
16. **Pemisahan `quality_dispositions` dari penutupan CAPA (P1):** batch yang dikarantina akibat deviation dapat dilepas atau ditolak melalui `quality_dispositions` yang disetujui APJ dengan kajian risiko, sementara `capa_records` pencegahan jangka panjang masih berstatus `in_progress`, dan sebaliknya penutupan CAPA tidak otomatis melepas batch tanpa `quality_dispositions`.
17. **Traceability recall menyeluruh:** saat satu `batch_id` ditandai `recalled`, sistem mengembalikan daftar akurat seluruh kuantitas batch tersebut di `stock_balances` gudang internal, `shipment_items` yang sedang `in_transit`, dan seluruh customer yang sudah `customer_received` beserta nomor DO/kontaknya.
18. **Isolasi scope lintas cabang menyeluruh:** user yang hanya memiliki scope Cabang A ditolak (`403`) saat membaca, membuat, menyetujui, mengunduh lampiran, atau mengekspor data Cabang B di **seluruh** endpoint tanpa terkecuali.
19. **Deteksi selisih ledger vs saldo & manipulasi audit log:** (a) apabila `stock_balances` atau `shipment_items` diubah secara tidak sah di luar `stock_ledger` dalam test simulasi, fungsi rekonsiliasi otomatis langsung mendeteksi selisih; (b) apabila baris `audit_logs` diubah di database, endpoint/fungsi `verify-chain` mendeteksi ketidakcocokan `prev_hash`/`entry_hash`.
20. **Pembatalan dokumen terposting lewat reversal & *Three-Way Matching* AP:** (a) upaya mengedit/menghapus langsung dokumen yang sudah memposting stok/piutang/jurnal ditolak dan hanya berhasil melalui dokumen reversal/retur; (b) pada Fase 6, `supplier_invoices` yang kuantitas atau harganya menyimpang dari PO dan Goods Receipt/QC di luar toleransi otomatis ditahan oleh *three-way matching*.

### 14.4 Uji Rekonsiliasi Matematis Otomatis (*Automated Mathematical Reconciliation Test*)

- **Aturan rekonsiliasi matematis:** pada titik waktu mana pun:
  1. Untuk setiap kunci `(warehouse_id, storage_location_id, product_id, batch_id, quality_status)`, agregasi penjumlahan mutasi masuk gudang dikurangi mutasi keluar gudang pada `stock_ledger` **wajib sama persis** dengan `stock_balances.on_hand_qty`.
  2. Untuk setiap `(warehouse_id, storage_location_id, product_id, batch_id)`, jumlah $\sum (\text{reserved\_qty} + \text{picked\_qty})$ pada `stock_reservations` aktif tidak pernah melebihi `stock_balances.on_hand_qty` yang berstatus `released`, dan $\text{ATP} = \text{ReleasedOnHand} - \sum \text{Reserved} - \sum \text{Picked} \ge 0$.
  3. Untuk setiap pengiriman, agregasi mutasi `DISPATCH_OUT` dikurangi konfirmasi penerimaan dan `DELIVERY_FAILED_RETURN_QUARANTINE` pada ledger **wajib sama persis** dengan $\sum (\text{dispatched\_qty} - \text{customer\_received\_qty} - \text{delivery\_returned\_qty})$ pada `shipment_items` ($\text{InTransit} \ge 0$).
- **Eksekusi wajib:** helper `assert_stock_reconciled()` dipanggil secara otomatis di akhir setiap integration test yang menyentuh modul procurement, inventory, sales, compliance, atau quality. Selain itu, job rekonsiliasi terjadwal berjalan secara periodik di runtime dan menerbitkan alert kritis + catatan `deviations` bila ditemukan selisih ≠ 0.

**Langkah validasi berisiko tertinggi:** konsistensi silang `product_batches` ↔ `stock_ledger` ↔ `stock_balances` ↔ `stock_reservations` ↔ `shipment_items` ↔ `customer_order_letter_items` ↔ Minimal Operational AR ↔ `so_compliance_snapshot` & `dispatch_compliance_snapshot` ↔ jurnal pada skenario gabungan saldo awal–beli–QC–jual–dispatch–transit–retur–bayar. Bila satu angka tidak cocok, milestone tidak boleh dinyatakan selesai.

---

## 15. Risks, Assumptions, Keputusan Terkunci & Gerbang Sebelum Coding

### 15.1 Risks

| Risiko | Dampak | Mitigasi dalam plan |
|---|---|---|
| Regulasi farmasi/pajak dan format pemerintah berubah setelah plan dikunci | Aturan validasi atau format export tidak sesuai ketentuan terbaru | Matriks regulasi berversi (Bagian 4.7), tabel `regulatory_rules`, dan kewajiban verifikasi ulang sumber primer tepat sebelum S5.2 & S6.3 |
| Ketergantungan melingkar antara QMS, Inventory, dan Sales | Implementasi S3.4/S4.2 macet menunggu Fase 5 | Pemecahan **QMS Core (`S2.0b` di Fase 2)** dan **QMS Extended (`S5.0` di Fase 5)** (P0-1) |
| Izin customer/cabang/APJ/NIE kedaluwarsa di antara tanggal persetujuan SO dan tanggal pengiriman fisik | Penyaluran ilegal saat barang dikirim | Revalidasi kepatuhan wajib pada dua gerbang: **SO Approval** (`so_compliance_snapshot`) dan **DO Dispatch** (`dispatch_compliance_snapshot`) (P0-4) |
| Scope ERP penuh sangat besar (accounting buku besar & payroll setara modul distribusi) | Rilis operasional tertunda | Milestone Rilis 1 (Fase 0–5) menyertakan *Minimal Operational AR* (`sales_invoices`, `accounts_receivable`, `payments`) agar kontrol kredit utuh, sedangkan General Ledger/CoA, AP *three-way matching*, Coretax XML, dan HR/Payroll berada di Rilis 2 (Fase 6–8) (P0-3) |
| Aturan pajak (PPh 21/PPN) & BPJS berubah | Perhitungan payroll/pajak salah | Tarif sebagai tabel konfigurasi berversi efektif per tanggal (S7.1), bukan konstanta |
| Kesalahan model stok/FEFO/cold-chain merusak kepatuhan CDOB | Overselling, stok transit hilang, atau batch terpapar suhu tidak terdeteksi | Pemisahan matematis `stock_balances`, `stock_reservations`, `shipment_items`, dan `batch_location_history` (P0-2 & P1), QC gate wajib, 20 skenario Bagian 14.3, dan uji rekonsiliasi otomatis Bagian 14.4 |
| Konkurensi: balapan stok terakhir, kuota surat pesanan, plafon kredit, atau retry jaringan | Overselling, kuota SP terpakai ganda, kredit jebol, atau posting ganda | Transaksi tunggal + row lock (`SELECT ... FOR UPDATE`) pada saldo stok, item surat pesanan, dan kontrol kredit + `Idempotency-Key` wajib ber-hash payload |

### 15.2 Assumptions

- Satu perusahaan (legal entity `companies`) yang dapat memiliki banyak fasilitas cabang (`branches`) dengan cakupan kegiatan usaha (`business_activities`) masing-masing serta banyak gudang/lokasi penyimpanan; tidak ada multi-tenant antar perusahaan berbeda.
- Seluruh dokumen bisnis berbahasa Indonesia; mata uang baku IDR.
- Pengguna mengakses lewat API (frontend menyusul terpisah); belum ada kebutuhan offline di gudang.
- Stok awal dan piutang awal saat cutover go-live dimasukkan melalui dokumen resmi `opening_inventory_documents` dan `opening_ar_balances` yang teraudit.

### 15.3 Keputusan yang Sudah Dikunci & Pertanyaan Terbuka Pemilik Produk

Keputusan Q1–Q10 berikut telah dikunci bersama seluruh perbaikan review Putaran 1 & Putaran 2:

| # | Keputusan | Status | Berlaku mulai |
|---|---|---|---|
| Q1 | Peran mengikuti Bagian 11.1; matriks maker-checker & segregation of duties ditegakkan (pembuat tidak boleh menyetujui dokumennya sendiri); persetujuan APJ wajib untuk produk khusus, saldo awal, QC release, `quality_dispositions`, dan pemusnahan | ✅ Dikunci | S0.3, S2.0b, S2.1 |
| Q2 | Penomoran dokumen per cabang per bulan dengan format `PREFIX/BRANCH_CODE/YYYY/MM/NNNN`, dialokasikan secara aman-konkurensi di dalam transaksi + constraint `UNIQUE`, batas digit per jenis dokumen, dan nomor batal/void tetap tercatat tanpa dipakai ulang | ✅ Dikunci | S0.4 |
| Q3 | Harga jual bertingkat per jenis customer (apotek/RS/klinik/PBF lain), dapat dioverride per customer dengan audit trail | ✅ Dikunci | S1.1 |
| Q4 | Tolak penerimaan ED < 6 bulan tanpa override tertulis & teraudit oleh APJ; peringatan ED pada 6/3/1 bulan | ✅ Dikunci | S2.2 |
| Q5 | Komisi sales persentase datar dari tagihan penjualan yang pembayarannya sudah lunas, tarif terkonfigurasi per aturan komisi | ✅ Dikunci | S8.1 |
| Q6 | Komponen payroll baku Bagian 7.10 (pokok, tunjangan, BPJS, PPh 21 terkonfigurasi); pencatatan pelatihan/kompetensi dasar CDOB dikerjakan di **QMS Core (`S2.0b`)** tanpa menunggu HR/Payroll Fase 7 | ✅ Dikunci (P0-1) | S2.0b, S7.1 |
| Q7 | Desain skema per kolom dibuat per slice saat migrasi slice tersebut dikerjakan, namun **wajib** mematuhi model matematis stok (`stock_balances`, `stock_reservations`, `shipment_items`, `batch_location_history`), `business_activities`, QMS Core/Extended, Minimal Operational AR, dan invariant Bagian 4, 8.1, 8.2, dan 8.3 | ✅ Dikunci (P0-1..P0-6, P1) | Setiap slice |
| Q8 | Format export e-Report PBF/SIPNAP dan e-Faktur Coretax pada Bagian 17 adalah pemetaan internal best practice, **bukan kontrak format yang stabil**; wajib diverifikasi ulang terhadap regulasi & template/XSD resmi terbaru tepat sebelum S5.2 dan S6.3 dimulai | ✅ Dikunci | S5.2, S6.3 |
| Q9 | Urutan bebas-siklus Fase 2–5: `S2.0` (skema ledger matematis) & `S2.0b` (QMS Core) → `S2.2` (Goods receipt & QC gate) → `S3.1` (Opening inventory & rekonsiliasi) → `S3.4` (Cold-chain lokasi×waktu) → `S4.0` (Surat pesanan ber-kuota & skema Minimal AR) → `S4.1` (SO) → `S4.2` (DO Dispatch dengan revalidasi) → `S4.3` (Sales invoice & Minimal AR) → `S5.0` (QMS Extended) | ✅ Dikunci (P0-1..P0-4) | Fase 2–5 |
| Q10 | Akun super admin awal dibuat dari environment (`SEED_ADMIN_USERNAME`/`SEED_ADMIN_PASSWORD` pada `.env`), di-hash Argon2id saat seed, tanpa password baku di kode; pengerjaan pertama **memulai slice S0.1 saja lalu berhenti untuk review** | ✅ Dikunci — **S0.1 GO** | S0.3 (seed), S0.1 (mulai) |

**Keputusan pemilik produk/APJ yang dicatat eksplisit sebagai gerbang sebelum fase terkait (tidak menghalangi S0.1):**

1. **Metode costing finansial persediaan (D21 — Moving Average vs FIFO, terpisah dari FEFO fisik):** wajib dikunci secara tertulis oleh pemilik produk/finance sebelum migration inventory bernilai dan sebelum Fase 6 dimulai.
2. **Konfirmasi peristiwa hukum penyaluran dengan APJ (P0-4):** sebelum `S4.2` dan `S5.2` dibangun, konfirmasi bersama APJ apakah tanggal penyaluran pada laporan bulanan produk khusus mengacu pada tanggal `dispatched_in_transit` (penyerahan dari gudang PBF) atau tanggal `customer_received`, sementara validasi kepatuhan tetap wajib aktif pada kedua gerbang (SO Approval & DO Dispatch).

### 15.4 Checklist Gerbang Sebelum Coding & Status Kesiapan per Aktivitas

Seluruh temuan review Putaran 1 dan Putaran 2 (6 P0 + 8 P1) telah diselesaikan di dalam spesifikasi ini:

- [x] **1. Regulatory Matrix & Cakupan Usaha (`P0-5`, `P0-6`):** Permenkes 3/2015 dicabut penuh oleh Permenkes 5/2023; **PerBPOM 20/2025 tetap dicatat aktif** untuk ketentuan standar teknis CDOB yang tidak dicabut, sedangkan **PerBPOM 16/2026** (berlaku 29 Sep 2026) mengatur sertifikasi CPOB/CDOB dan Pasal 98 huruf c hanya mencabut sebagian PerBPOM 20/2025; entitas `business_activities` memisahkan cakupan PBF Obat, PBF Cabang, PBF Bahan Obat, Alkes, PKRT, Kosmetik, dan OBA/Suplemen (Bagian 4.1, 4.2, 4.7, 7.2, 17.2).
- [x] **2. QMS Core vs QMS Extended & Pemisahan Disposisi dari CAPA (`P0-1`, `P1`):** QMS dipecah menjadi **QMS Core (`S2.0b` di Fase 2)** dan **QMS Extended (`S5.0` di Fase 5)** sehingga tidak ada siklus dengan `S3.4` maupun `S4.2`; `quality_dispositions` dipisahkan dari penyelesaian `capa_records` (Bagian 3.1, 7.7, 8.2, 9.3, 12).
- [x] **3. Model Matematis Stok, Reservasi, Custody & Opening Inventory (`P0-2`, `P1`):** pemisahan tabel `stock_balances` (fisik on-hand), `stock_reservations` (`reserved_qty`, `picked_qty`), dan `shipment_items` (`dispatched_qty`, `customer_received_qty`, `delivery_returned_qty`) dengan rumus eksplisit $\text{ATP} = \text{ReleasedOnHand} - \text{Reserved} - \text{Picked} \ge 0$ dan $\text{InTransit} = \text{Dispatched} - \text{Received} - \text{Returned} \ge 0$, ditambah dokumen `opening_inventory_documents` (Bagian 4.3, 7.4, 8.1–8.3, 14.4).
- [x] **4. Konsistensi Plafon Kredit & Minimal Operational AR di Rilis 1 (`P0-3`):** Rilis 1 (`S4.0`/`S4.3`) menyertakan `opening_ar_balances`, `accounts_receivable`, `payments`, dan `payment_allocations` sehingga kontrol kredit $\text{UnpaidAR} + \text{BindingSO} \le \text{CreditLimit}$ bekerja di atas data piutang dan pembayaran nyata (Bagian 2, 3.3, 5 D22, 7.5, 12).
- [x] **5. Revalidasi Kepatuhan Saat DO Dispatch & Penguncian Kuota Surat Pesanan (`P0-4`, `P1`):** kepatuhan divalidasi pada Gerbang 1 (SO Approval → `so_compliance_snapshot`) **dan** Gerbang 2 (DO Dispatch pada tanggal aktual kirim → `dispatch_compliance_snapshot`); `customer_order_letter_items` mengunci `allocated_qty <= ordered_qty` dengan `SELECT ... FOR UPDATE` (Bagian 4.4, 4.5, 6.4 C, 7.5, 8.3, 14.3).
- [x] **6. Cold-Chain Histori Lokasi×Waktu & Fail-Safe Sensor (`P1`):** `batch_location_history(entered_at, exited_at)` dipotongkan otomatis dengan `temperature_excursions(start_at, end_at)` untuk mengkarantina batch terpapar; dilengkapi aturan sensor offline, data gap, blokir kalibrasi kedaluwarsa, dan fallback manual teraudit (Bagian 4.3, 7.4, 8.1, 10, 14.3).
- [x] **7. FEFO Fisik vs Costing Finansial & Three-Way Matching AP (`P1`):** pemisahan tegas antara FEFO fisik dan costing finansial D21 (Moving Average/FIFO), serta penambahan `supplier_invoices` dengan *three-way matching* (PO ↔ GR/QC ↔ Invoice) di Fase 6 (Bagian 3.3, 5 D21, 7.9, 8.2, 12).
- [x] **8. Security, Concurrency, Idempotency & Audit Tahan DBA (`P1`):** pemisahan role DB + rantai hash kriptografis (`prev_hash`, `entry_hash`) + ekspor `audit_checkpoints` ke arsip WORM eksternal, refresh token rotation/reuse detection, MFA, maker-checker, job queue `SKIP LOCKED`/dead-letter, private upload + malware scan, dan backup terenkripsi + PITR (Bagian 6.4 C–D, 7.1, 10).
- [x] **9. Architecture & Layering:** arah dependensi Hexagonal/Clean (`Handler → Application/Use Case → Domain`, port di dalam, adapter SQLx/file/job di luar) (Bagian 5 D14, 6.4 A, 11.2).
- [x] **10. Validation & Mathematical Reconciliation Plan:** 6 kasus negatif + 14 skenario wajib review Putaran 1 & 2 (total 20 skenario di Bagian 14.3) + uji rekonsiliasi matematis otomatis (Bagian 14.4).

**Status kesiapan implementasi per aktivitas (mengikat pelaksana):**

| Aktivitas / Slice | Status Kesiapan | Syarat / Gerbang |
|---|---|---|
| **S0.1 Bootstrap proyek** | ✅ **Selesai** | Inisialisasi Cargo, konfigurasi, struktur folder Bagian 6.2, PostgreSQL Docker Compose, SQLx pool, `.env.example`, dan health check |
| **S0.2 Kerangka API** | ✅ **Selesai (direview)** | Router Axum, kontrak port/adapter Bagian 6.4 A (domain tanpa dependensi SQLx/Axum), middleware request-id/logging/error handler, format response & error Bagian 9.1, OpenAPI + Swagger UI non-prod |
| **S0.3 IAM & Security** | ✅ **Selesai** | Refresh token hash/rotation/reuse detection, MFA peran risiko tinggi, `approval_matrices`, `idempotency_records`, rate limit auth, dan `audit_logs` berantai hash (`prev_hash`, `entry_hash`) + `audit_checkpoints` |
| **S0.3.1 Security Hardening (korektif review)** | 🟡 **Selesai — menunggu review** | Scope cabang/gudang di service, role grant matrix, audit atomik dengan mutasi, sesi `session_version`, refresh rotation atomik, MFA secret terenkripsi + challenge one-time, maker role, role aktif, audit scope cabang, idempotency HMAC + lease, DB role runtime/migrator, signed checkpoint, uji integrasi negatif |
| **S0.4 & Fase 1 (S1.1–S1.3)** | 🟡 **HOLD** — Tunggu S0.3.1 direview | Skema migrasi wajib memuat `companies`, `branches`, `business_activities`, `facility_licenses`, `cdob_certificates`, `apj_assignments`, `product_regulatory_profiles`, base UOM + presisi, `supplier_licenses`, dan `customer_licenses` |
| **Fase 2–4 (S2.0–S4.4)** | 🟡 **HOLD** — Tunggu Fase 1 direview | Wajib mengikuti urutan bebas-siklus `S2.0 → S2.0b (QMS Core) → S2.1 (PO) → S2.2 → S3.1 (Opening Inventory) → S3.4 (Cold-Chain Lokasi×Waktu) → S4.0 (SP ber-kuota & Minimal AR) → S4.1 → S4.2 (Revalidasi Dispatch) → S4.3` |
| **Fase 5 (S5.0–S5.2)** | 🟡 **HOLD** — Tunggu Fase 4 & verifikasi regulasi primer | Membangun QMS Extended (`S5.0`), buku stok khusus (`S5.1`), dan memverifikasi teks primer PerBPOM 20/2025 + PerBPOM 16/2026 & template e-Report PBF/SIPNAP terbaru sebelum `S5.2` |
| **Fase 6 (S6.1–S6.3)** | 🔴 **HOLD** — Tunggu Rilis 1 & keputusan costing D21 | Pemilik produk wajib mengunci pilihan Moving Average atau FIFO pada D21 serta memverifikasi template XML Coretax terbaru sebelum `S6.3` |

---

## 16. Glosarium

| Istilah | Arti |
|---|---|
| PBF | Pedagang Besar Farmasi — distributor sediaan farmasi berizin Kemenkes |
| APJ | Apoteker Penanggung Jawab cabang/fasilitas PBF |
| CDOB | Cara Distribusi Obat yang Baik — standar mutu distribusi farmasi (setara GDP) |
| QMS | Quality Management System — sistem manajemen mutu penyelenggaraan CDOB (dibagi menjadi QMS Core & QMS Extended) |
| CAPA | Corrective and Preventive Action — tindakan korektif dan pencegahan jangka panjang atas penyimpangan/temuan |
| Quality Disposition | Keputusan tertulis APJ atas status batch yang dikarantina (`released`, `rejected`, atau pemusnahan), terpisah dari penutupan proyek CAPA |
| ATP | Available to Promise — stok layak yang siap dialokasikan ke pesanan baru ($\text{ReleasedOnHand} - \text{Reserved} - \text{Picked}$) |
| NIE | Nomor Izin Edar produk dari BPOM |
| SIPA | Surat Izin Praktik Apoteker |
| FEFO | First Expired, First Out — aturan fisik gudang mengeluarkan batch dengan ED terdekat lebih dulu (terpisah dari metode costing finansial FIFO/Moving Average) |
| ED | Expiry Date, tanggal kedaluwarsa |
| Batch | Kelompok produksi produk (`product_batches`) dengan nomor batch, pabrik, & ED yang sama |
| QC | Quality Control — pemeriksaan mutu saat penerimaan/retur sebagai gerbang pelepasan stok dari karantina |
| DO | Delivery Order / surat jalan |
| SO / PO | Sales Order / Purchase Order |
| PR | Purchase Requisition — permintaan pengadaan |
| Three-Way Matching | Pencocokan tiga arah antara Purchase Order, Goods Receipt/QC, dan Supplier Invoice sebelum pengakuan hutang dagang (AP) |
| SIPNAP / e-Report PBF | Sistem pelaporan elektronik narkotika, psikotropika, dan prekursor farmasi Kemenkes |
| AP / AR | Accounts Payable (hutang) / Accounts Receivable (piutang) |
| CoA | Chart of Accounts — bagan akun akuntansi |
| Principal | Pemilik merek/pabrik yang menunjuk distributor |
| Cold-chain | Rantai dingin: produk wajib suhu terkendali (mis. 2–8°C) dengan pemantauan berkelanjutan & pelacakan histori lokasi×waktu |

---

## 17. Lampiran — Contoh Format Export Best Practice

> Lampiran ini adalah **contoh pemetaan internal best practice**, **bukan kontrak format yang stabil** dan bukan salinan formulir resmi. Seluruh data pada contoh adalah **data fiktif/sintetis**. Sesuai Matriks Regulasi Bagian 4.7 dan Q8, format pelaporan pemerintah (termasuk penyesuaian e-Report PBF dan template XML Coretax DJP) dapat berubah sewaktu-waktu: sebelum S5.2 dan S6.3 diimplementasikan, pelaksana **wajib** mengunduh template/XSD resmi terbaru dari sumber primer di Bagian 17.4 dan menyesuaikan lapisan mapper tanpa merombak struktur ledger/dokumen internal.

### 17.1 Prinsip Umum Export (berlaku untuk semua format)

1. Export dihasilkan dari ledger & dokumen final (`completed`/`issued`), tidak pernah dari data draft.
2. Setiap berkas export memiliki header metadata (perusahaan, cabang, `business_activities`, APJ aktif, periode, versi aturan `regulatory_rules`, waktu generate, pembuat, hash file) pada tabel jejak `compliance_exports`/`report_exports`, walaupun tidak seluruh metadata masuk ke dalam berkas yang diunggah.
3. Angka memakai titik sebagai pemisah desimal pada berkas mesin (CSV/XML) tanpa pemisah ribuan; tanggal pada berkas mesin mengikuti format yang disyaratkan penerima (lihat per format).
4. Satu periode export dapat dihasilkan ulang; setiap penghasilan ulang membuat jejak baru dan tidak menimpa jejak sebelumnya.
5. Berkas untuk manusia (rekap manajemen) memakai XLSX/PDF; berkas untuk diunggah ke sistem pemerintah memakai persis format penerima (CSV terstruktur/XML) yang berlaku pada tanggal implementasi slice.

### 17.2 Contoh A — Laporan Produk Khusus (Narkotika, Psikotropika, Prekursor) untuk SIPNAP / e-Report PBF

**Dasar regulasi aktif (mengikuti Matriks Bagian 4.7):**
- **Permenkes No. 5 Tahun 2023** tentang Narkotika, Psikotropika, dan Prekursor Farmasi (yang **mencabut penuh Permenkes No. 3 Tahun 2015**): mengatur bahwa surat pesanan narkotika hanya dapat digunakan untuk 1 (satu) jenis narkotika, surat pesanan psikotropika atau prekursor farmasi dapat digunakan untuk 1 (satu) atau beberapa jenis psikotropika/prekursor, ketiga surat pesanan tersebut harus terpisah dari pesanan barang lain, serta wajib dilakukan pelaporan bulanan penerimaan dan penyaluran paling lambat **tanggal 10 bulan berikutnya**.
- **Permenkes No. 11 Tahun 2025** tentang standar kegiatan usaha PBF: mengatur tanggung jawab APJ, sertifikat CDOB, izin khusus, cakupan kegiatan usaha, serta kualifikasi pemasok dan penerima distribusi.
- **PerBPOM No. 20 Tahun 2025** tentang Standar CDOB & **PerBPOM No. 16 Tahun 2026** tentang Sertifikasi CPOB dan CDOB (berlaku 29 September 2026): **PerBPOM 20/2025 tetap berlaku** untuk standar teknis operasional CDOB sepanjang tidak dicabut, sedangkan **PerBPOM 16/2026** mengatur tata cara sertifikasi CPOB/CDOB (termasuk pembedaan PBF, PBF Cabang, dan PBF Bahan Obat) dan melalui Pasal 98 huruf c hanya mencabut PerBPOM 20/2025 sepanjang mengatur penerapan standar CDOB oleh Fasilitas Pengelolaan Kefarmasian yang dapat dibuktikan dengan Sertifikat CDOB.
- **Status format pelaporan:** sehubungan dengan adanya pengumuman penyesuaian format pelaporan e-Report PBF (November 2026), tabel di bawah ini ditetapkan sebagai **kontrak data internal** yang memuat seluruh atribut wajib menurut Permenkes 5/2023 (penerimaan, penyaluran, nomor dokumen, sumber/tujuan, nomor batch, dan tanggal kedaluwarsa), sedangkan tata letak kolom file unggah aktual wajib dicocokkan ulang tepat sebelum S5.2 dibangun.

**Frekuensi & batas waktu:** bulanan, wajib disampaikan paling lambat tanggal 10 bulan berikutnya; sistem menandai periode yang belum diexport sebagai tugas prioritas APJ.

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
| `unit` | Satuan terkecil pelaporan (base UOM) | `product_units` (satuan dasar) |
| `opening_stock` | Persediaan awal periode | Agregasi `stock_ledger` sebelum periode |
| `received_qty` | Total penerimaan periode (lolos QC/`quarantine` tercatat terpisah sesuai ketentuan) | Ledger periode berjalan |
| `distributed_qty` | Total penyaluran periode | Ledger penyaluran periode berjalan |
| `destroyed_qty` | Total pemusnahan periode | `destruction_records` |
| `closing_stock` | Persediaan akhir (= awal + diterima − disalurkan − dimusnahkan ± adjustment teraudit) | Agregasi ledger |
| `batch_details` | Rincian `batch_no` & `expiry_date` stok akhir (pada lampiran detail) | `stock_balances` + `product_batches` |

**Contoh isi (sintetis, CSV rekap internal — bukan kontrak format unggah SIPNAP/e-Report PBF):**

```csv
period,warehouse_code,controlled_category,product_code,product_name,dosage_form,strength,unit,opening_stock,received_qty,distributed_qty,destroyed_qty,closing_stock
2026-01,JKT-01,PSYCHOTROPIC,PSY-ALP-05,Alprazolam 0.5 mg,tablet,0.5 mg,tablet,1200,2000,1800,0,1400
2026-01,JKT-01,NARCOTIC,NAR-MOR-10,Morphine HCl 10 mg,tablet,10 mg,tablet,300,0,120,0,180
```

**Struktur detail penerimaan & penyaluran per transaksi (wajib menurut Permenkes 5/2023 untuk memuat nomor dokumen, sumber/tujuan, nomor batch, dan kedaluwarsa):**

| Kolom | Arti |
|---|---|
| `transaction_type` | `RECEIPT` (penerimaan) atau `DISTRIBUTION` (penyaluran) |
| `document_number` / `document_date` | Nomor & tanggal dokumen penerimaan (Goods Receipt/Faktur Supplier) atau penyaluran (Delivery Order) |
| `order_letter_number` / `order_letter_date` | Nomor & tanggal surat pesanan khusus (`customer_order_letters` atau SP pengadaan PBF) |
| `partner_name` / `partner_license_number` | Nama & nomor izin sumber (pemasok/principal) atau tujuan (fasilitas penerima, dari `dispatch_compliance_snapshot`) |
| `product_code`, `batch_number`, `expiry_date` | Produk, nomor batch (`product_batches.batch_no`), dan tanggal kedaluwarsa (`product_batches.expiry_date`) |
| `quantity`, `unit` | Jumlah diterima/disalurkan dalam satuan dasar |
| `authorizing_apj_name` / `authorizing_apj_sipa` | Nama & SIPA APJ cabang yang bertanggung jawab saat pengiriman (dari `dispatch_compliance_snapshot`) |

Catatan implementasi S5.2: berkas unggah mengikuti persis template e-Report PBF/SIPNAP yang berlaku pada saat slice dikerjakan; kedua struktur di atas memastikan seluruh data sumber sudah tersedia secara lengkap di database sejak Fase 2–4.

### 17.3 Contoh B — e-Faktur: Coretax XML (utama) + Rekap Internal CSV

**Temuan riset & status format tidak stabil:** format CSV warisan e-Faktur Desktop (baris `FK`/`OF`) **tidak lagi menjadi format impor yang berlaku**. Sejak Coretax berjalan (1 Januari 2025), DJP mengubah format impor menjadi XML dan menyediakan template XML beserta converter resmi di pajak.go.id (sumber primer Bagian 17.4). Ketentuan penerbitan faktur pada era Coretax mengikuti PER-11/PJ/2025 (berlaku 22 Mei 2025): nomor faktur 17 digit diterbitkan otomatis oleh DJP saat faktur berhasil diunggah & ditandatangani elektronik (2 digit kode transaksi + 2 digit kode status + 13 digit serial DJP), NPWP memakai 16 digit (NIK untuk orang pribadi; NPWP lama 15 digit diberi awalan `0`), dan batas unggah faktur keluaran adalah tanggal 20 bulan berikutnya. Karena template/XSD Coretax DJP dapat diperbarui sewaktu-waktu oleh DJP, struktur XML di bawah ini **bukan spesifikasi permanen** dan wajib diverifikasi ulang terhadap XSD DJP terbaru tepat sebelum S6.3 dimulai.

**Konsekuensi desain untuk S6.3 (wajib, selaras pemisahan entitas Bagian 3.3):**

- Faktur pajak disimpan pada entitas terpisah `tax_invoices` yang merujuk ke `sales_invoices` (tagihan komersial), bukan digabung dalam satu tabel faktur.
- Kolom `tax_invoice_number` pada `tax_invoices` disimpan sebagai teks, boleh kosong saat status `draft`/`exported_coretax`, dan diisi dari hasil Coretax setelah unggah berhasil (`number_assigned`); sistem dilarang mengarang nomor seri faktur pajak sendiri.
- NPWP customer & perusahaan disimpan & divalidasi sebagai teks 16 digit tanpa pemisah; dilarang menyimpan sebagai tipe numerik.
- Export utama: satu berkas XML `TaxInvoiceBulk` berisi banyak `TaxInvoice` (satu per faktur pajak). Export pendamping: rekap CSV internal untuk rekonsiliasi finance (bukan untuk diunggah).

**Struktur XML (ilustrasi pemetaan awal — wajib dicocokkan ke template XSD resmi DJP terbaru saat S6.3 diimplementasikan):**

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

Satu baris per detail faktur dengan kolom: `sales_invoice_number, tax_invoice_number, invoice_date, tax_period, customer_npwp, customer_name, product_code, product_name, unit_price, quantity, line_total, line_taxable_base (DPP), line_vat (PPN), invoice_taxable_base, invoice_vat`. Sebagai referensi historis, format warisan e-Faktur Desktop memakai 16 field header `FK` + 9 field detail `OF` per faktur (bentuk PER-24/PJ/2019); bentuk itu dipertahankan hanya sebagai referensi pemetaan bila aplikasi pendamping masih memerlukannya, dan tidak boleh dianggap sebagai format unggah Coretax.

### 17.4 Sumber Primer & Riset Regulasi (Wajib Diverifikasi Ulang Sebelum S5.2 & S6.3)

- JDIH Kementerian Kesehatan / BPK — **Permenkes No. 5 Tahun 2023** tentang Narkotika, Psikotropika, dan Prekursor Farmasi (mencabut penuh Permenkes No. 3 Tahun 2015) & **Permenkes No. 11 Tahun 2025** tentang standar kegiatan usaha PBF.
- JDIH BPOM — **PerBPOM No. 20 Tahun 2025** tentang Standar CDOB (tetap berlaku untuk ketentuan standar teknis CDOB yang tidak dicabut) & **PerBPOM No. 16 Tahun 2026** tentang Sertifikasi CPOB dan CDOB (berlaku 29 September 2026; Pasal 98 huruf c mencabut PerBPOM 20/2025 hanya sepanjang mengatur penerapan standar CDOB oleh Fasilitas Pengelolaan Kefarmasian yang dapat dibuktikan dengan Sertifikat CDOB).
- Kementerian Kesehatan — laman layanan Informasi Farmasi dan Alat Kesehatan (SIPNAP & e-Report PBF Ditjen Kefarmasian dan Alat Kesehatan): https://kemkes.go.id/eng/layanan/pharmaceuticals-and-medical-devices-information
- Aplikasi SIPNAP Kemenkes: https://sipnap.kemkes.go.id/
- Direktorat Jenderal Pajak — Template XML dan Converter Excel ke XML Coretax (pernyataan resmi perubahan format impor CSV → XML beserta template faktur keluaran): https://www.pajak.go.id/en/get-to-know-coretax/annual-tax-return/xml-template
- Ringkasan teknis Coretax untuk pengembang ERP (NPWP 16 digit, nomor faktur 17 digit otomatis menurut PER-11/PJ/2025, impor XML): https://www.matthewswong.com/en/blog/coretax-djp-tax-integration-indonesia-developer/
- Referensi struktur warisan e-Faktur CSV `FK`/`OF` (16 + 9 field, bentuk PER-24/PJ/2019) pada dokumentasi crate `backbone-l10n`: https://docs.rs/backbone-l10n/latest/backbone_l10n/

---

*Dokumen ini telah menyelesaikan revisi final Putaran 2 (seluruh temuan P0-1..P0-6 dan P1 ditutup). Sesuai Bagian 15.4, S0.1–S0.3 dan slice korektif S0.3.1 telah selesai dan menunggu review; S0.4 dan fase berikutnya mengikuti gerbang review pada Bagian 15.4.*
