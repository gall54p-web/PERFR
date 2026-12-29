//! tunnel - pengelolaan cloudflared (Quick Tunnel gratis, v0.4.0).
//!
//! cloudflared adalah program resmi Cloudflare. Ditangani di sini:
//! - dicari (sebelah exe / PATH) atau diunduh dari halaman rilis resmi,
//! - salinan lama (lebih tua dari +-120 hari) otomatis disegarkan,
//! - dijalankan dengan `tunnel --url http://127.0.0.1:PORT`, alamat
//!   https://xxxx.trycloudflare.com diparse dari keluarannya,
//! - mati -> dibuat ulang otomatis dengan jeda mundur (maks 10 menit).
//!
//! Thread `watch` menulis alamat ke Arc<Mutex<Option<String>>> yang
//! juga dipakai dashboard; loop web memantau perubahan itu untuk
//! memperbarui alamat_ip.txt + notifikasi Telegram.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// Umur maksimal salinan cloudflared milik kita sebelum disegarkan.
const MAKS_UMUR_SECS: u64 = 120 * 86400;

/// Tenggang menunggu tunnel siap (jaringan lambat diberi ruang).
const TUNNEL_TIMEOUT: Duration = Duration::from_secs(40);

/// Strategi menjalankan cloudflared (v0.5.2).
/// Tunnel yang "tidak mau tersambung sama sekali" biasanya karena
/// jaringan memblokir salah satu jalur: protokol QUIC (UDP) diblokir,
/// atau IPv6 jaringan rusak. Program kini MEMUTAR 4 cara koneksi dan
/// otomatis memakai yang berhasil.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Strategi {
    /// protokol otomatis (QUIC dulu) - default cloudflared
    Auto,
    /// paksa http2 - untuk jaringan yang memblokir UDP/QUIC
    Http2,
    /// http2 + edge hanya IPv4 - untuk jaringan IPv6-nya rusak
    Http2V4,
    /// hanya edge IPv4
    V4,
}

impl Strategi {
    pub fn semua() -> [Strategi; 4] {
        [Strategi::Auto, Strategi::Http2, Strategi::Http2V4, Strategi::V4]
    }

    pub fn label(self) -> &'static str {
        match self {
            Strategi::Auto => "protokol otomatis",
            Strategi::Http2 => "http2",
            Strategi::Http2V4 => "http2 + IPv4",
            Strategi::V4 => "IPv4",
        }
    }

    fn tambah_arg(self, cmd: &mut Command) {
        match self {
            Strategi::Auto => {}
            Strategi::Http2 => {
                cmd.arg("--protocol").arg("http2");
            }
            Strategi::Http2V4 => {
                cmd.arg("--protocol").arg("http2");
                cmd.arg("--edge-ip-version").arg("4");
            }
            Strategi::V4 => {
                cmd.arg("--edge-ip-version").arg("4");
            }
        }
    }
}

/// Thread watchdog tunnel: panggil `on_url(Some(url))` tiap alamat baru
/// dan `on_url(None)` saat terputus, lalu buat ulang otomatis.
///
/// v0.5.2: tiap percobaan gagal memakai CARA KONEKSI BERBEDA (rotasi
/// 4 strategi: otomatis -> http2 -> http2+IPv4 -> IPv4); cara yang
/// berhasil diingat untuk pemakaian berikutnya. Jeda mundur maksimal
/// 2 menit (dulu 10 menit - terlalu lama menunggu).
pub fn watch<F>(port: u16, on_url: F, log: fn(&str))
where
    F: Fn(Option<String>) + Send + 'static,
{
    let mut jeda = 5u64;
    let mut child: Option<Child> = None;
    let strategi = Strategi::semua();
    let mut idx = 0usize; // percobaan ke-n (untuk rotasi)
    let mut menang: Option<Strategi> = None;
    loop {
        if let Some(c) = child.as_mut() {
            // shortcut: prosesnya berhenti -> alamat mati, buat ulang
            let _ = c.wait();
            on_url(None);
            log("[!] Tunnel terputus, membuat ulang...");
            jeda = 5;
            menang = None; // mulai rotasi lagi dari awal
        }
        let s = menang.unwrap_or(strategi[idx % strategi.len()]);
        match start(port, s, log) {
            Some((c, url)) => {
                on_url(Some(url.clone()));
                log(&format!("[ok] Alamat internet: {url}"));
                jeda = 5;
                menang = Some(s);
                child = Some(c);
            }
            None => {
                child = None;
                menang = None;
                idx += 1;
                let berikut = strategi[idx % strategi.len()];
                log(&format!(
                    "[i] Cara koneksi berikutnya: {}",
                    berikut.label()
                ));
                jeda = (jeda.max(5) * 2).min(120);
            }
        }
        std::thread::sleep(Duration::from_secs(jeda));
    }
}

/// Jalankan cloudflared untuk satu quick tunnel dengan `strategi`
/// tertentu. Mengembalikan proses + alamat https; tunggu maksimal
/// TUNNEL_TIMEOUT detik sampai alamat muncul / koneksi terdaftar.
///
/// CATATAN PENTING: cloudflared menulis log - termasuk baris alamat
/// https://xxxx.trycloudflare.com dan "Registered tunnel connection" -
/// ke STDERR, bukan stdout. Program versi sebelumnya mempipe stdout
/// saja sehingga alamat tidak pernah ketemu; itu diperbaiki di v0.5.0.
/// Sejak v0.5.1 kegagalan juga DILAPORKAN: beberapa baris terakhir
/// cloudflared ditampilkan supaya penyebabnya (mis. diblokir antivirus/
/// jaringan) kelihatan di console / web.log.
pub fn start(port: u16, strategi: Strategi, log: fn(&str)) -> Option<(Child, String)> {
    let exe = ensure_cloudflared(log)?;
    log(&format!(
        "[i] cloudflared dipakai: {} (cara: {})",
        exe.display(),
        strategi.label()
    ));
    let mut cmd = Command::new(exe);
    cmd.args(["tunnel", "--url", &format!("http://127.0.0.1:{port}")])
        .arg("--no-autoupdate");
    strategi.tambah_arg(&mut cmd);
    cmd.stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            log(&format!("[X] Gagal menjalankan cloudflared: {e}"));
            return None;
        }
    };
    let err = child.stderr.take()?;
    let url = Arc::new(Mutex::new(None::<String>));
    let siap = Arc::new(Mutex::new(false));
    let ekor: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    {
        let url = url.clone();
        let siap = siap.clone();
        let ekor = ekor.clone();
        std::thread::spawn(move || {
            let reader = BufReader::new(err);
            for line in reader.lines().map_while(Result::ok) {
                if let Some(u) = cari_url(&line) {
                    if url.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
                        *url.lock().unwrap_or_else(|e| e.into_inner()) = Some(u);
                    }
                }
                // simpan baris terakhir untuk diagnosis bila gagal
                {
                    let mut e = ekor.lock().unwrap_or_else(|e| e.into_inner());
                    e.push(line.clone());
                    let lebih = e.len().saturating_sub(6);
                    if lebih > 0 {
                        e.drain(0..lebih);
                    }
                }
                let low = line.to_ascii_lowercase();
                if low.contains("registered tunnel connection") {
                    *siap.lock().unwrap_or_else(|e| e.into_inner()) = true;
                    // PENTING: JANGAN berhenti membaca di sini. Keluar dari
                    // loop akan menutup pipa stderr selagi cloudflared masih
                    // menulis log -> cloudflared mati (SIGPIPE) -> tunnel
                    // terputus beberapa detik setelah jalan. Terus kuras
                    // stderr sampai prosesnya benar-benar keluar (EOF).
                }
            }
            // EOF: proses cloudflared keluar
            *siap.lock().unwrap_or_else(|e| e.into_inner()) = true;
        });
    }
    // tunggu maks TUNNEL_TIMEOUT detik alamat muncul + terdaftar
    let batas = std::time::Instant::now() + TUNNEL_TIMEOUT;
    while std::time::Instant::now() < batas {
        if *siap.lock().unwrap_or_else(|e| e.into_inner()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let url = url.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match url {
        Some(u) => Some((child, u)),
        None => {
            log(&format!(
                "[X] Tunnel gagal dibuat dalam {} detik; akan dicoba lagi.",
                TUNNEL_TIMEOUT.as_secs()
            ));
            // tampilkan baris terakhir cloudflared supaya penyebabnya
            // kelihatan (mis. ERR koneksi, diblokir firewall/AV)
            for l in ekor.lock().unwrap_or_else(|e| e.into_inner()).iter() {
                log(&format!("    cloudflared: {}", potong(l, 110)));
            }
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
}

/// Tampilkan awal + akhir baris panjang (satu baris rapi).
fn potong(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let awal: String = s.chars().take(n / 2).collect();
        let akhir: String = s.chars().rev().take(n / 2).collect::<Vec<_>>().into_iter().rev().collect();
        format!("{awal} ... {akhir}")
    }
}

/// Cari alamat https://xxx.trycloudflare.com dalam satu baris keluaran.
pub fn cari_url(line: &str) -> Option<String> {
    // pola sederhana: "https://" + host trycloudflare.com
    for kata in line.split_whitespace() {
        let kata = kata.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != ':' && c != '.' && c != '-');
        if let Some(rest) = kata.strip_prefix("https://") {
            if rest.ends_with(".trycloudflare.com") && rest.len() > ".trycloudflare.com".len() {
                return Some(kata.to_string());
            }
        }
    }
    None
}

/// Cari cloudflared: sebelah exe, subfolder bin, lalu PATH.
pub fn find_cloudflared() -> Option<PathBuf> {
    let nama = if cfg!(windows) { "cloudflared.exe" } else { "cloudflared" };
    let mut v = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            v.push(dir.join(nama));
            v.push(dir.join("bin").join(nama));
        }
    }
    v.push(PathBuf::from(nama));
    for p in v {
        if p.is_file() {
            return Some(p);
        }
    }
    // PATH
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let kandidat = dir.join(nama);
        if kandidat.is_file() {
            return Some(kandidat);
        }
    }
    None
}

fn url_rilis() -> Option<(&'static str, &'static str)> {
    let (plat, mach) = (std::env::consts::OS, std::env::consts::ARCH);
    if plat == "windows" && (mach == "x86_64" || mach == "x64") {
        Some((
            "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-windows-amd64.exe",
            "cloudflared.exe",
        ))
    } else if plat == "linux" {
        match mach {
            "x86_64" | "amd64" => Some((
                "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-amd64",
                "cloudflared",
            )),
            "aarch64" | "arm64" => Some((
                "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-arm64",
                "cloudflared",
            )),
            _ => None,
        }
    } else {
        None
    }
}

fn jalur_lokal(nama: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    Some(dir.join(nama))
}

/// Unduh cloudflared ke sebelah exe bila belum ada.
pub fn download(log: fn(&str)) -> Option<PathBuf> {
    let (url, nama) = url_rilis()?;
    let dst = jalur_lokal(nama)?;
    if dst.is_file() {
        return Some(dst);
    }
    log("[i] Mengunduh cloudflared dari halaman resmi Cloudflare...");
    unduh_ke(&url, &dst)?;
    if !cfg!(windows) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755));
        }
    }
    log("[ok] cloudflared siap.");
    Some(dst)
}

/// Unduh ke file sementara lalu pindahkan (atomik sebisanya mungkin).
fn unduh_ke(url: &str, dst: &Path) -> Option<()> {
    let resp = match ureq::get(url).timeout(Duration::from_secs(120)).call() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[X] Unduhan cloudflared gagal: {e}");
            return None;
        }
    };
    let sementara = dst.with_extension("unduh");
    let mut f = std::fs::File::create(&sementara).ok()?;
    use std::io::Write;
    let mut reader = resp.into_reader();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = match std::io::Read::read(&mut reader, &mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => {
                let _ = std::fs::remove_file(&sementara);
                return None;
            }
        };
        if f.write_all(&buf[..n]).is_err() {
            let _ = std::fs::remove_file(&sementara);
            return None;
        }
    }
    let ukuran = std::fs::metadata(&sementara).ok()?.len();
    if ukuran < 5 * 1024 * 1024 {
        let _ = std::fs::remove_file(&sementara);
        return None; // unduhan tidak wajar
    }
    std::fs::rename(&sementara, dst).ok()
}

/// Pastikan cloudflared ada (unduh bila perlu) lalu segarkan bila tua.
pub fn ensure_cloudflared(log: fn(&str)) -> Option<PathBuf> {
    if let Some(exe) = find_cloudflared() {
        segarkan_bila_tua(&exe, log);
        return Some(exe);
    }
    download(log)
}

/// Ganti salinan cloudflared yang sudah tua (>120 hari) versi terbaru.
/// Gagal mengunduh bukan masalah: versi lama tetap dipakai.
fn segarkan_bila_tua(exe: &Path, log: fn(&str)) {
    let Ok(meta) = std::fs::metadata(exe) else {
        return
    };
    let Ok(modif) = meta.modified() else {
        return
    };
    let umur = SystemTime::now().duration_since(modif).unwrap_or(Duration::ZERO);
    if umur.as_secs() < MAKS_UMUR_SECS {
        return;
    }
    // hanya salinan milik kita (sebelah exe) yang disegarkan
    let Some((url, _)) = url_rilis() else {
        return
    };
    let Some(nama) = exe.file_name().and_then(|n| n.to_str()) else {
        return
    };
    let Some(dari_kita) = jalur_lokal(nama) else {
        return
    };
    if exe != &dari_kita {
        return; // milik PATH/winget: biarkan diperbarui pengelolanya sendiri
    }
    log(&format!(
        "[i] cloudflared sudah {} hari - mengunduh versi terbaru...",
        umur.as_secs() / 86400
    ));
    let sementara = exe.with_extension("baru");
    if unduh_ke(&url, &sementara).is_some() {
        if std::fs::rename(&sementara, exe).is_ok() {
            log("[ok] cloudflared diperbarui.");
            return;
        }
    }
    let _ = std::fs::remove_file(&sementara);
    log("[!] Menyegarkan cloudflared gagal; lanjut dengan versi lama.");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cari_url_dari_baris_cloudflared() {
        // baris asli cloudflared (berantakan dengan tanda baca):
        let line = "|  https://contoh-pc-abc123.trycloudflare.com  |";
        assert_eq!(
            cari_url(line),
            Some("https://contoh-pc-abc123.trycloudflare.com".to_string())
        );
        let line2 = "2026-12-29T00:00:00Z INF +-----------------------------------------------------------------------------------------------+";
        assert_eq!(cari_url(line2), None);
        assert_eq!(cari_url("biasa saja"), None);
    }

    #[test]
    fn strategi_rotasi_melingkar() {
        let s = Strategi::semua();
        assert_eq!(s.len(), 4);
        // rotasi index 0..7 harus melingkar dengan benar
        let urutan: Vec<&str> = (0..8).map(|i| s[i % 4].label()).collect();
        assert_eq!(
            urutan,
            vec!["protokol otomatis", "http2", "http2 + IPv4", "IPv4",
                 "protokol otomatis", "http2", "http2 + IPv4", "IPv4"]
        );
    }

    /// Verifikasi argumen cloudflared per strategi lewat format debug
    /// command (Command tidak bisa dibaca - uji lewat label unik).
    #[test]
    fn strategi_label_unik() {
        let semua = Strategi::semua();
        let mut label: Vec<&str> = semua.iter().map(|s| s.label()).collect();
        label.sort();
        label.dedup();
        assert_eq!(label.len(), 4, "semua label harus unik");
    }
}
