//! updater - PEMBARUAN OTOMATIS dari GitHub (v0.5.0).
//!
//! Sama seperti program CekPC lama: mode web mengecek repo GitHub
//! (gall54p-web/PERFR) 20 detik setelah dinyalakan lalu tiap 6 jam.
//! Bila version.txt di repo lebih baru dari versi yang terpasang:
//! 1. unduh perfman.exe dari rilis resmi GitHub (releases/latest),
//! 2. periksa keabsahan filenya (header PE "MZ" + ukuran wajar),
//! 3. simpan versi lama sebagai perfman.exe.lama (cadangan),
//! 4. ganti file, lalu jalankan ulang dirinya sendiri dengan argumen
//!    yang sama - instance baru otomatis menunggu port lepas.
//! Kabar "Memasang pembaruan..." juga dikirim ke Telegram.
//!
//! Versi terbaru dibaca dari file version.txt di branch main (fallback:
//! jsdelivr). Bagi pengembang: saat menerbitkan versi baru, naikkan
//! Cargo.toml DAN version.txt bersamaan.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};

use crate::config::TelegramCfg;

/// Jeda antar pemeriksaan pembaruan.
pub const UPDATE_INTERVAL: Duration = Duration::from_secs(6 * 3600);
/// Jeda sebelum pemeriksaan pertama setelah program dinyalakan.
pub const UPDATE_DELAY: Duration = Duration::from_secs(20);

const REPO: &str = "gall54p-web/PERFR";

/// Ubah "0.10.2" menjadi (0,10,2) supaya pembandingan versi benar.
pub fn versi_tuple(v: &str) -> (u64, u64, u64) {
    let mut hasil = (0, 0, 0);
    for (i, part) in v.trim().split('.').enumerate() {
        if i > 2 {
            break;
        }
        let n = part.trim().parse::<u64>().unwrap_or(0);
        match i {
            0 => hasil.0 = n,
            1 => hasil.1 = n,
            _ => hasil.2 = n,
        }
    }
    hasil
}

/// Dua sumber version.txt (raw GitHub dulu, jsdelivr sebagai cadangan).
pub fn url_version_txt() -> Vec<String> {
    vec![
        format!("https://raw.githubusercontent.com/{REPO}/main/version.txt"),
        format!("https://cdn.jsdelivr.net/gh/{REPO}@main/version.txt"),
    ]
}

/// Alamat unduhan exe untuk TAG versi tertentu (v0.5.0 dst).
/// Sengaja bukan "releases/latest": unduhan harus persis versi yang
/// dibaca dari version.txt, supaya mustahil "turun versi" saat rilis
/// CI baru masih sedang dibangun (404 -> coba lagi 6 jam lagi).
pub fn url_exe_versi(v: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/v{v}/perfman.exe")
}

fn ambil_teks(url: &str) -> Option<String> {
    let resp = ureq::get(url)
        .timeout(Duration::from_secs(15))
        .call()
        .ok()?;
    let mut s = String::new();
    resp.into_reader()
        .take(64 * 1024)
        .read_to_string(&mut s)
        .ok()?;
    Some(s)
}

/// Baca version.txt di repo; kembalikan nomor versi baru atau None.
pub fn cek_versi_baru() -> Option<String> {
    let kini = versi_tuple(env!("CARGO_PKG_VERSION"));
    for u in url_version_txt() {
        if let Some(t) = ambil_teks(&u) {
            let v = t.trim();
            if !v.is_empty() && versi_tuple(v) > kini {
                return Some(v.to_string());
            }
        }
    }
    None
}

/// Apakah bytes tampak seperti exe Windows yang utuh (header PE + ukuran).
pub fn exe_tampak_valid(bytes: &[u8]) -> bool {
    bytes.len() > 1_000_000 && bytes.starts_with(b"MZ")
}

/// Unduh perfman.exe versi `v` dari rilis resmi (ikuti redirect GitHub).
pub fn unduh_exe_versi(v: &str) -> Result<Vec<u8>> {
    let url = url_exe_versi(v);
    let resp = ureq::get(&url)
        .timeout(Duration::from_secs(180))
        .call()
        .map_err(|e| anyhow!("permintaan gagal: {e}"))?;
    let mut buf = Vec::new();
    resp.into_reader()
        .take(64 * 1024 * 1024)
        .read_to_end(&mut buf)?;
    if !exe_tampak_valid(&buf) {
        bail!("unduhan bukan exe yang valid");
    }
    Ok(buf)
}

/// Ganti exe yang sedang berjalan: file lama di-rename jadi .lama
/// (Windows mengizinkan rename exe yang sedang berjalan), lalu exe baru
/// ditulis di jalur aslinya. Kembalikan jalur cadangan.
pub fn pasang_exe_baru(isi: &[u8]) -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    ganti_file(&exe, isi)
}

/// Inti penggantian file (dipisah supaya bisa diuji pada file biasa).
fn ganti_file(exe: &std::path::Path, isi: &[u8]) -> Result<PathBuf> {
    let nama = exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("perfman.exe");
    let lama = exe.with_file_name(format!("{nama}.lama"));
    let _ = std::fs::remove_file(&lama); // cadangan yang lebih lama dibuang
    std::fs::rename(exe, &lama)?;
    std::fs::write(exe, isi)?;
    Ok(lama)
}

/// Argumen saat ini tanpa --menunggu-restart (untuk diteruskan ke anak).
pub fn restart_args_saat_ini() -> Vec<String> {
    std::env::args()
        .skip(1)
        .filter(|a| a != "--menunggu-restart")
        .collect()
}

/// Jalankan instance baru (exe baru sudah terpasang) lalu matikan yang ini.
/// Instance baru diberi --menunggu-restart supaya sabar menunggu port.
pub fn mulai_ulang(args: &[String]) -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let mut cmd = Command::new(&exe);
    cmd.args(args).arg("--menunggu-restart");
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    if cfg!(windows) {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(
                windows::Win32::System::Threading::CREATE_NO_WINDOW.0 as u32,
            );
        }
    }
    // catatan instance baru lanjut tersimpan di web.log
    if let Some(dir) = crate::state::data_dir() {
        if let Ok(f) = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(dir.join("web.log"))
        {
            cmd.stdout(Stdio::from(f));
        }
        if let Ok(f) = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(dir.join("web.log"))
        {
            cmd.stderr(Stdio::from(f));
        }
    }
    let _ = cmd.spawn()?;
    std::process::exit(0);
}

/// Loop pembaruan: jalankan di thread terpisah dari mode web.
pub fn update_loop(
    restart_args: Vec<String>,
    tg: TelegramCfg,
    log: fn(&str),
) {
    std::thread::sleep(UPDATE_DELAY);
    loop {
        if let Some(v) = cek_versi_baru() {
            log(&format!("[i] Versi baru di GitHub: v{v}. Mengunduh & memasang..."));
            crate::telegram::kirim(
                &tg,
                &format!(
                    "[PerfMan web] Memasang pembaruan v{v} dari GitHub. \
                     Program akan menjalankan ulang dirinya sendiri."
                ),
            );
            match unduh_exe_versi(&v).and_then(|isi| pasang_exe_baru(&isi)) {
                Ok(lama) => {
                    log(&format!(
                        "[ok] v{v} terpasang (cadangan: {}). Memulai ulang...",
                        lama.display()
                    ));
                    if let Err(e) = mulai_ulang(&restart_args) {
                        log(&format!("[X] Gagal memulai ulang: {e}"));
                        log("    Jalankan MULAI-WEB.bat untuk memakai versi baru.");
                    }
                }
                Err(e) => {
                    log(&format!("[X] Pembaruan gagal ({e}); dicoba lagi 6 jam lagi."));
                }
            }
        }
        std::thread::sleep(UPDATE_INTERVAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versi_tuple_banding() {
        assert!(versi_tuple("0.5.0") > versi_tuple("0.4.1"));
        assert!(versi_tuple("1.10") > versi_tuple("1.9"));
        assert!(versi_tuple("0.5") == (0, 5, 0));
        assert!(versi_tuple("2") == (2, 0, 0));
        assert_eq!(versi_tuple("bogus"), (0, 0, 0));
    }

    #[test]
    fn url_benar() {
        assert_eq!(
            url_version_txt()[0],
            "https://raw.githubusercontent.com/gall54p-web/PERFR/main/version.txt"
        );
        assert_eq!(
            url_exe_versi("0.5.0"),
            "https://github.com/gall54p-web/PERFR/releases/download/v0.5.0/perfman.exe"
        );
    }

    /// Penggantian file: lama menjadi .lama, isi baru tertulis utuh.
    #[test]
    fn ganti_file_bekerja() {
        use std::path::PathBuf;
        let dir = std::env::temp_dir().join("pf_updater_test");
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("perfman.exe");
        std::fs::write(&exe, b"versi-lama").unwrap();
        let lama = ganti_file(&exe, b"versi-baru-yang-lebih-panjang").unwrap();
        assert_eq!(lama, PathBuf::from(dir.join("perfman.exe.lama")));
        assert_eq!(std::fs::read(&exe).unwrap(), b"versi-baru-yang-lebih-panjang");
        assert_eq!(std::fs::read(&lama).unwrap(), b"versi-lama");
        // penggantian kedua: cadangan lama ditimpa
        let lama2 = ganti_file(&exe, b"ketiga").unwrap();
        assert_eq!(std::fs::read(&lama2).unwrap(), b"versi-baru-yang-lebih-panjang");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exe_tampak_valid_check() {
        assert!(!exe_tampak_valid(b"MZ"));
        let mut kecil = vec![b'M', b'Z'];
        kecil.resize(1024, 0);
        assert!(!exe_tampak_valid(&kecil)); // terlalu kecil
        let mut ok = vec![b'M', b'Z'];
        ok.resize(2 * 1024 * 1024, 0x90);
        assert!(exe_tampak_valid(&ok));
        let mut bukan_pe = vec![0u8; 2 * 1024 * 1024];
        bukan_pe[0] = b'X';
        assert!(!exe_tampak_valid(&bukan_pe)); // tanpa header MZ
    }

    #[test]
    fn restart_args_menolak_flag_ganda() {
        // filter harus membuang --menunggu-restart agar tidak menumpuk
        let f = |args: Vec<&str>| -> Vec<String> {
            args.into_iter()
                .filter(|a| *a != "--menunggu-restart")
                .map(String::from)
                .collect()
        };
        let hasil = f(vec!["web", "--internet", "--menunggu-restart"]);
        assert_eq!(hasil, vec!["web".to_string(), "--internet".to_string()]);
    }
}
