# PerfMan — Windows Performance Management · Rust

**Native Windows Performance Management** satu file `.exe` dari Rust, dibuat agar PC Windows 10 Pro (64-bit) **tidak lag saat Anda membuka banyak aplikasi sekaligus plus file Excel berat, setiap hari**.

Tidak ada driver. Tidak menyentuh registry. Tidak mematikan proses apa pun. Semuanya memakai API resmi Win32: `SetPriorityClass`, `SetProcessAffinityMask`, dan `EmptyWorkingSet` — teknik yang sama dengan Task Manager / Sysinternals, bukan "RAM booster" mitos.

---

## Kenapa PC bisa lag saat multitasking berat?

| Penyebab | Yang terjadi | Solusi PerfMan |
|---|---|---|
| **RAM hampir habis** | Windows sibuk memindahkan halaman memori ke disk (paging) — semua aplikasi terasa lambat | **Sistem GUARD RAM**: otomatis membebaskan working set proses rakus saat RAM mepet |
| **Prioritas rata** | OneDrive, browser background, indexer, chat berbagi CPU dengan prioritas yang sama seperti Excel yang sedang Anda pakai | **Auto-prioritas**: aplikasi di depan otomatis naik ke *High*, background turun ke *Below Normal* |
| **Berebut core** | Proses background menyebar ke semua core, Excel yang berat harus antre | **CPU affinity**: proses background dikunci ke core terakhir, core terdepan bebas untuk aplikasi utama |

## Fitur

- **SISTEM GUARD RAM** — penjaga RAM otomatis dengan *watermark* dua arah (pemicu < 15% bebas, pulih > 25%), cooldown, hysteresis, dan daftar proses terlindungi. Detail: [Cara kerja Guard RAM](#cara-kerja-sistem-guard-ram).
- **Auto-prioritas proses** — aplikasi yang sedang di depan (foreground) otomatis di-boost; saat fokus pindah, aplikasi sebelumnya dikembalikan ke prioritas aturannya. Excel selalu dijaga *High* lewat aturan default.
- **CPU affinity untuk background** — kunci browser/chat/OneDrive ke N core terakhir (opsional, default nonaktif).
- **Aturan per aplikasi (TOML)** — tambah/ubah aturan tanpa ngoding: `chrome.exe = "below_normal"`, dsb.
- **Dashboard TUI live** — ala Task Manager di terminal, dengan tombol aksi langsung (trim/boost/calm/guard).
- **100% native Rust**, satu binary statis ~1 MB, tanpa runtime .NET/Python, jalan juga di Windows 11.

## Instalasi

### Cara 1 — Unduh paket siap pakai dari Releases (paling cepat)

1. Buka menu **Releases** repo ini (panel kanan), atau langsung:
   https://github.com/gall54p-web/PERFR/releases
2. Unduh `perfman-v0.1.1-windows-x64.zip` — hasil build otomatis resmi
   GitHub Actions di Windows asli — lalu ekstrak.
3. Letakkan isinya di folder tetap, misal `C:\Tools\PerfMan\`.
4. Verifikasi: `certutil -hashfile perfman.exe SHA256` dan cocokkan
   dengan `SHA256SUMS.txt` dari release yang sama.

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
perfman status      # lihat kondisi CPU, RAM, proses teratas
perfman optimize    # optimasi sekali jalan
perfman watch       # MODE HARIAN: pemantau otomatis (biarkan berjalan)
perfman dashboard    # TUI live (tekan H untuk bantuan tombol)
```

Alternatif tanpa Command Prompt: klik ganda **`MULAI-SEKARANG.bat`** — menu interaktif lengkap. Sejak v0.1.1, double-click langsung ke `perfman.exe` juga aman (jendela otomatis ditahan, "Tekan Enter untuk menutup...").

`.exe` tidak mau jalan? Buka **`TROUBLESHOOTING.txt`** — daftar gejala dan solusinya, urut dari yang paling sering (SmartScreen, antivirus, double-click yang hanya "kedip", dll.).

Untuk pemakaian sehari-hari, tinggal pasang **auto-start sekali**:

```powershell
scripts\install-task.bat     # daftarkan tugas "PerfMan Watch" saat login
```

## Daftar perintah

| Perintah | Fungsi |
|---|---|
| `perfman status` | Ringkasan CPU/RAM + 15 proses teratas berdasarkan RAM |
| `perfman optimize` | Satu siklus penuh: aturan + boost foreground + affinity + guard. Tambah `--force` untuk paksa trim |
| `perfman watch [-i detik]` | Mode pemantau berulang (default 5 detik; `Ctrl+C` berhenti) |
| `perfman trim [-n N]` | Bebaskan RAM sekarang: trim N proses teratas (default dari config) |
| `perfman boost <pid\|nama>` | Naikkan proses ke *High* — mis. `perfman boost excel` |
| `perfman calm <pid\|nama>` | Turunkan ke *Below Normal* + trim memorinya — mis. `perfman calm chrome` |
| `perfman rules` | Tampilkan config aktif, aturan, dan daftar terlindungi |
| `perfman init` | Tulis file config default ke `%APPDATA%\perfman-rs\perfman.toml` (`--stdout` untuk cetak) |
| `perfman dashboard` | Dashboard TUI: `T` trim, `B` boost, `C` calm, `G` guard, `1/2/3` urut, `Q` keluar |

## Konfigurasi (TOML)

`perfman init` membuat file lengkap beranotasi di `%APPDATA%\perfman-rs\perfman.toml`. Urutan pencarian: `--config` → `%APPDATA%\perfman-rs\perfman.toml` → di samping `perfman.exe` → folder kerja. Contoh isian (lihat juga `perfman.example.toml`):

```toml
interval_secs = 5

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

Pilihan prioritas: `"idle"`, `"below_normal"`, `"normal"`, `"above_normal"`, `"high"` (jangan pakai realtime). Setelah mengubah config, jalankan ulang program; cek dengan `perfman rules`.

## Cara kerja SISTEM GUARD RAM

1. Setiap siklus (default 5 detik), PerfMan memeriksa **persentase RAM bebas** (`GlobalMemoryStatusEx`).
2. Saat turun di bawah **15%** dan masa dingin sudah lewat, guard memilih **6 proses dengan working set terbesar** — dengan pengecualian keras: aplikasi yang sedang Anda pakai (foreground), proses di daftar terlindungi, PerfMan sendiri, dan proses di bawah 150 MB — lalu memanggil `EmptyWorkingSet` untuk masing-masing.
3. Halaman RAM yang dilepas masuk ke *standby list* Windows; kalau proses itu membutuhkannya lagi, OS otomatis memuat ulang. **Tidak ada proses yang dibunuh, tidak ada data yang hilang.**
4. Guard lalu menurunkan senjata dan baru siap lagi setelah RAM bebas pulih di atas **25%** (*hysteresis*) dan **cooldown 30 detik** terpenuhi — supaya tidak trim bolak-balik yang justru menambah kerja sistem.

## Auto-start sehari-hari (Task Scheduler)

`scripts\install-task.bat` mendaftarkan tugas **"PerfMan Watch"**: berjalan otomatis saat login, `perfman watch` sebagai argumen, tanpa batas waktu (Task Scheduler default mematikan tugas setelah 72 jam — sudah dimatikan di script), dan mengabaikan instance ganda. Copot kapan saja lewat `scripts\uninstall-task.bat`.

Alternatif manual tanpa script: `Win+R` → `shell:startup` → buat shortcut ke `"C:\Tools\PerfMan\perfman.exe" watch`.

**Disarankan menjalankan sebagai Administrator** (Task Scheduler > klik kanan tugas > Run with highest privileges, atau properti shortcut > Run as administrator). Tanpa admin program tetap berfungsi, tetapi proses milik sistem seperti `SearchIndexer` hanya bisa diatur dengan hak penuh.

## Keamanan — apa yang TIDAK dilakukan

- Tidak mematikan (kill) proses apa pun.
- Tidak menghapus file, service, atau registry.
- Tidak menyuntik DLL / driver / hook.
- Hanya tiga API Win32 resmi yang bisa dibalik kapan pun (Task Manager > *Set priority* > *Normal*).

## FAQ

**Beberapa proses tertulis "akses ditolak"** — proses terproteksi milik sistem; tanpa hak admin dilewati dengan aman. Jalankan sebagai Administrator untuk cakupan penuh.

**Apakah trim RAM merusak aplikasi?** Tidak. `EmptyWorkingSet` meminta proses melepas halaman yang jarang dipakai ke standby; aplikasi berjalan normal dan OS memuat ulang halaman saat dibutuhkan.

**Angka RAM bebas di PerfMan vs Task Manager?** PerfMan memakai *avail phys* (yang benar-benar siap dipakai). Task Manager menampilkan *available* yang sudah termasuk standby cache.

**Prioritas Excel *High* aman?** Aman — masih di bawah thread penting sistem. Yang tidak disarankan adalah *Realtime* (PerfMan tidak pernah menyeting realtime).

## Struktur kode

| Path | Isi |
|---|---|
| `src/win/native.rs` | Semua pemanggilan Win32 (`windows` crate 0.59), `#[cfg(windows)]` |
| `src/win/fallback.rs` | Stub rapi untuk platform lain (build/test lintas OS) |
| `src/guard.rs` | Mesin GUARD RAM: watermark, hysteresis, pemilihan target |
| `src/engine.rs` | Siklus: aturan → boost foreground → affinity → guard |
| `src/process.rs` | Sampler proses + perhitungan CPU% (delta `GetProcessTimes`) |
| `src/config.rs` | Config TOML, default, validasi, `DEFAULT_TOML` |
| `src/tui.rs` | Dashboard ratatui |
| `scripts/` | Pasang/copot auto-start Task Scheduler |

Menjalankan test: `cargo test` (logika murni jalan di semua OS — hysteresis guard, parsing config, format byte, mask affinity).

## Lisensi

[MIT](LICENSE) © 2026 perfman-rs contributors
