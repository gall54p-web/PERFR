# PerfMan — Windows Performance Management · Rust

**Native Windows Performance Management** satu file `.exe` dari Rust, dibuat agar PC Windows 10 Pro (64-bit) **tidak lag saat Anda membuka banyak aplikasi sekaligus plus file Excel berat, setiap hari, berjam-jam**.

Tidak ada driver. Tidak menyentuh registry. Tidak mematikan proses apa pun. Semuanya memakai API resmi Win32: `SetPriorityClass`, `SetProcessAffinityMask`, dan `EmptyWorkingSet` — teknik yang sama dengan Task Manager / Sysinternals, bukan "RAM booster" mitos.

## Arsitektur: satu exe, dua peran

| Peran | Apa yang dilakukan |
|---|---|
| **DAEMON** (`perfman daemon`) | **Pengoptimal latar belakang.** Jalan tersembunyi tanpa jendela, dengan hak tertinggi (Administrator), dipasang SEKALI lewat `scripts\install-task.bat` lalu otomatis hidup tiap login. Ia yang bekerja: guard RAM, auto-prioritas, affinity. |
| **MONITOR** (`perfman` / double-click) | **Tampilan pemantau live.** Murni memantau: grafik CPU vs RAM live + CPU/RAM sistem + status daemon (pid, uptime, guard, total RAM yang dibebaskan) + riwayat aksinya. Tidak pernah mengubah apa pun. |
| **WEB** (`perfman web` / `MULAI-WEB.bat`) | **Dashboard dari HP/iPhone (v0.4.0).** Optimasi + pemantauan dalam satu sesi tanpa jendela: CPU per-core, RAM, disk, suhu, jaringan, proses terberat, grafik 60 menit — dibuka dari browser HP lewat Wi-Fi lokal atau dari mana saja via tunnel Cloudflare, plus notifikasi Telegram. |

Daemon menulis ringkasannya ke `%APPDATA%\perfman-rs\daemon.state` setiap siklus; monitor membaca file itu. Jadi Anda bisa membuka/menutup monitor kapan saja tanpa mengganggu optimasi.

---

## Kenapa PC bisa lag saat multitasking berat?

| Penyebab | Yang terjadi | Solusi PerfMan |
|---|---|---|
| **RAM hampir habis** | Windows sibuk memindahkan halaman memori ke disk (paging) — semua aplikasi terasa lambat | **SISTEM GUARD RAM**: otomatis membebaskan working set proses rakus saat RAM mepet |
| **Prioritas rata** | OneDrive, browser background, indexer, chat berbagi CPU dengan prioritas yang sama seperti Excel yang sedang Anda pakai | **Auto-prioritas**: aplikasi di depan otomatis naik ke *High*, background turun ke *Below Normal* |
| **Berebut core** | Proses background menyebar ke semua core, Excel yang berat harus antre | **CPU affinity**: proses background dikunci ke core terakhir, core terdepan bebas untuk aplikasi utama |

## Fitur

- **DASHBOARD WEB DARI HP (baru v0.4.0)** — `perfman web --internet` / `MULAI-WEB.bat`: halaman mobile ringan (CPU per-core, RAM, disk, suhu, kecepatan jaringan, 10 proses terberat, grafik CPU vs RAM 60 menit) + optimasi berjalan bersamaan; PIN opsional; tunnel Cloudflare otomatis dikelola (unduh, buat-ulang, segarkan salinan lama); alamat dikirim ke bot Telegram.
- **GUARD RAM SADAR APLIKASI BERAT (baru v0.4.0)** — saat aplikasi yang sedang dipakai (mis. EXCEL dengan file besar) memakai RAM ≥ 800 MB, guard otomatis lebih peka (pemicu +5%) dan mem-trim lebih banyak proses background — PC tetap responsif justru saat Anda sedang bekerja.
- **GRAFIK CPU vs RAM live (v0.3.0)** — perekam kondisi sistem bergaya Task Manager: dua garis (CPU cyan, RAM kuning) digambar tiap detik di monitor dengan jendela 2 menit, plus rata-rata & maksimum jendela di judul grafik. Dashboard punya grafik yang sama (jendela 10 menit); tombol `M` menampilkan/menyembunyikannya.
- **Daemon latar belakang penuh akses** — dipasang Task Scheduler dengan `RunLevel Highest` (Administrator), jendela tersembunyi via launcher VBS, anti dobel, tanpa batas waktu 72 jam, auto-restart bila gagal.
- **Monitor live** — double-click `perfman.exe` langsung membuka pemantau: grafik CPU vs RAM, CPU/RAM, aplikasi aktif, status daemon, dan aksi terakhir daemon. Tekan `Q` untuk keluar.
- **SISTEM GUARD RAM** — *watermark* dua arah (pemicu < 15% bebas, pulih > 25%), cooldown, hysteresis, dan daftar proses terlindungi.
- **Auto-prioritas proses** — aplikasi yang sedang di depan otomatis di-boost; saat fokus pindah, aplikasi sebelumnya dikembalikan ke prioritas aturannya. Excel selalu dijaga *High* lewat aturan default.
- **CPU affinity untuk background** — kunci browser/chat/OneDrive ke N core terakhir (opsional, default nonaktif).
- **Aturan per aplikasi (TOML)** — tambah/ubah aturan tanpa ngoding: `chrome.exe = "below_normal"`, dsb.
- **Dashboard TUI live** — ala Task Manager di terminal, dengan tombol aksi langsung (trim/boost/calm/guard).
- **100% native Rust**, satu binary statis ~1 MB, tanpa runtime .NET/Python, jalan juga di Windows 11.

## Instalasi

### Cara 1 — Unduh paket siap pakai dari Releases (paling cepat)

1. Buka menu **Releases** repo ini (panel kanan), atau langsung:
   https://github.com/gall54p-web/PERFR/releases
2. Unduh `perfman-v0.5.0-windows-x64.zip` — hasil build otomatis resmi
   GitHub Actions di Windows asli — lalu ekstrak.
3. Letakkan isinya di folder tetap, misal `C:\Tools\PerfMan\`.
4. Verifikasi: `certutil -hashfile perfman.exe SHA256` dan cocokkan
   dengan `SHA256SUMS.txt` dari release yang sama.
5. **Aktifkan optimasi latar belakang SEKALI**: klik kanan
   `scripts\install-task.bat` → **Run as administrator** (memasang daemon
   tersembunyi + hak penuh; berlaku juga di login berikutnya).
6. Buka kapan pun butuh: klik ganda `perfman.exe` → monitor live.

*(Alternatif: artifact run CI di tab Actions — unduh perlu login GitHub)*

### Cara 2 — Build sendiri

Butuh [Rust](https://rustup.rs) terpasang:

```powershell
git clone https://github.com/gall54p-web/PERFR.git
cd PERFR
cargo build --release
# hasil: target\release\perfman.exe
```

> **SmartScreen/Defender** mungkin memperingatkan `.exe` tanpa tanda tangan digital — pilih *More info → Run anyway*, atau build sendiri agar yakin.

## Mulai cepat

```powershell
scripts\install-task.bat   # (klik kanan > Run as administrator) pasang daemon - SEKALI
perfman                    # atau double-click perfman.exe -> MONITOR live (Q keluar)
perfman optimize           # optimasi manual sekali jalan (bila tanpa daemon)
```

Daemon yang terpasang otomatis menjaga PC tiap 5 detik di latar belakang — tanpa jendela, tanpa ikon, tanpa yang perlu Anda klik. Untuk berhenti: `scripts\uninstall-task.bat`.

`.exe` tidak mau jalan? Buka **`TROUBLESHOOTING.txt`** — daftar gejala dan solusinya, urut dari yang paling sering (SmartScreen, antivirus, double-click yang hanya "kedip", daemon tidak jalan, dll.).

## Daftar perintah

| Perintah | Fungsi |
|---|---|
| `perfman` / `perfman monitor` | **MONITOR live** (default saat double-click): grafik CPU vs RAM + CPU/RAM + status + riwayat aksi daemon. `Q` keluar |
| `perfman daemon [-i detik]` | **Pengoptimal latar belakang** — biasanya dipasang lewat `install-task.bat`, bukan dijalankan manual |
| `perfman status` | Ringkasan sekali jalan: CPU/RAM + 15 proses teratas berdasarkan RAM |
| `perfman optimize` | Satu siklus penuh manual: aturan + boost foreground + affinity + guard. Tambah `--force` untuk paksa trim |
| `perfman watch [-i detik]` | Mode pemantau lama: optimasi berulang DI JENDELA TERLIHAT (`Ctrl+C` berhenti) |
| `perfman trim [-n N]` | Bebaskan RAM sekarang: trim N proses teratas (default dari config) |
| `perfman boost <pid\|nama>` | Naikkan proses ke *High* — mis. `perfman boost excel` |
| `perfman calm <pid\|nama>` | Turunkan ke *Below Normal* + trim memorinya — mis. `perfman calm chrome` |
| `perfman rules` | Tampilkan config aktif, aturan, dan daftar terlindungi |
| `perfman init` | Tulis file config default ke `%APPDATA%\perfman-rs\perfman.toml` (`--stdout` untuk cetak) |
| `perfman dashboard` | Dashboard TUI interaktif: `T` trim, `B` boost, `C` calm, `G` guard, `M` grafik CPU vs RAM on/off, `1/2/3` urut, `Q` keluar |
| `perfman web [--port P] [--pin PIN] [--internet] [--no-optimize]` | **Dashboard web untuk HP** + optimasi berjalan bersamaan; `--background` jalan tanpa jendela; `--stop` menghentikan; `--telegram-test` tes notifikasi |

## Konfigurasi (TOML)

`perfman init` membuat file lengkap beranotasi di `%APPDATA%\perfman-rs\perfman.toml`. Urutan pencarian: `--config` → `%APPDATA%\perfman-rs\perfman.toml` → di samping `perfman.exe` → folder kerja. Contoh isian (lihat juga `perfman.example.toml`):

```toml
interval_secs = 5      # jeda siklus daemon/watch (detik)

[foreground]
boost_enabled = true
boost_priority = "high"

[guard]
enabled     = true
low_pct     = 15      # pemicu: RAM bebas < 15%
high_pct    = 25      # pulih: RAM bebas > 25% agar guard siap lagi
top_n       = 6       # trim 6 proses teratas sekali aksi
cooldown_secs      = 30
min_working_set_mb = 150
fg_big_mb     = 800   # aplikasi di depan >= ini = "berat" (mis. Excel besar)
fg_margin_pct = 5     # guard lebih peka saat aplikasi berat (+5%)
fg_top_n      = 10    # trim lebih banyak background saat aplikasi berat

[web]
port = 8000           # port dashboard web
# pin = "123456"      # PIN pelindung dashboard (opsional)

[telegram]
token   = ""          # token bot dari @BotFather (kosong = mati)
chat_id = ""          # angka ID chat tujuan

[affinity]
enabled    = false
last_cores = 2
targets = ["chrome.exe", "msedge.exe", "onedrive.exe"]

[[rules]]
name     = "chrome.exe"
priority = "below_normal"

[[rules]]
name     = "excel.exe"
priority = "high"
```

Pilihan prioritas: `"idle"`, `"below_normal"`, `"normal"`, `"above_normal"`, `"high"` (jangan pakai realtime). Setelah mengubah config, jalankan ulang daemon (Task Scheduler → *PerfMan Daemon* → klik *Run* setelah *End*), atau jalankan ulang program; cek dengan `perfman rules`.

## Dashboard web dari HP (baru di v0.4.0)

Cara termudah: klik ganda **`MULAI-WEB.bat`** — program menyala di latar belakang TANPA jendela; alamat muncul di layar + `alamat_ip.txt` + pesan Telegram. Berhenti: `STOP-WEB.bat` (atau `perfman web --stop`).

- **Satu program, dua tugas**: mesin optimasi (aturan prioritas, boost aplikasi di depan, guard RAM) + server dashboard ringan — semua dalam satu exe Rust, tanpa Python.
- **Buka dari HP**: di Wi-Fi yang sama → `http://IP-PC:8000`; dari mana saja → `--internet` (tunnel gratis trycloudflare.com; cloudflared diunduh & dijaga otomatis, salinan lebih tua dari 120 hari otomatis disegarkan).
- **PIN**: `--pin 123456` (atau `pin` di `[web]` config) melindungi API dashboard.
- **Telegram**: isi `[telegram]` di perfman.toml (token dari @BotFather + chat_id) — alamat dikirim saat program dinyalakan (pesan pertama SEGERA berisi alamat lokal; alamat internet menyusul begitu tunnel siap) dan setiap alamat berubah.
- **Anti dobel**: bila daemon Task Scheduler sedang jalan, sesi web otomatis hanya memantau.
- **Pembaruan otomatis (v0.5.0)**: mode web mengecek repo ini (`version.txt`) 20 detik setelah dinyalakan lalu tiap 6 jam; bila ada versi baru, ia mengunduh `perfman.exe` dari rilis resmi, menyimpan cadangan `perfman.exe.lama`, mengganti file, lalu menjalankan ulang dirinya sendiri — pemberitahuan masuk ke Telegram.
- Di Linux/macOS dashboard ini juga berfungsi penuh (data dari /proc & hwmon) — berguna untuk uji/development.

## Pembaruan otomatis (v0.5.0)

Berjalan di mode web (`MULAI-WEB.bat` / `perfman web`), persis seperti program CekPC pendahulunya:

| Kapan | Apa yang dilakukan |
|---|---|
| 20 detik setelah dinyalakan, lalu **tiap 6 jam** | baca `version.txt` di repo `gall54p-web/PERFR` (raw GitHub + jsdelivr sebagai cadangan) |
| Bila versi repo lebih baru | unduh `perfman.exe` dari **rilis resmi GitHub** → periksa keabsahan (header PE + ukuran) → simpan lama sebagai `perfman.exe.lama` → ganti file → **jalankan ulang dirinya** dengan pengaturan yang sama (instance baru sabar menunggu port lepas) |
| Setiap pembaruan dipasang | pemberitahuan dikirim ke Telegram (bila diisi) |

- Mengembalikan versi lama: `STOP-WEB.bat` → hapus `perfman.exe` → ganti nama `perfman.exe.lama` menjadi `perfman.exe`.
- Rincian pemeriksaan ada di `web.log`; gagal unduh (mis. internet mati) tidak masalah — dicoba lagi 6 jam kemudian.
- Bagi pengembang: saat menerbitkan versi baru, naikkan `Cargo.toml` **dan** `version.txt` bersamaan (CI memakai `Cargo.toml`, updater membaca `version.txt`).

## Grafik CPU vs RAM (baru di v0.3.0)

Monitor dan dashboard kini punya "pita perekam" kondisi sistem bergaya tab Performance di Task Manager:

| Layar | Titik dicatat | Jendela grafik |
|---|---|---|
| **Monitor** (double-click) | tiap 1 detik | 120 titik = **2 menit** |
| **Dashboard** | tiap siklus (default 5 detik) | 120 titik = **10 menit** |

- Dua garis dalam satu sumbu 0–100%: **CPU (cyan)** dan **RAM terpakai (kuning)**; titik terbaru selalu di tepi kanan, jendela bergeser mulus.
- Judul grafik menampilkan statistik jendela: rata-rata & maksimum CPU dan RAM.
- Tombol `M` di dashboard menampilkan/menyembunyikan grafik bila ingin tabel proses lebih lapang.
- Implementasinya di `src/history.rs`: ring buffer murni + renderer chart yang dipakai bersama kedua layar, lengkap dengan unit test (termasuk test render) yang bisa dijalankan di semua OS.

## Cara kerja daemon latar belakang

1. `scripts\install-task.bat` (as Administrator) mendaftarkan tugas **"PerfMan Daemon"** di Task Scheduler: pemicu saat login Anda, aksi `wscript.exe` + `scripts\daemon-launcher.vbs` (supaya tidak ada jendela hitam sekejap), **RunLevel Highest** = akses penuh ke semua proses, tanpa batas waktu, anti dobel, auto-restart bila gagal.
2. Daemon (`perfman.exe daemon`) lalu berputar setiap `interval_secs`: menjalankan siklus engine penuh — aturan prioritas, boost aplikasi di depan, affinity, GUARD RAM — lalu menulis ringkasan ke `%APPDATA%\perfman-rs\daemon.state`.
3. Monitor membaca file itu dan menampilkan status daemon: pid, uptime, jumlah siklus, status guard, total RAM yang dibebaskan, dan 30 aksi terakhir.
4. Daemon menolak jalan dua kali (kunci PID di `daemon.lock`), jadi tugas yang dobel atau daemon manual + otomatis tidak akan bertabrakan.

## Cara kerja SISTEM GUARD RAM

1. Setiap siklus (default 5 detik), PerfMan memeriksa **persentase RAM bebas** (`GlobalMemoryStatusEx`).
2. Saat turun di bawah **15%** dan masa dingin sudah lewat, guard memilih **6 proses dengan working set terbesar** — dengan pengecualian keras: aplikasi yang sedang Anda pakai (foreground), proses di daftar terlindungi, PerfMan sendiri, dan proses di bawah 150 MB — lalu memanggil `EmptyWorkingSet` untuk masing-masing.
3. Halaman RAM yang dilepas masuk ke *standby list* Windows; kalau proses itu membutuhkannya lagi, OS otomatis memuat ulang. **Tidak ada proses yang dibunuh, tidak ada data yang hilang.**
4. Guard lalu menurunkan senjata dan baru siap lagi setelah RAM bebas pulih di atas **25%** (*hysteresis*) dan **cooldown 30 detik** terpenuhi — supaya tidak trim bolak-balik yang justru menambah kerja sistem.

## Keamanan — apa yang TIDAK dilakukan

- Tidak mematikan (kill) proses apa pun.
- Tidak menghapus file, service, atau registry.
- Tidak menyuntik DLL / driver / hook.
- Hanya tiga API Win32 resmi yang bisa dibalik kapan pun (Task Manager > *Set priority* > *Normal*).
- Monitor tidak mengubah apa pun sama sekali — murni tampilan.

## FAQ

**Bagaimana tahu daemon benar-benar jalan?** Klik ganda `perfman.exe` — panel *PENGOPTIMAL LATAR BELAKANG* harus tertulis `STATUS: JALAN - pid ...`. Bila belum terpasang: jalankan `scripts\install-task.bat` as Administrator.

**Kenapa tidak ada jendela/ikon daemon?** Memang begitu rancangannya: daemon tersembunyi supaya tidak mengganggu. Semua info ada di monitor; kontrol ada di Task Scheduler (*PerfMan Daemon*) dan `scripts\uninstall-task.bat`.

**Beberapa proses tertulis "akses ditolak"** — tanpa hak admin, proses terproteksi dilewati dengan aman. Pastikan daemon dipasang via `install-task.bat` as Administrator (RunLevel Highest).

**Apakah trim RAM merusak aplikasi?** Tidak. `EmptyWorkingSet` meminta proses melepas halaman yang jarang dipakai ke standby; aplikasi berjalan normal dan OS memuat ulang halaman saat dibutuhkan.

**Angka RAM bebas di PerfMan vs Task Manager?** PerfMan memakai *avail phys* (yang benar-benar siap dipakai). Task Manager menampilkan *available* yang sudah termasuk standby cache.

**Prioritas Excel *High* aman?** Aman — masih di bawah thread penting sistem. Yang tidak disarankan adalah *Realtime* (PerfMan tidak pernah menyeting realtime).

## Struktur kode

| Path | Isi |
|---|---|
| `src/daemon.rs` | Pengoptimal latar belakang: loop siklus, kunci anti-dobel, penulis state |
| `src/monitor.rs` | Monitor live (ratatui): grafik CPU vs RAM + baca `daemon.state`, tampilkan status |
| `src/history.rs` | Perekam deret waktu CPU/RAM (ring buffer) + renderer grafik untuk monitor & dashboard |
| `src/state.rs` | Format file `daemon.state` (jembatan daemon→monitor) + parser |
| `src/win/native.rs` | Semua pemanggilan Win32 (`windows` crate 0.59), `#[cfg(windows)]` |
| `src/win/fallback.rs` | Stub rapi untuk platform lain (build/test lintas OS) |
| `src/guard.rs` | Mesin GUARD RAM: watermark, hysteresis, pemilihan target |
| `src/engine.rs` | Siklus: aturan → boost foreground → affinity → guard |
| `src/process.rs` | Sampler proses + perhitungan CPU% (delta `GetProcessTimes`) |
| `src/config.rs` | Config TOML, default, validasi, `DEFAULT_TOML` |
| `src/tui.rs` | Dashboard ratatui (mode interaktif penuh) |
| `src/web.rs` | Mode web: kolektor data + dashboard HTML/JSON dari HP |
| `src/http.rs` | Server HTTP kecil (std::net) untuk dashboard web |
| `src/telegram.rs` | Notifikasi alamat ke bot Telegram |
| `src/tunnel.rs` | Pengelola cloudflared (unduh, watchdog, segarkan) |
| `src/sensors.rs` | Suhu: LibreHardwareMonitor (Windows) + hwmon (Linux) |
| `scripts/` | Pasang/copot daemon Task Scheduler + launcher VBS tersembunyi |

Menjalankan test: `cargo test` (logika murni jalan di semua OS — hysteresis guard, parsing config, format byte, mask affinity, format state daemon).

## Lisensi

[MIT](LICENSE) © 2026 perfman-rs contributors
