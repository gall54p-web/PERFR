//! telegram - kirim notifikasi alamat dashboard ke bot Telegram (v0.4.0).
//!
//! Pengaturan token + chat_id: bagian [telegram] di perfman.toml, ATAU
//! (v0.5.1) file `config_telegram.txt` warisan program CekPC lama -
//! cukup salin file itu ke sebelah perfman.exe atau ke folder
//! %APPDATA%\perfman-rs - isi yang masih kosong diambil dari sana.
//!
//! Pesan dikirim:
//! - saat program web dinyalakan (pesan pertama: alamat lokal, SEGERA -
//!   tidak menunggu tunnel siap; alamat internet menyusul begitu siap;
//!   kegagalan dikirim ulang beberapa kali)
//! - setiap kali alamat berubah (pindah Wi-Fi / tunnel dibuat ulang).
//!
//! Kegagalan kirim kini DILAPORKAN dengan penyebab persisnya (DNS,
//! timeout, token salah 401, "chat not found", dst.) ke console/web.log,
//! maksimal satu catatan tiap 5 menit - sebelumnya program gagal
//! diam-diam sehingga tidak ketahuan kenapa bot tidak mengirim apa pun.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::config::TelegramCfg;

/// Jeda minimal antar percobaan kirim alamat (supaya tidak dibatasi API).
const JEDA_KIRIM: Duration = Duration::from_secs(30);
/// Jeda minimal antar catatan kegagalan (log tidak banjir).
const JEDA_LOG_ERR: Duration = Duration::from_secs(300);

/// Keadaan notifikasi: alamat terakhir yang sudah terkirim + waktunya.
pub struct Notifier {
    cfg: TelegramCfg,
    last_key: Option<(String, Option<String>)>,
    last_time: Instant,
    err_time: Instant,
}

impl Notifier {
    pub fn new(cfg: TelegramCfg) -> Self {
        Self {
            cfg,
            last_key: None,
            last_time: Instant::now() - JEDA_KIRIM,
            err_time: Instant::now() - JEDA_LOG_ERR,
        }
    }

    pub fn is_on(&self) -> bool {
        self.cfg.is_on()
    }

    pub fn cfg(&self) -> &TelegramCfg {
        &self.cfg
    }

    /// Kirim pesan bebas; True bila berhasil. Kegagalan dicatat dengan
    /// penyebab persisnya (maks. satu catatan tiap 5 menit).
    pub fn kirim(&mut self, teks: &str) -> bool {
        match kirim_result(&self.cfg, teks) {
            Ok(()) => true,
            Err(e) => {
                if Instant::now() - self.err_time >= JEDA_LOG_ERR {
                    self.err_time = Instant::now();
                    eprintln!("[!] Gagal mengirim ke Telegram: {e}");
                }
                false
            }
        }
    }

    /// Pesan pertama saat program dinyalakan - dikirim SEGERA.
    /// Alamat internet sengaja tidak ditunggu (lihat modul doc).
    pub fn kirim_mulai(&mut self, ip: &str, wifi: Option<String>) -> bool {
        let mut baris = vec![format!("[PerfMan web v{}] aktif", env!("CARGO_PKG_VERSION"))];
        baris.push(format!("IP lokal   : {ip}"));
        if let Some(w) = wifi {
            baris.push(format!("Satu Wi-Fi : {w}"));
        }
        baris.push("Dari internet : menyusul - dikirim lagi begitu tunnel siap".into());
        let ok = self.kirim(&baris.join("\n"));
        if ok {
            self.last_key = Some((ip.to_string(), None));
        }
        // last_time TIDAK diisi: pesan alamat internet (tunnel) boleh
        // langsung menyusul tanpa menunggu jeda rate-limit.
        self.last_time = Instant::now() - JEDA_KIRIM;
        ok
    }

    /// Keputusan pengiriman TANPA mengirim (dedup terhadap alamat
    /// terakhir + jeda 30 detik): kembalikan alamat yang HARUS dikirim
    /// oleh thread lain (non-blocking, v0.5.3 - kolektor tidak boleh
    /// menunggu jaringan).
    pub fn siap_kirim(&mut self, ip: &str, tunnel: Option<&str>) -> Option<(String, Option<String>)> {
        if !self.is_on() {
            return None;
        }
        let kunci = (ip.to_string(), tunnel.map(|s| s.to_string()));
        if self.last_key.as_ref() == Some(&kunci) || Instant::now() - self.last_time < JEDA_KIRIM {
            return None;
        }
        self.last_key = Some(kunci.clone());
        self.last_time = Instant::now();
        Some(kunci)
    }

    /// Kirim alamat bila BERUBAH (maks. satu percobaan tiap 30 detik).
    /// Versi MEMBLOKIR - dipakai test; kolektor memakai siap_kirim +
    /// pengiriman di thread terpisah.
    pub fn kirim_alamat(&mut self, ip: &str, tunnel: Option<&str>) -> bool {
        let Some((ip_k, tun_k)) = self.siap_kirim(ip, tunnel) else {
            return false;
        };
        let teks = pesan_alamat(&ip_k, tun_k.as_deref());
        self.kirim(&teks)
    }

    /// Tandai alamat sebagai sudah terkirim / tidak perlu dikirim,
    /// supaya kolektor tidak mengirim alamat lokal dua kali berturut.
    pub fn tandai(&mut self, ip: &str, tunnel: Option<&str>) {
        self.last_key = Some((ip.to_string(), tunnel.map(|s| s.to_string())));
    }
}

/// Kirim satu pesan ke Telegram; Err berisi penyebab persis gagalnya.
pub fn kirim_result(cfg: &TelegramCfg, teks: &str) -> Result<(), String> {
    if !cfg.is_on() {
        return Err("token / chat_id belum terisi".into());
    }
    let url = api_url(cfg.token.trim(), "sendMessage");
    let resp = ureq::post(&url)
        .timeout(Duration::from_secs(15))
        .send_form(&[
            ("chat_id", cfg.chat_id.trim()),
            ("text", &teks.chars().take(4000).collect::<String>()),
        ]);
    match resp {
        Ok(r) => match r.into_string() {
            // Telegram membalas JSON; ok=false berisi description mis.
            // "Unauthorized" (token salah) / "chat not found".
            Ok(s) if s.contains("\"ok\":true") => Ok(()),
            Ok(s) => Err(format!("bot menolak: {}", ringkas_json(&s))),
            Err(e) => Err(format!("baca balasan gagal: {e}")),
        },
        Err(e) => Err(format!("{e}")),
    }
}

/// Ambil "description" dari balasan JSON error Telegram, sebisanya.
fn ringkas_json(s: &str) -> String {
    if let Some(i) = s.find("\"description\"") {
        let rest = s[i + "\"description\"".len()..].trim_start();
        if let Some(rest) = rest.strip_prefix(':').map(|r| r.trim_start()) {
            if let Some(rest) = rest.strip_prefix('"') {
                if let Some(end) = rest.find('"') {
                    return rest[..end].to_string();
                }
            }
        }
    }
    s.chars().take(120).collect()
}

/// Kirim satu pesan ke Telegram. True bila berhasil. (Sarana lama;
/// kirim_result memberi penyebab gagalnya.)
pub fn kirim(cfg: &TelegramCfg, teks: &str) -> bool {
    kirim_result(cfg, teks).is_ok()
}

/// Alamat API bot. Publik untuk test.
pub fn api_url(token: &str, method: &str) -> String {
    format!("https://api.telegram.org/bot{token}/{method}")
}

/// Susun pesan alamat PC (dipakai kolektor web + test).
pub fn pesan_alamat(ip: &str, tunnel: Option<&str>) -> String {
    let mut baris = vec![format!("[PerfMan web] alamat PC ({})", crate::win::hostname())];
    baris.push(format!("IP lokal   : {ip}"));
    baris.push(format!(
        "Dari internet : {}",
        tunnel.unwrap_or("belum tersedia")
    ));
    baris.join("\n")
}

/// Apakah jaringan ini dapat mencapai api.telegram.org (diagnosis awal;
/// bukan keharusan). Err berisi penyebabnya.
pub fn tes_koneksi() -> Result<(), String> {
    let mulai = Instant::now();
    match ureq::get("https://api.telegram.org")
        .timeout(Duration::from_secs(15))
        .call()
    {
        Ok(_) => Ok(()),
        Err(e) => Err(format!("{e} ({} detik)", mulai.elapsed().as_secs())),
    }
}

// ------------------------------------------------------------------
// config_telegram.txt warisan program CekPC (v0.5.1)
// ------------------------------------------------------------------

/// Path config_telegram.txt yang dicari: folder data %APPDATA%\perfman-rs,
/// sebelah exe, lalu folder kerja.
pub fn path_config_lama() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(dir) = crate::state::data_dir() {
        v.push(dir.join("config_telegram.txt"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            v.push(d.join("config_telegram.txt"));
        }
    }
    v.push(PathBuf::from("config_telegram.txt"));
    v
}

/// Inti parsing config lama (murni, tanpa fs - supaya bisa diuji):
/// baris `token=...` dan `chat_id=...`, kunci tak peka huruf besar,
/// baris komentar # diabaikan.
pub fn parse_config_lama(teks: &str) -> (String, String) {
    let (mut token, mut chat) = (String::new(), String::new());
    for line in teks.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((kunci, nilai)) = line.split_once('=') else {
            continue
        };
        match kunci.trim().to_ascii_lowercase().as_str() {
            "token" => token = nilai.trim().to_string(),
            "chat_id" | "chatid" => chat = nilai.trim().to_string(),
            _ => {}
        }
    }
    (token, chat)
}

/// Baca token & chat_id dari file config_telegram.txt lama yang ditemukan.
pub fn baca_config_lama() -> Option<(String, String)> {
    for p in path_config_lama() {
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue
        };
        let (token, chat) = parse_config_lama(&text);
        if !token.is_empty() || !chat.is_empty() {
            return Some((token, chat));
        }
    }
    None
}

/// Isi bagian [telegram] yang masih kosong dari config_telegram.txt lama
/// (tanpa menimpa yang sudah terisi). Kembalikan path file yang dipakai
/// (untuk dicatat ke log). Inti keputusannya (gabung_isi) murni.
pub fn gabung_config_lama(mut cfg: TelegramCfg) -> (TelegramCfg, Option<PathBuf>) {
    if cfg.token.trim().is_empty() || cfg.chat_id.trim().is_empty() {
        for p in path_config_lama() {
            if let Ok(text) = std::fs::read_to_string(&p) {
                if gabung_isi(&mut cfg, &text) {
                    return (cfg, Some(p));
                }
            }
        }
    }
    (cfg, None)
}

/// Isi cfg dari teks config lama bila ada bidang yang kosong;
/// true bila cfg menjadi lengkap.
fn gabung_isi(cfg: &mut TelegramCfg, teks: &str) -> bool {
    let (token, chat) = parse_config_lama(teks);
    if cfg.token.trim().is_empty() && !token.is_empty() {
        cfg.token = token;
    }
    if cfg.chat_id.trim().is_empty() && !chat.is_empty() {
        cfg.chat_id = chat;
    }
    cfg.is_on()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> TelegramCfg {
        TelegramCfg { token: "123:ABC".into(), chat_id: "42".into() }
    }

    #[test]
    fn api_url_benar() {
        assert_eq!(
            api_url("123:ABC", "sendMessage"),
            "https://api.telegram.org/bot123:ABC/sendMessage"
        );
    }

    #[test]
    fn notifier_off_tanpa_config() {
        let mut n = Notifier::new(TelegramCfg::default());
        assert!(!n.is_on());
        assert!(!n.kirim("tes")); // tanpa token: tidak pernah dikirim
        assert!(!n.kirim_alamat("192.168.1.5", None));
    }

    #[test]
    fn kirim_mulai_menandai_alamat_lokal() {
        let mut n = Notifier::new(cfg());
        assert!(n.is_on());
        let _ = n.kirim_mulai("192.168.1.5", Some("http://192.168.1.5:8000".into()));
        assert!(n.is_on());
    }

    #[test]
    fn alamat_tidak_dikirim_dobel() {
        let mut n = Notifier::new(cfg());
        n.tandai("192.168.1.5", Some("https://abc.trycloudflare.com"));
        assert!(n.siap_kirim("192.168.1.5", Some("https://abc.trycloudflare.com")).is_none());
        n.last_time = Instant::now() - JEDA_KIRIM;
        assert!(n.siap_kirim("10.0.0.2", Some("https://baru.trycloudflare.com")).is_some());
        assert!(n.siap_kirim("10.0.0.3", None).is_none()); // rate-limit
    }

    /// siap_kirim menandai optimistik (anti-spam): alamat sama tidak
    /// dikirim ulang walau pengiriman sebelumnya gagal.
    #[test]
    fn siap_kirim_menandai_optimistik() {
        let mut n = Notifier::new(cfg());
        n.last_time = Instant::now() - JEDA_KIRIM;
        let k = n.siap_kirim("192.168.1.5", None);
        assert_eq!(k, Some(("192.168.1.5".to_string(), None)));
        // langsung coba lagi -> tidak boleh dikirim ulang
        assert!(n.siap_kirim("192.168.1.5", None).is_none());
    }

    #[test]
    fn pesan_alamat_memuat_komponen() {
        let t = pesan_alamat("192.168.1.5", Some("https://abc.trycloudflare.com"));
        assert!(t.contains("192.168.1.5") && t.contains("abc.trycloudflare.com"), "{t}");
        let t2 = pesan_alamat("10.0.0.1", None);
        assert!(t2.contains("belum tersedia") && !t2.contains("trycloudflare"), "{t2}");
    }

    /// Pesan mulai berhasil -> tandai -> alamat lokal tidak dikirim ulang.
    #[test]
    fn tandai_mencegah_kirim_ulang_lokal() {
        let mut n = Notifier::new(cfg());
        n.tandai("192.168.1.5", None);
        n.last_time = Instant::now() - JEDA_KIRIM;
        assert!(!n.kirim_alamat("192.168.1.5", None));
    }

    #[test]
    fn ringkas_json_description() {
        let s = r#"{"ok":false,"error_code":401,"description":"Unauthorized"}"#;
        assert_eq!(ringkas_json(s), "Unauthorized");
        assert_eq!(ringkas_json("bukan json"), "bukan json");
    }

    /// Parsing config_telegram.txt lama (format CekPC).
    #[test]
    fn parse_config_lama_format_cekpc() {
        let teks = "# CekPC - pengaturan\n\nTOKEN =  abc123 \nchat_id=194\nlain=x\n";
        let (token, chat) = parse_config_lama(teks);
        assert_eq!(token, "abc123");
        assert_eq!(chat, "194");
        let (kosong1, kosong2) = parse_config_lama("# saja\n\n");
        assert_eq!((kosong1.as_str(), kosong2.as_str()), ("", ""));
    }

    /// gabung_isi: mengisi yang kosong, tidak menimpa yang sudah ada.
    #[test]
    fn gabung_isi_mengisi_tanpa_menimpa() {
        // toml kosong -> terisi dari config lama
        let mut kosong = TelegramCfg::default();
        assert!(gabung_isi(&mut kosong, "token=t-lama\nchat_id=c-lama\n"));
        assert_eq!((kosong.token.as_str(), kosong.chat_id.as_str()), ("t-lama", "c-lama"));

        // toml sudah penuh -> TIDAK ditimpa config lama
        let mut penuh = cfg();
        assert!(gabung_isi(&mut penuh, "token=t-lama\nchat_id=c-lama\n"));
        assert_eq!((penuh.token.as_str(), penuh.chat_id.as_str()), ("123:ABC", "42"));

        // setengah terisi: hanya bidang kosong yang diambil
        let mut setengah = TelegramCfg { token: "milik-toml".into(), chat_id: String::new() };
        assert!(gabung_isi(&mut setengah, "token=t-lama\nchat_id=c-lama\n"));
        assert_eq!(
            (setengah.token.as_str(), setengah.chat_id.as_str()),
            ("milik-toml", "c-lama")
        );
    }

    /// File config lama di folder data terbaca bila ada (fs-level).
    #[test]
    fn baca_config_lama_dari_folder_data() {
        // buat file di folder kerja saat test berjalan (kandidat terakhir)
        let nama = "config_telegram.txt";
        std::fs::write(nama, "token=t-tes\nchat_id=123\n").unwrap();
        let hasil = baca_config_lama();
        let _ = std::fs::remove_file(nama);
        let cocok = matches!(&hasil, Some((t, c)) if t == "t-tes" && c == "123");
        assert!(cocok, "hasil: {:?}", hasil);
    }
}
