//! web - DASHBOARD WEB dari HP/iPhone + optimasi berjalan bersamaan
//! (v0.4.0). Ini menggantikan peran program Python CekPC sekaligus
//! melengkapinya dengan mesin pengoptimal PerfMan.
//!
//! `perfman web` menjalankan:
//! 1. SERVER HTTP kecil (modul http) dengan halaman mobile + JSON API.
//! 2. KOLEKTOR: sampling CPU/RAM/disk/suhu/jaringan/proses tiap 2 detik
//!    (suhu 30 detik, disk 10 detik, grafik 5 detik - jendela 60 menit).
//! 3. ENGINE pengoptimal (aturan + boost-FG + affinity + guard RAM yang
//!    SADAR aplikasi berat) - otomatis NONAKTIF bila daemon Task
//!    Scheduler sudah berjalan (tidak dobel).
//! 4. TUNNEL cloudflared (opsi --internet) + notifikasi Telegram:
//!    pesan pertama berisi alamat lokal dikirim SEGERA; alamat internet
//!    menyusul begitu tunnel siap.
//!
//! PIN (opsi --pin atau [web] pin di config) melindungi API;
//! halaman HTML-nya sendiri tidak berisi data rahasia apa pun.

use std::collections::VecDeque;
use std::net::{TcpListener, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde_json::json;

use crate::config::Config;
use crate::engine::Engine;
use crate::http::{self, Request, Response};
use crate::process::{Sampler, Snapshot};
use crate::sensors::{self, TempItem};
use crate::state;
use crate::telegram::Notifier;
use crate::tunnel;
use crate::win::{self, DiskInfo};

/// Jeda sampling utama (detik).
const SAMPLING: Duration = Duration::from_secs(2);
/// Satu titik grafik (jendela 60 menit = 720 titik).
const HISTOLANG: Duration = Duration::from_secs(5);
const HISTO_MAX: usize = 720;

/// Keadaan yang dibagi kolektor -> server HTTP.
struct Shared {
    snap: Snapshot,
    disks: Vec<DiskInfo>,
    temps: Vec<TempItem>,
    net: (f64, f64), // down, up (B/s)
    uptime: u64,
    tunnel_url: Option<String>,
    hist: VecDeque<(u64, f32, f32)>, // (unix, cpu, ram)
    log: Vec<String>,
    optimize: bool,
    daemon_aktif: bool,
    elevated: bool,
    guard_armed: bool,
}

impl Shared {
    fn baru(snap: Snapshot, optimize: bool, daemon_aktif: bool) -> Self {
        let elevated = win::is_elevated();
        Self {
            snap,
            disks: Vec::new(),
            temps: Vec::new(),
            net: (0.0, 0.0),
            uptime: win::uptime_secs(),
            tunnel_url: None,
            hist: VecDeque::with_capacity(HISTO_MAX + 2),
            log: Vec::new(),
            optimize,
            daemon_aktif,
            elevated,
            guard_armed: true,
        }
    }
}

/// Opsi mode web dari CLI.
pub struct OpsiWeb {
    pub port: u16,
    pub pin: Option<String>,
    pub internet: bool,
    pub tanpa_optimasi: bool,
    pub background: bool,
    pub stop: bool,
    pub telegram_test: bool,
    pub menunggu_restart: bool,
    pub diagnosa: bool,
    pub config_path: Option<PathBuf>,
}

/// Titik masuk `perfman web`.
pub fn run(mut cfg: Config, o: OpsiWeb) -> Result<()> {
    // v0.5.1: [telegram] yang kosong diisi otomatis dari config_telegram.txt
    // lama (file pengaturan program CekPC) - salin file itu ke sebelah
    // perfman.exe atau ke %APPDATA%\perfman-rs dan bot langsung aktif.
    let (tg, sumber) = crate::telegram::gabung_config_lama(cfg.telegram.clone());
    if cfg.telegram != tg {
        cfg.telegram = tg;
        if let Some(p) = &sumber {
            println!("[i] Telegram: token/chat_id diambil dari {}", p.display());
        }
    }
    if o.stop {
        return stop_background();
    }
    if o.telegram_test {
        return telegram_test(cfg);
    }
    if o.diagnosa {
        return diagnosa(cfg);
    }
    if !cfg.telegram.is_on() {
        // v0.5.3: nyata dengan suara - dulu program diam saja sehingga
        // "alamat tidak terkirim ke bot" tanpa tahu sebabnya.
        println!();
        println!("[!] Telegram BELUM diatur - alamat PC TIDAK akan dikirim ke bot.");
        println!("    Cara cepat: buat file config_telegram.txt di folder ini");
        println!("    (Notepad) berisi dua baris:");
        println!("        token=TOKEN_BOT_ANDA");
        println!("        chat_id=ID_ANDA");
        println!("    Lalu jalankan ulang MULAI-WEB.bat. Rincian: CARA-PAKAI.txt.");
        println!();
    }
    if o.background {
        return start_background(cfg, &o);
    }
    serve(cfg, &o)
}

// ------------------------------------------------------------------
// alamat & file pendukung
// ------------------------------------------------------------------

fn alamat_file() -> Option<PathBuf> {
    state::data_dir().map(|d| d.join("alamat_ip.txt"))
}

fn web_lock() -> Option<PathBuf> {
    state::data_dir().map(|d| d.join("web.lock"))
}

/// IP lokal PC (tanpa benar-benar mengirim paket - trik UDP routing).
pub fn local_ip() -> String {
    UdpSocket::bind("0.0.0.0:0")
        .ok()
        .and_then(|s| {
            s.connect("8.8.8.8:80").ok()?;
            s.local_addr().ok()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|| "127.0.0.1".into())
}

fn tulis_alamat(ip: &str, port: u16, tunnel: Option<&str>) {
    let Some(path) = alamat_file() else {
        return
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let baris = format!(
        "Diperbarui    : {}\nIP Lokal      : {}\nSatu Wi-Fi    : {}\nDari internet : {}\n",
        waktu_sekarang(),
        ip,
        format!("http://{ip}:{port}"),
        tunnel.unwrap_or("belum tersedia / tidak aktif"),
    );
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, baris).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

fn waktu_sekarang() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // format ringkas tanpa dependensi chrono: T Z
    let t = secs + 7 * 3600; // WIB (pakai UTC+7; cukup dekat untuk catatan)
    let (h, m, s) = ((t / 3600) % 24, (t / 60) % 60, t % 60);
    format!(
        "{} {:02}:{:02}:{:02}",
        epoch_ke_tanggal(secs),
        h,
        m,
        s
    )
}

/// Ubah epoch detik -> "YYYY-MM-DD" (algoritma hari-sipil sederhana).
fn epoch_ke_tanggal(epoch: u64) -> String {
    let hari = epoch / 86400;
    // hitung tahun dari 1970 dengan asumsi kabisat tiap 4 tahun
    // (akurat untuk 1901-2099 - cukup untuk catatan alamat)
    let mut tahun = 1970u64;
    let mut sisa = hari;
    loop {
        let kabisat = (tahun % 4 == 0 && tahun % 100 != 0) || tahun % 400 == 0;
        let dalam = if kabisat { 366 } else { 365 };
        if sisa >= dalam {
            sisa -= dalam;
            tahun += 1;
        } else {
            break;
        }
    }
    let kabisat = (tahun % 4 == 0 && tahun % 100 != 0) || tahun % 400 == 0;
    let bulan_len = [31, if kabisat { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut bulan = 0u64;
    for &bl in &bulan_len {
        if sisa >= bl {
            sisa -= bl;
            bulan += 1;
        } else {
            break;
        }
    }
    format!("{tahun:04}-{:02}-{:02}", bulan + 1, sisa + 1)
}

// ------------------------------------------------------------------
// apakah daemon Task Scheduler sedang hidup?
// ------------------------------------------------------------------

fn daemon_hidup() -> bool {
    let Some(lock) = state::lock_path() else {
        return false
    };
    let Ok(text) = std::fs::read_to_string(lock) else {
        return false
    };
    let Ok(pid) = text.trim().parse::<u32>() else {
        return false
    };
    crate::daemon::pid_alive_perfman(pid)
}

// ------------------------------------------------------------------
// mode utama
// ------------------------------------------------------------------

/// Buka kunci Shared yang tahan-racun: bila sebuah thread panik saat
/// memegang kunci (poisoning), data tetap bisa dibaca - dashboard tidak
/// boleh ikut mati gara-gara satu kesalahan di thread lain.
/// (v0.5.3: salah satu penyebab "web macet" di versi sebelumnya.)
fn buka(shared: &Arc<Mutex<Shared>>) -> std::sync::MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

fn serve(cfg: Config, o: &OpsiWeb) -> Result<()> {
    // satu instance web saja (kunci seperti daemon)
    pastikan_sendiri()?;

    let port = o.port;
    let pin = o
        .pin
        .clone()
        .or_else(|| cfg.web.pin.clone())
        .filter(|p| !p.trim().is_empty());

    // optimasi dimatikan bila: diminta --no-optimize, ATU daemon sudah jalan
    let daemon_aktif = daemon_hidup();
    let optimize = if o.tanpa_optimasi || daemon_aktif {
        false
    } else {
        true
    };

    // Ikat port (v0.5.3). Instance hasil mulai-ulang otomatis pembaruan
    // menunggu sabar sampai port dilepas instance lama (maks 45 detik).
    // Bila port dipakai PROGRAM LAIN (mis. program lama di port 8000),
    // otomatis coba port berikutnya sampai +9 - web tetap jalan,
    // port yang benar-benar dipakai tercatat di semua alamat.
    let listener = {
        let mut listener = None;
        let mut port_dipakai = port;
        let maks = if o.menunggu_restart { 45 } else { 1 };
        'cari: for offset in 0..10u16 {
            port_dipakai = port.saturating_add(offset);
            for _ in 0..maks {
                match TcpListener::bind(("0.0.0.0", port_dipakai)) {
                    Ok(l) => {
                        listener = Some(l);
                        break 'cari;
                    }
                    Err(_) if o.menunggu_restart => {
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    Err(_) => break, // port sibuk: lanjut ke port berikutnya
                }
            }
        }
        match listener {
            Some(l) => (l, port_dipakai),
            None => bail!("port {port} sampai {port_dipakai} semuanya dipakai program lain"),
        }
    };
    let (listener, port) = listener; // semua alamat berikut memakai port NYATA

    // dua sampel awal supaya CPU% valid sejak tampilan pertama
    let mut sampler = Sampler::new();
    let _ = sampler.refresh()?;
    std::thread::sleep(Duration::from_millis(300));
    let snap = sampler.refresh()?;

    let shared = Arc::new(Mutex::new(Shared::baru(snap, optimize, daemon_aktif)));

    // tunjukkan versi & info dasar di konsol
    let ip = local_ip();
    println!();
    println!("  PerfMan web v{} - dashboard + {}", env!("CARGO_PKG_VERSION"), if optimize { "optimasi AKTIF" } else { "hanya memantau" });
    println!("  Nama PC  : {}", win::hostname());
    println!("  IP Lokal : {ip}");
    println!("  Di PC ini : http://localhost:{port}");
    println!("  Satu Wi-Fi : http://{ip}:{port}");
    if optimize && !buka(&shared).elevated {
        println!("  catatan : bukan Administrator - sebagian proses sistem dilewati");
    }
    if daemon_aktif {
        println!("  catatan : daemon Task Scheduler sudah jalan - optimasi tidak dobel");
    }
    println!("  Pembaruan : otomatis dari github.com/gall54p-web/PERFR (cek tiap 6 jam)");

    // Telegram: pesan pertama SEGERA (alamat lokal), tunnel menyusul.
    // Dikirim di thread sendiri dengan beberapa kali percobaan supaya
    // jaringan yang baru bangun/lemot tidak menelan pesan pertama;
    // kegagalan dicetak dengan penyebab persisnya.
    let tg_on = crate::telegram::gabung_config_lama(cfg.telegram.clone()).0.is_on();
    if tg_on {
        let tg = cfg.telegram.clone();
        let wifi = if ip != "127.0.0.1" {
            Some(format!("http://{ip}:{port}"))
        } else {
            None
        };
        let ip2 = ip.clone();
        println!("  Telegram : aktif (chat {})", cfg.telegram.chat_id);
        std::thread::spawn(move || {
            let mut n = Notifier::new(tg.clone());
            for percobaan in 1..=3u32 {
                if n.kirim_mulai(&ip2, wifi.clone()) {
                    println!("  Telegram : alamat lokal terkirim.");
                    return;
                }
                if percobaan < 3 {
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
            // masih gagal: bantu diagnosis - jaringan atau konfigurasi?
            match crate::telegram::tes_koneksi() {
                Ok(()) => println!(
                    "  Telegram : GAGAL terkirim (lihat pesan [!] di atas - \
                     biasanya token salah / bot belum pernah di-START)."
                ),
                Err(e) => println!("  Telegram : tidak dapat mencapai api.telegram.org: {e}"),
            }
        });
    } else if !cfg.telegram.token.is_empty() && !cfg.telegram.chat_id.is_empty() {
        println!("  Telegram : token/chat_id belum lengkap (lihat [telegram] di config)");
    }

    tulis_alamat(&ip, port, None);

    // THREAD KOLEKTOR: sampling + engine + grafik + suhu + alamat berubah
    {
        let shared = shared.clone();
        let cfg2 = cfg.clone();
        let ip0 = ip.clone();
        std::thread::spawn(move || {
            kolektor(shared, cfg2, port, ip0);
        });
    }

    // TUNNEL: mulai di thread sendiri (opsi --internet); alamat hasil
    // ditulis langsung ke Shared.tunnel_url lewat callback.
    if o.internet {
        let shared = shared.clone();
        let port2 = port;
        std::thread::spawn(move || {
            tunnel::watch(port2, move |url| {
                buka(&shared).tunnel_url = url;
            }, |s| println!("{s}"));
        });
    } else {
        println!("  (tambah --internet untuk alamat trycloudflare.com dari mana saja)");
    }

    // PEMBARUAN OTOMATIS (v0.5.0): cek github.com/gall54p-web/PERFR
    // 20 detik setelah mulai lalu tiap 6 jam; pasang & mulai ulang sendiri.
    {
        let restart_args = crate::updater::restart_args_saat_ini();
        let tg = cfg.telegram.clone();
        std::thread::spawn(move || {
            crate::updater::update_loop(restart_args, tg, |s| println!("{s}"));
        });
    }

    // SERVER HTTP
    let expected_pin = pin.clone();
    let handler_shared = shared.clone();
    let handler: Arc<dyn Fn(&Request) -> Response + Send + Sync + 'static> =
        Arc::new(move |req: &Request| route(req, &handler_shared, expected_pin.as_deref()));

    println!();
    println!("  Tekan Ctrl+C untuk berhenti. Dashboard tetap jalan di latar");
    println!("  belakang bila dipasang lewat MULAI-WEB.bat.");
    println!();
    http::serve(listener, handler)?;
    Ok(())
}

/// Thread kolektor: jantung mode web.
fn kolektor(shared: Arc<Mutex<Shared>>, cfg: Config, port: u16, ip_awal: String) {
    let optimize = buka(&shared).optimize;
    let mut engine_opt = if optimize {
        Some(Engine::new(cfg.clone()))
    } else {
        None
    };
    let mut sampler = Sampler::new();
    let mut temps: Vec<TempItem> = Vec::new();
    let mut disks: Vec<DiskInfo> = Vec::new();
    let mut last_temp = Instant::now() - Duration::from_secs(600);
    let mut last_disk = Instant::now() - Duration::from_secs(600);
    let mut last_histo = Instant::now() - Duration::from_secs(600);
    let mut last_addr: Option<(String, Option<String>)> = None;
    let mut prev_net: Option<(u64, u64, Instant)> = None; // (rx, tx, waktu)
    let mut siklus: u64 = 0;
    let mut notifier = Notifier::new(cfg.telegram.clone());
    // pesan mulai sudah dikirim thread tersendiri: tandai alamat lokal
    // supaya kolektor hanya mengirim bila alamat BERUBAH (tunnel muncul,
    // IP pindah, dsb.) - tidak dobel dengan pesan mulai.
    notifier.tandai(&ip_awal, None);

    loop {
        let t0 = Instant::now();
        siklus += 1;
        if let Ok(snap) = sampler.refresh() {
            // aksi engine (bila optimasi aktif)
            let mut log_lines: Vec<String> = Vec::new();
            let mut guard_armed = true;
            if let Some(engine) = engine_opt.as_mut() {
                let report = engine.run_cycle(&snap);
                guard_armed = engine.guard_armed();
                for a in &report.actions {
                    log_lines.push(format!("[s{siklus}] {}", a.text));
                }
            }

            // suhu & disk periodik
            if last_temp.elapsed() >= Duration::from_secs(30) {
                last_temp = Instant::now();
                temps = sensors::read_temps();
            }
            if last_disk.elapsed() >= Duration::from_secs(10) {
                last_disk = Instant::now();
                disks = win::disks().unwrap_or_default();
            }

            // kecepatan jaringan (delta byte / detik)
            let now_i = Instant::now();
            let counters = win::net_counters().unwrap_or((0, 0));
            let net = match prev_net {
                Some((prx, ptx, t)) => {
                    let dt = now_i.duration_since(t).as_secs_f64().max(0.1);
                    (
                        (counters.0.saturating_sub(prx)) as f64 / dt,
                        (counters.1.saturating_sub(ptx)) as f64 / dt,
                    )
                }
                None => (0.0, 0.0),
            };
            prev_net = Some((counters.0, counters.1, now_i));

            // titik grafik 5 detik sekali (jendela 60 menit)
            if last_histo.elapsed() >= HISTOLANG {
                last_histo = Instant::now();
                let unix = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let mut sh = buka(&shared);
                sh.hist.push_back((unix, snap.cpu_pct, snap.used_pct()));
                while sh.hist.len() > HISTO_MAX {
                    sh.hist.pop_front();
                }
            }

            {
                let mut sh = buka(&shared);
                sh.snap = snap;
                sh.temps = temps.clone();
                sh.disks = disks.clone();
                sh.net = net;
                sh.uptime = win::uptime_secs();
                sh.guard_armed = guard_armed;
                for l in &log_lines {
                    sh.log.push(l.clone());
                }
                if sh.log.len() > 60 {
                    let lebih = sh.log.len() - 60;
                    sh.log.drain(0..lebih);
                }
            }

            // alamat berubah -> tulis file sekali per perubahan
            let ip = local_ip();
            let tun = buka(&shared).tunnel_url.clone();
            let kunci = (ip.clone(), tun.clone());
            if last_addr != Some(kunci) {
                tulis_alamat(&ip, port, tun.as_deref());
                last_addr = Some((ip.clone(), tun.clone()));
            }
            // Telegram: kirim bila berubah. KEPUTUSAN (dedup + jeda 30
            // detik) dihitung di sini, PENGIRIMAN di thread terpisah -
            // jaringan lambat/TLS tidak pernah membekukan sampling,
            // grafik, dan optimasi PC (v0.5.3; dulu tiap percobaan
            // menghentikan kolektor sampai 15 detik).
            if notifier.is_on() {
                if let Some((ip_k, tun_k)) = notifier.siap_kirim(&ip, tun.as_deref()) {
                    let tg = notifier.cfg().clone();
                    std::thread::spawn(move || {
                        let teks = crate::telegram::pesan_alamat(&ip_k, tun_k.as_deref());
                        for _ in 0..3u32 {
                            match crate::telegram::kirim_result(&tg, &teks) {
                                Ok(()) => return,
                                Err(e) => {
                                    eprintln!("[!] Gagal mengirim ke Telegram: {e}");
                                    std::thread::sleep(Duration::from_secs(30));
                                }
                            }
                        }
                    });
                }
            }
        }
        let sisa = SAMPLING.saturating_sub(t0.elapsed());
        std::thread::sleep(sisa);
    }
}

// ------------------------------------------------------------------
// routing HTTP
// ------------------------------------------------------------------

fn route(req: &Request, shared: &Arc<Mutex<Shared>>, pin: Option<&str>) -> Response {
    // API dilindungi PIN (bila diatur); halaman HTML selalu boleh.
    let api = req.path.starts_with("/api/");
    if api {
        if let Some(p) = pin {
            if req.query_param("pin") != Some(p) {
                return Response::unauthorized();
            }
        }
    }
    match req.path.as_str() {
        "/" => Response::html(PAGE_HTML.as_bytes().to_vec()),
        "/api/stats" => {
            let sh = buka(shared);
            Response::json(api_stats(&sh).to_string().into_bytes())
        }
        "/api/history" => {
            let sh = buka(shared);
            Response::json(api_history(&sh).to_string().into_bytes())
        }
        _ => Response::not_found(),
    }
}

fn api_stats(sh: &Shared) -> serde_json::Value {
    let s = &sh.snap;
    let mut proses: Vec<serde_json::Value> = Vec::new();
    let mut daftar: Vec<&crate::process::ProcessInfo> = s.processes.iter().collect();
    daftar.sort_by(|a, b| {
        b.cpu_pct
            .total_cmp(&a.cpu_pct)
            .then(b.working_set.cmp(&a.working_set))
    });
    for p in daftar.iter().take(10) {
        proses.push(json!({
            "nama": p.name,
            "pid": p.pid,
            "cpu": (p.cpu_pct * 10.0).round() / 10.0,
            "ram": p.working_set,
            "prio": p.priority.map(|x| x.label()).unwrap_or("-"),
            "fg": s.foreground_pid == Some(p.pid),
        }));
    }
    json!({
        "ts": SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        "versi": env!("CARGO_PKG_VERSION"),
        "hostname": win::hostname(),
        "os": os_label(),
        "elevated": sh.elevated,
        "optimasi": sh.optimize,
        "daemon_aktif": sh.daemon_aktif,
        "guard_armed": sh.guard_armed,
        "uptime": sh.uptime,
        "cpu": {
            "pct": (s.cpu_pct * 10.0).round() / 10.0,
            "cores": s.per_core.iter().map(|c| (c * 10.0).round() / 10.0).collect::<Vec<f32>>(),
        },
        "ram": {
            "total": s.mem.total,
            "avail": s.mem.avail,
            "used": s.mem.total - s.mem.avail,
            "pct": (s.used_pct() * 10.0).round() / 10.0,
        },
        "net": { "down": sh.net.0, "up": sh.net.1 },
        "disks": sh.disks.iter().map(|d| json!({
            "nama": d.device, "total": d.total, "bebas": d.free,
            "pct": (d.used_pct() * 10.0).round() / 10.0,
        })).collect::<Vec<_>>(),
        "suhu": sh.temps.iter().map(|t| json!({
            "label": t.label, "nilai": t.value,
        })).collect::<Vec<_>>(),
        "proses": proses,
        "tunnel": sh.tunnel_url,
        "log": sh.log.iter().rev().take(6).cloned().collect::<Vec<_>>(),
    })
}

fn api_history(sh: &Shared) -> serde_json::Value {
    json!({
        "t": sh.hist.iter().map(|(t, _, _)| *t).collect::<Vec<u64>>(),
        "cpu": sh.hist.iter().map(|(_, c, _)| *c).collect::<Vec<f32>>(),
        "ram": sh.hist.iter().map(|(_, _, r)| *r).collect::<Vec<f32>>(),
    })
}

fn os_label() -> String {
    if cfg!(windows) {
        "Windows".to_string()
    } else {
        format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
    }
}

// ------------------------------------------------------------------
// telegram test
// ------------------------------------------------------------------

fn telegram_test(cfg: Config) -> Result<()> {
    if !cfg.telegram.is_on() {
        println!("[X] token / chat_id Telegram belum terisi.");
        println!("    Isi bagian [telegram] di perfman.toml,");
        println!("    ATAU salin config_telegram.txt lama (program CekPC) ke sini.");
        return Ok(());
    }
    println!("[i] Mengirim pesan percobaan ke chat {} ...", cfg.telegram.chat_id);
    let teks = format!(
        "[PerfMan web v{}] Percobaan kirim berhasil.\nAlamat dashboard akan dikirim ke sini.",
        env!("CARGO_PKG_VERSION")
    );
    match crate::telegram::kirim_result(&cfg.telegram, &teks) {
        Ok(()) => {
            println!("[ok] Terkirim - cek aplikasi Telegram Anda.");
            Ok(())
        }
        Err(e) => {
            println!("[X] Gagal terkirim: {e}");
            println!("    - \"Unauthorized\": token salah / bot di-revoke - buat baru di @BotFather.");
            println!("    - \"chat not found\": chat_id salah, atau Anda belum pernah");
            println!("      menekan START pada bot Anda.");
            println!("    - Network / DNS: koneksi PC ke api.telegram.org terganggu.");
            Ok(())
        }
    }
}

// ------------------------------------------------------------------
// --diagnosa: periksa cloudflared + internet + coba tiap cara koneksi
// ------------------------------------------------------------------

/// `perfman web --diagnosa` - alat diagnosis koneksi internet/tunnel
/// (v0.5.2). Keluarnya dirancang untuk DIBACA: bila tunnel tetap gagal,
/// salin hasil ini ke pengembang/pembuat program supaya penyebabnya
/// ketahuan tanpa menebak-nebak.
fn diagnosa(cfg: Config) -> Result<()> {
    println!();
    println!("  PerfMan web v{} - DIAGNOSA KONEKSI INTERNET", env!("CARGO_PKG_VERSION"));
    println!("  (berjalan sekitar 1-3 menit; tidak mengubah apa pun)");
    println!();
    let mut semua_ok = true;

    // ---- 1. cloudflared ------------------------------------------------
    println!("[1] cloudflared (pembuat tunnel Cloudflare)");
    let exe = crate::tunnel::ensure_cloudflared(|s| println!("    {s}"));
    if let Some(p) = exe.as_ref() {
        println!("    ditemukan : {}", p.display());
        if let Ok(out) = std::process::Command::new(p).arg("--version").output() {
            let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !v.is_empty() {
                println!("    versi     : {v}");
            }
        }
    } else {
        semua_ok = false;
        println!("    [X] TIDAK ADA / gagal diunduh.");
        println!("        Cek: internet aktif? antivirus memblokir unduhan?");
    }

    // ---- 2. internet --------------------------------------------------
    println!();
    println!("[2] koneksi internet (ke Cloudflare)");
    match ureq::get("https://www.cloudflare.com/cdn-cgi/trace")
        .timeout(Duration::from_secs(15))
        .call()
    {
        Ok(r) => {
            let mut s = String::new();
            use std::io::Read;
            let _ = r.into_reader().take(800).read_to_string(&mut s);
            let ip = s.lines().find(|l| l.starts_with("ip="));
            let loc = s.lines().find(|l| l.starts_with("loc="));
            println!("    OK - {} {}", ip.unwrap_or(""), loc.unwrap_or(""));
        }
        Err(e) => {
            semua_ok = false;
            println!("    [X] GAGAL: {e}");
            println!("        PC tidak dapat mencapai www.cloudflare.com - cek koneksi/proxy.");
        }
    }

    // ---- 3. Telegram --------------------------------------------------
    println!();
    println!("[3] pengaturan Telegram");
    if cfg.telegram.is_on() {
        println!("    terisi (chat {}) - tes kirim: perfman web --telegram-test", cfg.telegram.chat_id);
    } else {
        semua_ok = false;
        println!("    [X] BELUM terisi! - alamat PC TIDAK akan dikirim ke bot.");
        println!("        Buat file config_telegram.txt di folder ini berisi:");
        println!("            token=TOKEN_BOT_ANDA");
        println!("            chat_id=ID_ANDA");
    }

    // ---- 4. tes dashboard lokal ----------------------------------------
    println!();
    println!("[4] tes server dashboard lokal (bind + /api/stats)");
    match TcpListener::bind(("127.0.0.1", 0)) {
        Ok(l) => {
            let p = l
                .local_addr()
                .map(|a| a.port())
                .unwrap_or(0);
            let handler: Arc<dyn Fn(&Request) -> Response + Send + Sync + 'static> =
                Arc::new(|req: &Request| {
                    if req.path == "/api/stats" {
                        Response::json(br#"{"tes":1}"#.to_vec())
                    } else {
                        Response::not_found()
                    }
                });
            std::thread::spawn(move || {
                let _ = http::serve(l, handler);
            });
            match ureq::get(&format!("http://127.0.0.1:{p}/api/stats"))
                .timeout(Duration::from_secs(5))
                .call()
            {
                Ok(r) => {
                    let mut s = String::new();
                    use std::io::Read;
                    let _ = r.into_reader().take(64).read_to_string(&mut s);
                    println!("    OK - server web menjawab: {}", s.trim());
                }
                Err(e) => {
                    semua_ok = false;
                    println!("    [X] GAGAL: {e}");
                }
            }
        }
        Err(e) => {
            semua_ok = false;
            println!("    [X] bind gagal: {e}");
        }
    }

    // ---- 5. coba tiap cara koneksi tunnel -----------------------------
    if let Some(_) = exe {
        println!();
        println!("[5] coba membuat tunnel, 4 cara berbeda:");
        for s in crate::tunnel::Strategi::semua() {
            println!();
            println!("    cara: {} ...", s.label());
            match crate::tunnel::start(o_port_diagnosa(), s, |l| println!("      {l}")) {
                Some((mut child, url)) => {
                    println!("      [BERHASIL] {url}");
                    let _ = child.kill();
                    let _ = child.wait();
                    println!();
                    println!("  == KESIMPULAN: koneksi Cloudflare BISA dibuat lewat cara \"{}\".", s.label());
                    println!("     Program memakai cara ini otomatis (v0.5.2 merotasi caranya).");
                    println!("     Jalankan MULAI-WEB.bat lagi - alamat internet akan muncul.");
                    return Ok(());
                }
                None => {
                    semua_ok = false;
                }
            }
        }
        println!();
        println!("  == KESIMPULAN: SEMUA cara gagal membuat tunnel. ==");
        println!("     Kemungkinan: jaringan/antivirus/firewall memblokir Cloudflare,");
        println!("     atau internet melalui proxy kantor. Solusi: pakai alamat");
        println!("     Wi-Fi lokal (http://IP-PC:port) dari HP, atau ganti jaringan.");
        println!("     Salin hasil diagnosa ini bila ingin minta bantuan lebih lanjut.");
    }

    let _ = semua_ok;
    println!();
    Ok(())
}

/// Port dummy untuk diagnosa tunnel (backend tidak perlu berjalan;
/// tunnel tetap tercipta untuk menguji konektivitasnya).
fn o_port_diagnosa() -> u16 {
    8123
}

// ------------------------------------------------------------------
// background: --background / --latar / --stop
// ------------------------------------------------------------------

fn pastikan_sendiri() -> Result<()> {
    let Some(lock) = web_lock() else {
        bail!("folder data PerfMan tidak ditemukan (APPDATA?)");
    };
    if let Ok(text) = std::fs::read_to_string(&lock) {
        if let Ok(pid) = text.trim().parse::<u32>() {
            if pid != std::process::id() && pid_alive_perfman(pid) {
                bail!(
                    "dashboard web sudah berjalan (pid {pid}). Hentikan dulu: \
                     perfman web --stop (atau klik dua kali STOP-WEB.bat)"
                );
            }
        }
    }
    if let Some(dir) = lock.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    std::fs::write(&lock, std::process::id().to_string()).ok();
    Ok(())
}

fn pid_alive_perfman(pid: u32) -> bool {
    crate::daemon::pid_alive_perfman(pid)
}

fn argumen_anak(o: &OpsiWeb) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(c) = &o.config_path {
        v.push("--config".into());
        v.push(c.to_string_lossy().to_string());
    }
    v.push("web".into());
    v.push("--port".into());
    v.push(o.port.to_string());
    if let Some(p) = &o.pin {
        v.push("--pin".into());
        v.push(p.clone());
    }
    if o.internet {
        v.push("--internet".into());
    }
    if o.tanpa_optimasi {
        v.push("--no-optimize".into());
    }
    v
}

fn start_background(cfg: Config, o: &OpsiWeb) -> Result<()> {
    let log = state::data_dir().map(|d| d.join("web.log"));
    if let Some(d) = &log {
        if let Some(dir) = d.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
    }
    let exe = std::env::current_exe()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(argumen_anak(o));
    if cfg!(windows) {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0 as u32);
        }
    }
    if let Some(l) = &log {
        use std::process::Stdio;
        // stdout DAN stderr dua-duanya masuk web.log (mode TAMBAH -
        // sejarah dari kemarin-kemarin tidak hilang tiap kali program
        // dinyalakan ulang, v0.5.3): pesan diagnosis (gagal Telegram,
        // gagal tunnel, dsb.) tidak hilang saat jendela induk ditutup.
        if let Ok(f) = std::fs::OpenOptions::new().append(true).create(true).open(l) {
            cmd.stdout(Stdio::from(f));
        }
        if let Ok(f) = std::fs::OpenOptions::new().append(true).create(true).open(l) {
            cmd.stderr(Stdio::from(f));
        }
        cmd.stdin(std::process::Stdio::null());
    }
    let _pin_note = o.pin.is_none() && cfg.web.pin.is_none();
    println!("[i] Menyalakan dashboard di latar belakang (tanpa jendela)...");
    println!("    Ini BUKAN macet: alamat lokal muncul dalam beberapa detik,");
    println!("    alamat internet menyusul begitu tunnel siap (+-1 menit).");
    let mut anak = cmd
        .spawn()
        .with_context(|| "gagal menjalankan instance latar belakang")?;

    // v0.5.3: alamat LOKAL ditampilkan secepatnya (dulu: menunggu
    // tunnel sampai 60 detik tanpa menampilkan apa pun - terlihat
    // seperti program macet). Total tunggu maks 45 detik.
    let alamat = alamat_file();
    let mut isi = String::new();
    let mut tampil_lokal = false;
    for detik in 0..45u32 {
        std::thread::sleep(Duration::from_secs(1));
        if let Ok(Some(status)) = anak.try_wait() {
            if status.code() != Some(0) {
                println!("[X] Instance latar belakang berhenti. Catatan (web.log):");
                if let Some(l) = &log {
                    if let Ok(t) = std::fs::read_to_string(l) {
                        let baris: Vec<&str> = t.lines().collect();
                        let mulai = baris.len().saturating_sub(15);
                        for b in &baris[mulai..] {
                            println!("    {b}");
                        }
                    }
                }
                std::process::exit(1);
            }
            break;
        }
        if let Some(a) = &alamat {
            if let Ok(t) = std::fs::read_to_string(a) {
                if !t.trim().is_empty() {
                    isi = t.clone();
                    if !tampil_lokal && detik >= 2 {
                        tampil_lokal = true;
                        println!();
                        println!("{}", t.trim());
                        println!();
                        println!("  ^ ALAMAT LOKAL SUDAH BISA DIBUKA SEKARANG dari HP");
                        println!("    (satu Wi-Fi dengan PC). Alamat internet menyusul di");
                        println!("    file ini, pesan Telegram berikutnya, atau web.log.");
                    }
                    if t.contains("trycloudflare.com") || !o.internet {
                        break;
                    }
                }
            }
        }
    }
    if isi.is_empty() {
        if let Some(a) = &alamat {
            if let Ok(t) = std::fs::read_to_string(a) {
                isi = t;
            }
        }
    }
    println!("{}", isi.trim());
    if o.internet && !isi.contains("trycloudflare.com") {
        println!("[!] Alamat internet belum siap; tunnel terus dicoba di latar");
        println!("    belakang. Alamat akan muncul di alamat_ip.txt / notifikasi Telegram.");
        println!();
        println!("  Catatan terakhir dari web.log (penyebab bisa kelihatan di sini):");
        if let Some(l) = &log {
            if let Ok(t) = std::fs::read_to_string(l) {
                let baris: Vec<&str> = t.lines().collect();
                let mulai = baris.len().saturating_sub(15);
                for b in &baris[mulai..] {
                    println!("    {}", b);
                }
            }
        }
        println!();
        println!("  Masih gagal terus? Jalankan:  perfman.exe web --diagnosa");
    }
    println!();
    println!("  Hentikan: perfman web --stop  (atau klik dua kali STOP-WEB.bat)");
    Ok(())
}

fn stop_background() -> Result<()> {
    let Some(lock) = web_lock() else {
        bail!("folder data PerfMan tidak ditemukan");
    };
    let Ok(text) = std::fs::read_to_string(&lock) else {
        println!("[i] Dashboard web tidak sedang berjalan.");
        return Ok(());
    };
    let pid: u32 = match text.trim().parse() {
        Ok(p) => p,
        Err(_) => {
            println!("[i] Dashboard web tidak sedang berjalan.");
            return Ok(());
        }
    };
    if !pid_alive_perfman(pid) {
        println!("[i] Dashboard web tidak sedang berjalan (data lama).");
        let _ = std::fs::remove_file(&lock);
        return Ok(());
    }
    println!("[i] Menghentikan dashboard web (pid {pid})...");
    if cfg!(windows) {
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .status();
    } else {
        let _ = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
    }
    // cloudflared anak ikut dimatikan agar tidak menggantung
    if let Ok(procs) = win::snapshot_processes() {
        for p in procs {
            if p.name.to_ascii_lowercase().starts_with("cloudflared") {
                if cfg!(windows) {
                    let _ = std::process::Command::new("taskkill")
                        .args(["/F", "/PID", &p.pid.to_string()])
                        .status();
                } else {
                    let _ = std::process::Command::new("kill")
                        .args(["-9", &p.pid.to_string()])
                        .status();
                }
            }
        }
    }
    let _ = std::fs::remove_file(&lock);
    println!("[ok] Berhenti. Terima kasih.");
    Ok(())
}

// ------------------------------------------------------------------
// halaman dashboard (mobile)
// ------------------------------------------------------------------

const PAGE_HTML: &str = r##"<!DOCTYPE html>
<html lang="id">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta name="theme-color" content="#0a0e14">
<title>PerfMan - Kondisi PC</title>
<style>
:root{--bg:#0a0e14;--card:#121923;--card2:#0e141d;--line:#1e2a38;
 --txt:#e9eef5;--dim:#8b98a9;--hijau:#26e07f;--biru:#43b5ff;--amber:#ffb454;--merah:#ff5d5d}
*{box-sizing:border-box;margin:0;padding:0}
html,body{background:var(--bg);color:var(--txt);
 font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,system-ui,sans-serif;
 -webkit-font-smoothing:antialiased}
body{padding:max(14px,env(safe-area-inset-top)) 14px max(24px,env(safe-area-inset-bottom));
 max-width:540px;margin:0 auto}
header{display:flex;justify-content:space-between;align-items:center;margin:4px 2px 14px}
h1{font-size:20px;font-weight:800}
.dim{color:var(--dim);font-size:11.5px;margin-top:3px;white-space:nowrap;
 overflow:hidden;text-overflow:ellipsis;max-width:64vw}
.live{display:flex;align-items:center;gap:6px;font-size:11px;color:var(--hijau);
 background:rgba(38,224,127,.15);padding:5px 10px;border-radius:999px;font-weight:800}
.dot{width:7px;height:7px;border-radius:50%;background:var(--hijau);animation:pulse 1.6s infinite}
@keyframes pulse{0%,100%{opacity:1}50%{opacity:.2}}
.offline{position:sticky;top:0;z-index:9;background:rgba(255,93,93,.14);color:#ffb3b3;
 border:1px solid rgba(255,93,93,.4);padding:9px 12px;border-radius:12px;
 font-size:12.5px;margin-bottom:12px;display:none}
.hidden{display:none}
.card{background:var(--card);border:1px solid var(--line);border-radius:16px;
 padding:14px 14px 12px;margin-bottom:12px}
.sec{display:flex;justify-content:space-between;align-items:baseline;margin-bottom:10px}
.sec h2{font-size:11.5px;text-transform:uppercase;letter-spacing:1.3px;color:var(--dim);font-weight:800}
.sec .note{font-size:10.5px;color:var(--dim);max-width:56vw;overflow:hidden;
 white-space:nowrap;text-overflow:ellipsis}
.row{display:flex;align-items:center;gap:12px}
.big{font-size:44px;font-weight:800;line-height:1;font-variant-numeric:tabular-nums;min-width:86px}
.big small{font-size:18px;font-weight:700;color:var(--dim)}
.bar{flex:1;height:9px;border-radius:99px;background:#0b1119;border:1px solid var(--line);overflow:hidden}
.bar i{display:block;height:100%;border-radius:99px;
 background:linear-gradient(90deg,#19c46a,var(--hijau));transition:width .6s}
.bar.b i{background:linear-gradient(90deg,#2a94d8,var(--biru))}
.bar i.warn{background:var(--amber)!important}
.bar i.crit{background:var(--merah)!important}
.sub{font-size:12px;color:var(--dim);margin-top:8px}
.cores{display:grid;grid-template-columns:repeat(auto-fit,minmax(34px,1fr));gap:6px;margin-top:12px}
.core{background:var(--card2);border:1px solid var(--line);border-radius:8px;padding:5px 4px 6px;text-align:center}
.core b{display:block;font-size:9.5px;color:var(--dim);font-weight:700;margin-bottom:4px}
.core .cb{height:4px;border-radius:99px;background:#0b1119;overflow:hidden}
.core .cb i{display:block;height:100%;background:var(--hijau)}
#chart{width:100%;height:190px;display:block}
.legend{display:flex;gap:16px;font-size:11.5px;color:var(--dim);margin-top:8px}
.legend b{color:var(--txt);font-variant-numeric:tabular-nums}
.legend i{display:inline-block;width:9px;height:9px;border-radius:3px;margin-right:5px}
.chips{display:flex;flex-wrap:wrap;gap:8px}
.chip{background:var(--card2);border:1px solid var(--line);border-radius:12px;padding:9px 13px;min-width:88px}
.chip b{display:block;font-size:20px;font-weight:800;font-variant-numeric:tabular-nums}
.chip span{font-size:10px;color:var(--dim);text-transform:uppercase;letter-spacing:.5px}
.spd{display:flex;gap:8px;margin-top:0}
.spd div{flex:1;background:var(--card2);border:1px solid var(--line);border-radius:12px;padding:9px 13px}
.spd b{display:block;font-size:16px;font-weight:800;font-variant-numeric:tabular-nums}
.spd span{font-size:10px;color:var(--dim);letter-spacing:.5px;text-transform:uppercase}
.drow{margin-bottom:10px}
.drow:last-child{margin-bottom:0}
.dtop{display:flex;justify-content:space-between;font-size:12.5px;margin-bottom:5px}
.dtop b{font-weight:700}
.dtop span{color:var(--dim);font-variant-numeric:tabular-nums}
.dtop span.warn{color:var(--amber)}
.dtop span.crit{color:var(--merah)}
.plist{display:flex;flex-direction:column;gap:6px}
.prow{display:flex;align-items:center;gap:10px;background:var(--card2);
 border:1px solid var(--line);border-radius:10px;padding:8px 11px}
.prow .nm{flex:1;font-size:12.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.prow .nm i{color:var(--biru);font-style:normal;font-size:10px;font-weight:800;margin-left:6px}
.prow b{font-size:12.5px;font-variant-numeric:tabular-nums;color:var(--hijau);
 min-width:54px;text-align:right;font-weight:700}
.prow span{font-size:11px;color:var(--dim);min-width:66px;text-align:right;font-variant-numeric:tabular-nums}
.aksi{font-size:11px;color:var(--dim);background:var(--card2);border:1px solid var(--line);
 border-radius:10px;padding:7px 10px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.pinbox{position:fixed;inset:0;background:rgba(5,8,12,.92);z-index:99;display:none;
 align-items:center;justify-content:center}
.pinbox .in{background:var(--card);border:1px solid var(--line);border-radius:16px;padding:22px;width:82vw;max-width:320px}
.pinbox h2{font-size:15px;margin-bottom:8px}
.pinbox input{width:100%;padding:12px;border-radius:10px;border:1px solid var(--line);
 background:var(--card2);color:var(--txt);font-size:16px;letter-spacing:4px;text-align:center}
.pinbox button{margin-top:10px;width:100%;padding:12px;border:0;border-radius:10px;
 background:var(--hijau);color:#04240f;font-weight:800;font-size:14px}
.foot{text-align:center;color:var(--dim);font-size:10.5px;margin:6px 0 4px;line-height:1.6}
</style>
</head>
<body>
<header>
  <div>
    <h1>PerfMan</h1>
    <div id="sub" class="dim">memuat data...</div>
  </div>
  <div class="live"><span class="dot"></span>LIVE</div>
</header>

<div id="offline" class="offline">Koneksi ke PC terputus. Mencoba lagi...</div>

<div id="pinbox" class="pinbox">
  <div class="in">
    <h2>Masukkan PIN</h2>
    <input id="pininput" type="password" inputmode="numeric" placeholder="PIN" autofocus>
    <button id="pinbtn">Buka Dashboard</button>
    <div id="pinsalah" style="color:var(--merah);font-size:11.5px;margin-top:8px;display:none">PIN salah.</div>
  </div>
</div>

<section class="card">
  <div class="sec"><h2>CPU</h2><span class="note" id="cpu-sub"></span></div>
  <div class="row">
    <div class="big"><span id="cpu-num">-</span><small>%</small></div>
    <div class="bar"><i id="cpu-bar" style="width:0%"></i></div>
  </div>
  <div class="cores" id="cores"></div>
</section>

<section class="card">
  <div class="sec"><h2>RAM</h2><span class="note" id="ram-sub2">memori</span></div>
  <div class="row">
    <div class="big"><span id="ram-num">-</span><small>%</small></div>
    <div class="bar b"><i id="ram-bar" style="width:0%"></i></div>
  </div>
  <div class="sub" id="ram-sub">-</div>
</section>

<section class="card">
  <div class="sec"><h2>Grafik 60 Menit</h2><span class="note">CPU vs RAM</span></div>
  <canvas id="chart" width="540" height="190"></canvas>
  <div class="legend">
    <span><i style="background:var(--hijau)"></i>CPU <b id="lc">-</b></span>
    <span><i style="background:var(--biru)"></i>RAM <b id="lr">-</b></span>
  </div>
</section>

<section class="card" id="card-suhu">
  <div class="sec"><h2>Suhu</h2></div>
  <div class="chips" id="suhu"></div>
</section>

<section class="card">
  <div class="sec"><h2>Jaringan</h2><span class="note" id="net-sub"></span></div>
  <div class="spd">
    <div><b id="down">-</b><span>Unduh</span></div>
    <div><b id="up">-</b><span>Unggah</span></div>
  </div>
</section>

<section class="card">
  <div class="sec"><h2>Penyimpanan</h2></div>
  <div id="disks"></div>
</section>

<section class="card">
  <div class="sec"><h2>Proses Terberat</h2><span class="note" id="p-sub"></span></div>
  <div class="plist" id="proses"></div>
</section>

<section class="card" id="card-aksi">
  <div class="sec"><h2>Aksi Pengoptimal</h2><span class="note" id="aksi-sub"></span></div>
  <div class="plist" id="aksi"></div>
</section>

<div class="foot" id="foot">PerfMan</div>

<script>
"use strict";
var PIN = localStorage.getItem("pf_pin") || "";
var TERAKHIR = null;

function $(id){return document.getElementById(id);}
function fmtBytes(b){
  if(b>=1073741824000) return (b/1073741824000).toFixed(1)+" TB";
  if(b>=1073741824) return (b/1073741824).toFixed(1)+" GB";
  if(b>=1048576) return (b/1048576).toFixed(0)+" MB";
  if(b>=1024) return (b/1024).toFixed(0)+" KB";
  return b+" B";
}
function fmtSpd(b){
  if(b>=1048576) return (b/1048576).toFixed(1)+" MB/s";
  if(b>=1024) return (b/1024).toFixed(0)+" KB/s";
  return b.toFixed(0)+" B/s";
}
function cls(pct){return pct>=85?"crit":(pct>=60?"warn":"");}

function tampil(d){
  TERAKHIR = d;
  $("sub").textContent = d.hostname + " - " + d.os + " - menyala " + fmtUp(d.uptime);
  var c = d.cpu.pct, r = d.ram.pct;
  $("cpu-num").textContent = c.toFixed(0);
  $("cpu-bar").style.width = c+"%";
  $("cpu-bar").className = cls(c);
  $("cpu-sub").textContent = d.cpu.cores.length + " core" + (d.cpu.cores.length>1?"":"");
  var html = "";
  for(var i=0;i<d.cpu.cores.length;i++){
    var v = d.cpu.cores[i];
    html += '<div class="core"><b>'+(i+1)+'</b><div class="cb"><i style="width:'+v+'%;background:'+(v>=85?'var(--merah)':(v>=60?'var(--amber)':'var(--hijau)'))+'"></i></div></div>';
  }
  $("cores").innerHTML = html;

  $("ram-num").textContent = r.toFixed(0);
  $("ram-bar").style.width = r+"%";
  $("ram-bar").className = "b "+cls(r);
  $("ram-sub").textContent = fmtBytes(d.ram.used)+" terpakai dari "+fmtBytes(d.ram.total)+" (bebas "+fmtBytes(d.ram.avail)+")";
  $("lc").textContent = c.toFixed(0)+"%";
  $("lr").textContent = r.toFixed(0)+"%";

  var suhu = "";
  if(d.suhu.length===0){ suhu = '<span class="dim" style="font-size:11.5px">sensor suhu tidak tersedia</span>'; }
  for(var j=0;j<d.suhu.length;j++){
    var t=d.suhu[j];
    suhu += '<div class="chip"><b>'+t.nilai.toFixed(0)+'&deg;</b><span>'+t.label+'</span></div>';
  }
  $("suhu").innerHTML = suhu;

  $("down").textContent = fmtSpd(d.net.down);
  $("up").textContent = fmtSpd(d.net.up);
  $("net-sub").textContent = "IP tercatat di alamat_ip.txt";

  var disks="";
  for(var k=0;k<d.disks.length;k++){
    var dd=d.disks[k], p=dd.pct;
    disks += '<div class="drow"><div class="dtop"><b>'+dd.nama+'</b><span class="'+cls(p)+'">'+p.toFixed(0)+'% - bebas '+fmtBytes(dd.bebas)+'</span></div><div class="bar"><i class="'+cls(p)+'" style="width:'+p+'%"></i></div></div>';
  }
  $("disks").innerHTML = disks || '<span class="dim" style="font-size:11.5px">tidak terbaca</span>';

  var proses="";
  for(var m=0;m<d.proses.length;m++){
    var pp=d.proses[m];
    proses += '<div class="prow"><div class="nm">'+pp.nama+(pp.fg?'<i>AKTIF</i>':'')+'</div><b>'+pp.cpu.toFixed(1)+'%</b><span>'+fmtBytes(pp.ram)+'</span></div>';
  }
  $("proses").innerHTML = proses;
  $("p-sub").textContent = "urut: CPU";

  var aksi="";
  for(var n=0;n<d.log.length;n++){
    aksi += '<div class="aksi">'+d.log[n]+'</div>';
  }
  $("aksi").innerHTML = aksi || '<span class="dim" style="font-size:11.5px">belum ada aksi - sistem sehat</span>';
  $("aksi-sub").textContent = d.optimasi ? (d.guard_armed ? "guard RAM siaga" : "guard RAM dingin") : "hanya memantau";

  var foot = "PerfMan v"+d.versi+" - ";
  foot += d.optimasi ? "optimasi aktif" : (d.daemon_aktif ? "daemon terpasang sedang optimasi" : "hanya memantau");
  if(d.tunnel) foot += " - bisa dibuka dari mana saja";
  $("foot").textContent = foot;
}

function fmtUp(s){
  var h=Math.floor(s/3600),m=Math.floor((s%3600)/60);
  return (h>0?h+"j ":"")+m+"m";
}

var hist = {t:[],cpu:[],ram:[]};
function ambilHist(){
  fetch("/api/history"+q()).then(function(r){return r.json();}).then(function(h){
    hist=h; gambar();
  }).catch(function(){});
}

function gambar(){
  var cv=$("chart"), ctx=cv.getContext("2d");
  var W=cv.width, H=cv.height, padL=30, padB=16, padT=6;
  ctx.clearRect(0,0,W,H);
  ctx.fillStyle="#0e141d"; ctx.fillRect(0,0,W,H);
  var iw=W-padL, ih=H-padB-padT;
  ctx.strokeStyle="#1e2a38"; ctx.fillStyle="#8b98a9";
  ctx.font="9px sans-serif";
  for(var g=0;g<=100;g+=25){
    var y=padT+ih-(g/100)*ih;
    ctx.beginPath();ctx.moveTo(padL,y);ctx.lineTo(W-4,y);ctx.stroke();
    ctx.fillText(g+"%",2,y+3);
  }
  var n=hist.cpu.length;
  if(n>1){
    function line(arr,color){
      ctx.strokeStyle=color; ctx.lineWidth=1.6; ctx.beginPath();
      for(var i=0;i<n;i++){
        var x=padL+(i/(n-1))*iw;
        var y=padT+ih-(arr[i]/100)*ih;
        if(i===0)ctx.moveTo(x,y);else ctx.lineTo(x,y);
      }
      ctx.stroke();
    }
    line(hist.cpu,"#26e07f");
    line(hist.ram,"#43b5ff");
    var menit=((Date.now()/1000-hist.t[0])/60).toFixed(0);
    ctx.fillStyle="#8b98a9";
    ctx.fillText("-"+menit+"m",padL,H-4);
    ctx.fillText("sekarang",W-56,H-4);
  }
}

function q(){return PIN?("?pin="+encodeURIComponent(PIN)):"";}

function ambil(){
  fetch("/api/stats"+q()).then(function(r){
    if(r.status===401){ tampilPin(true); throw new Error("pin"); }
    $("offline").style.display="none";
    return r.json();
  }).then(function(d){ tampil(d); }).catch(function(e){
    if(e.message==="pin")return;
    $("offline").style.display="block";
  });
}

function tampilPin(salah){
  $("pinbox").style.display="flex";
  $("pinsalah").style.display = salah?"block":"none";
}
$("pinbtn").onclick=function(){
  PIN=$("pininput").value.trim();
  localStorage.setItem("pf_pin",PIN);
  ambil();
};
$("pininput").addEventListener("keydown",function(e){if(e.key==="Enter")$("pinbtn").click();});

ambil();
ambilHist();
setInterval(ambil,2000);
setInterval(ambilHist,5000);
</script>
</body>
</html>
"##;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::ProcessInfo;
    use crate::win::MemStatus;
    use std::net::TcpStream;

    #[test]
    fn epoch_ke_tanggal_benar() {
        assert_eq!(epoch_ke_tanggal(0), "1970-01-01");
        assert_eq!(epoch_ke_tanggal(86400), "1970-01-02");
        // 2026-12-29 kira-kira: 1791 hari... cek konsistensi 10 tahun
        let d10 = 10 * 365 + 2; // 10 tahun kabisat-ganda
        assert_eq!(epoch_ke_tanggal(d10 * 86400), "1980-01-01");
    }

    fn shared_palsu() -> Shared {
        let gb = 1024 * 1024 * 1024;
        let snap = Snapshot {
            mem: MemStatus { load_pct: 60, total: 16 * gb, avail: 6 * gb },
            cpu_pct: 23.0,
            per_core: vec![10.0, 20.0],
            processes: vec![ProcessInfo {
                pid: 1,
                ppid: 0,
                threads: 1,
                name: "excel.exe".into(),
                priority: None,
                affinity_mask: None,
                working_set: 4 * gb,
                commit: 0,
                cpu_pct: 5.0,
            }],
            foreground_pid: Some(1),
            core_mask: 0xFF,
        };
        let mut sh = Shared::baru(snap, true, false);
        sh.hist.push_back((1700000000, 10.0, 55.0));
        sh.hist.push_back((1700000005, 20.0, 60.0));
        sh.tunnel_url = Some("https://abc.trycloudflare.com".into());
        sh.log.push("[s1] contoh aksi".into());
        sh
    }

    #[test]
    fn api_stats_json_lengkap() {
        let sh = shared_palsu();
        let v = api_stats(&sh);
        assert_eq!(v["hostname"], json!(win::hostname()));
        assert_eq!(v["ram"]["total"], json!(16u64 * 1024 * 1024 * 1024));
        assert_eq!(v["cpu"]["pct"], json!(23.0));
        assert_eq!(v["tunnel"], json!("https://abc.trycloudflare.com"));
        assert!(v["proses"][0]["nama"] == json!("excel.exe"), "proses: {:?}", v["proses"]);
        assert!(v["log"][0].as_str().unwrap().contains("contoh aksi"));
    }

    #[test]
    fn api_history_tiga_kolom() {
        let sh = shared_palsu();
        let v = api_history(&sh);
        assert_eq!(v["t"].as_array().unwrap().len(), 2);
        assert_eq!(v["cpu"].as_array().unwrap().len(), 2);
        assert_eq!(v["ram"].as_array().unwrap().len(), 2);
    }

    /// Routing + PIN: server asli + klien TcpStream asli.
    #[test]
    fn route_pin_dan_halaman() {
        use std::io::{Read, Write};
        let sh = Arc::new(Mutex::new(shared_palsu()));
        let pin: Option<String> = Some("1234".to_string());
        let handler: Arc<dyn Fn(&Request) -> Response + Send + Sync + 'static> = {
            let sh = sh.clone();
            let pin = pin.clone();
            Arc::new(move |req: &Request| route(req, &sh, pin.as_deref()))
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let _ = http::serve(listener, handler);
        });

        fn get(port: u16, path: &str) -> String {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
                .unwrap();
            let mut buf = String::new();
            s.read_to_string(&mut buf).unwrap();
            buf
        }

        // halaman HTML selalu bisa dibuka (tidak berisi data rahasia)
        let page = get(port, "/");
        assert!(page.contains("HTTP/1.1 200"), "{page}");
        assert!(page.contains("<!DOCTYPE html>"), "halaman harus utuh");

        // API tanpa pin -> 401
        let r401 = get(port, "/api/stats");
        assert!(r401.starts_with("HTTP/1.1 401"), "{r401}");

        // API dengan pin benar -> 200 + JSON stats
        let r200 = get(port, "/api/stats?pin=1234");
        assert!(r200.starts_with("HTTP/1.1 200"), "{r200}");
        assert!(r200.contains("\"ram\""), "{r200}");

        // pin salah -> 401
        let r401b = get(port, "/api/stats?pin=9999");
        assert!(r401b.starts_with("HTTP/1.1 401"), "{r401b}");

        // history dengan pin -> 200
        let rh = get(port, "/api/history?pin=1234");
        assert!(rh.contains("\"cpu\""), "{rh}");

        // path tak dikenal -> 404
        let r404 = get(port, "/api/tiada?pin=1234");
        assert!(r404.starts_with("HTTP/1.1 404"), "{r404}");
    }

    #[test]
    fn argumen_anak_meneruskan_flag() {
        let o = OpsiWeb {
            port: 8080,
            pin: Some("99".into()),
            internet: true,
            tanpa_optimasi: false,
            background: true,
            stop: false,
            telegram_test: false,
            menunggu_restart: false,
            diagnosa: false,
            config_path: None,
        };
        let a = argumen_anak(&o);
        assert!(a.contains(&"web".to_string()));
        assert!(a.contains(&"--port".to_string()) && a.contains(&"8080".to_string()));
        assert!(a.contains(&"--internet".to_string()));
    }
}
