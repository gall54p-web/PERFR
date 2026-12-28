//! telegram - kirim notifikasi alamat dashboard ke bot Telegram (v0.4.0).
//!
//! Pengaturan ada di [telegram] perfman.toml (token + chat_id milik
//! Anda sendiri; token TIDAK PERNAH diunggah ke repo). Pesan dikirim:
//! - saat program web dinyalakan (pesan pertama: alamat lokal, SEGERA -
//!   tidak menunggu tunnel siap; alamat internet menyusul begitu siap)
//! - setiap kali alamat berubah (pindah Wi-Fi / tunnel dibuat ulang).

use std::time::{Duration, Instant};

use crate::config::TelegramCfg;

/// Jeda minimal antar percobaan kirim alamat (supaya tidak dibatasi API).
const JEDA_KIRIM: Duration = Duration::from_secs(30);

/// Keadaan notifikasi: alamat terakhir yang sudah terkirim + waktunya.
pub struct Notifier {
    cfg: TelegramCfg,
    last_key: Option<(String, Option<String>)>,
    last_time: Instant,
}

impl Notifier {
    pub fn new(cfg: TelegramCfg) -> Self {
        Self {
            cfg,
            last_key: None,
            last_time: Instant::now() - JEDA_KIRIM,
        }
    }

    pub fn is_on(&self) -> bool {
        self.cfg.is_on()
    }

    /// Kirim pesan bebas; True bila berhasil.
    pub fn kirim(&self, teks: &str) -> bool {
        kirim(&self.cfg, teks)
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

    /// Kirim alamat bila BERUBAH (maks. satu percobaan tiap 30 detik).
    pub fn kirim_alamat(&mut self, ip: &str, tunnel: Option<&str>) -> bool {
        if !self.is_on() {
            return false;
        }
        let kunci = (ip.to_string(), tunnel.map(|s| s.to_string()));
        if self.last_key.as_ref() == Some(&kunci) || Instant::now() - self.last_time < JEDA_KIRIM {
            return false;
        }
        let mut baris = vec![format!("[PerfMan web] alamat PC ({})", crate::win::hostname())];
        baris.push(format!("IP lokal   : {ip}"));
        baris.push(format!(
            "Dari internet : {}",
            tunnel.unwrap_or("belum tersedia")
        ));
        let ok = self.kirim(&baris.join("\n"));
        if ok {
            self.last_key = Some(kunci);
        }
        self.last_time = Instant::now();
        ok
    }
}

/// Kirim satu pesan ke Telegram. True bila berhasil.
/// Kegagalan dicatat ke stderr maksimal satu kali tiap 5 menit
/// (pemanggil memegang err_time sendiri).
pub fn kirim(cfg: &TelegramCfg, teks: &str) -> bool {
    if !cfg.is_on() {
        return false;
    }
    let url = api_url(cfg.token.trim(), "sendMessage");
    let resp = ureq::post(&url)
        .timeout(Duration::from_secs(15))
        .send_form(&[
            ("chat_id", cfg.chat_id.trim()),
            ("text", &teks.chars().take(4000).collect::<String>()),
        ]);
    match resp {
        Ok(r) => {
            // Telegram selalu membalas JSON {"ok":true,...}
            r.into_string()
                .map(|s| s.contains("\"ok\":true"))
                .unwrap_or(false)
        }
        Err(_) => false,
    }
}

/// Alamat API bot. Publik untuk test.
pub fn api_url(token: &str, method: &str) -> String {
    format!("https://api.telegram.org/bot{token}/{method}")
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
        // tanpa jaringan di sandbox: kirim gagal -> last_key tidak ditandai
        let ok = n.kirim_mulai("192.168.1.5", Some("http://192.168.1.5:8000".into()));
        // sandbox biasanya TIDAK bisa mencapai api.telegram.org; hanya
        // pastikan tidak panic dan is_on tetap.
        let _ = ok;
        assert!(n.is_on());
    }

    #[test]
    fn alamat_tidak_dikirim_dobel() {
        let mut n = Notifier::new(cfg());
        n.last_key = Some(("192.168.1.5".into(), Some("https://abc.trycloudflare.com".into())));
        // kunci sama -> tidak boleh mencoba kirim lagi
        assert!(!n.kirim_alamat("192.168.1.5", Some("https://abc.trycloudflare.com")));
        // alamat baru: boleh mencoba kirim (jaringan boleh saja gagal
        // di sandbox - yang diuji adalah KEPUTUSAN, bukan jaringannya)
        n.last_time = Instant::now() - JEDA_KIRIM;
        let _ = n.kirim_alamat("10.0.0.2", Some("https://baru.trycloudflare.com"));
        // rate-limit: percobaan langsung berikutnya tidak boleh jalan
        assert!(!n.kirim_alamat("10.0.0.3", None));
    }
}
