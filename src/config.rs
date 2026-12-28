//! config - file konfigurasi TOML + nilai default bawaan.
//!
//! Urutan pencarian (yang pertama ketemu dipakai):
//! 1. opsi --config FILE
//! 2. %APPDATA%\perfman-rs\perfman.toml
//! 3. perfman.toml di sebelah file exe
//! 4. perfman.toml di folder kerja saat ini
//! 5. jika tidak ada -> default bawaan (perintah `perfman init` membuat file)

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Deserialize;

use crate::util::{parse_priority, Priority};

// ------------------------------------------------------------------
// struktur config
// ------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub interval_secs: u64,
    pub protected: Vec<String>,
    pub foreground: ForegroundCfg,
    pub guard: GuardCfg,
    pub affinity: AffinityCfg,
    pub web: WebCfg,
    pub telegram: TelegramCfg,
    pub rules: Vec<Rule>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            interval_secs: 5,
            protected: default_protected(),
            foreground: ForegroundCfg::default(),
            guard: GuardCfg::default(),
            affinity: AffinityCfg::default(),
            web: WebCfg::default(),
            telegram: TelegramCfg::default(),
            rules: default_rules(),
        }
    }
}

impl Config {
    /// Validasi isi config: semua nama prioritas harus dikenal, dsb.
    pub fn validate(&self) -> Result<()> {
        if self.interval_secs == 0 {
            bail!("interval_secs harus lebih dari 0");
        }
        if self.guard.high_pct < self.guard.low_pct {
            bail!(
                "[guard]: high_pct ({}) harus >= low_pct ({})",
                self.guard.high_pct,
                self.guard.low_pct
            );
        }
        if self.foreground.boost_enabled
            && parse_priority(&self.foreground.boost_priority).is_none()
        {
            bail!(
                "[foreground]: boost_priority \"{}\" tidak dikenal (pilihan: idle, below_normal, normal, above_normal, high)",
                self.foreground.boost_priority
            );
        }
        for r in &self.rules {
            if let Some(p) = &r.priority {
                if parse_priority(p).is_none() {
                    bail!(
                        "[[rules]] name=\"{}\": prioritas \"{}\" tidak dikenal",
                        r.name,
                        p
                    );
                }
            }
        }
        Ok(())
    }
}

/// Boost otomatis untuk aplikasi yang sedang di depan (foreground).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct ForegroundCfg {
    pub boost_enabled: bool,
    pub boost_priority: String,
}

impl Default for ForegroundCfg {
    fn default() -> Self {
        Self {
            boost_enabled: true,
            boost_priority: "high".into(),
        }
    }
}

impl ForegroundCfg {
    pub fn boost_level(&self) -> Option<Priority> {
        parse_priority(&self.boost_priority)
    }
}

/// SISTEM GUARD RAM (lihat src/guard.rs untuk cara kerjanya).
///
/// Tiga bidang `fg_*` (v0.4.0) membuat guard SADAR aplikasi berat:
/// saat aplikasi di depan (mis. EXCEL dengan file besar) working set-nya
/// di atas `fg_big_mb`, guard menjadi lebih peka (pemicu low_pct +
/// `fg_margin_pct`) dan bisa mem-trim lebih banyak proses background
/// (`fg_top_n`) - supaya PC tidak lag justru saat Anda sedang bekerja.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct GuardCfg {
    pub enabled: bool,
    pub low_pct: u32,
    pub high_pct: u32,
    pub top_n: usize,
    pub cooldown_secs: u64,
    pub min_working_set_mb: u64,
    /// Aplikasi foreground dengan working set >= ini dianggap "berat".
    pub fg_big_mb: u64,
    /// Tambahan sensitivitas pemicu (%) saat foreground berat.
    pub fg_margin_pct: u32,
    /// Jumlah proses background yang di-trim saat foreground berat.
    pub fg_top_n: usize,
}

impl Default for GuardCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            low_pct: 15,
            high_pct: 25,
            top_n: 6,
            cooldown_secs: 30,
            min_working_set_mb: 150,
            fg_big_mb: 800,
            fg_margin_pct: 5,
            fg_top_n: 10,
        }
    }
}

/// Pengaturan affinity proses background.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct AffinityCfg {
    pub enabled: bool,
    pub last_cores: u32,
    pub targets: Vec<String>,
}

impl Default for AffinityCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            last_cores: 2,
            targets: vec![
                "chrome.exe".into(),
                "msedge.exe".into(),
                "firefox.exe".into(),
                "teams.exe".into(),
                "discord.exe".into(),
                "onedrive.exe".into(),
            ],
        }
    }
}

/// Dashboard web (v0.4.0): `perfman web` - pantau + optimasi dari HP.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct WebCfg {
    /// Port server web (CLI --port menimpa).
    pub port: u16,
    /// PIN pelindung dashboard (kosong = tanpa PIN; CLI --pin menimpa).
    pub pin: Option<String>,
}

impl Default for WebCfg {
    fn default() -> Self {
        Self { port: 8000, pin: None }
    }
}

/// Notifikasi Telegram (v0.4.0): alamat web dikirim saat program
/// dinyalakan dan saat berubah (token & chat_id milik Anda sendiri).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct TelegramCfg {
    /// Token bot dari @BotFather (kosong = notifikasi mati).
    pub token: String,
    /// ID chat tujuan (kosong = notifikasi mati).
    pub chat_id: String,
}

impl Default for TelegramCfg {
    fn default() -> Self {
        Self { token: String::new(), chat_id: String::new() }
    }
}

impl TelegramCfg {
    pub fn is_on(&self) -> bool {
        !self.token.trim().is_empty() && !self.chat_id.trim().is_empty()
    }
}

/// Satu aturan prioritas per nama proses (exe, tidak case-sensitive).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub name: String,
    pub priority: Option<String>,
}

/// Cari aturan yang cocok untuk sebuah nama proses.
pub fn find_rule<'a>(rules: &'a [Rule], name: &str) -> Option<&'a Rule> {
    rules.iter().find(|r| r.name.eq_ignore_ascii_case(name))
}

/// Ambil prioritas dari sebuah aturan (None jika tidak ada/valid).
pub fn rule_priority(rule: &Rule) -> Option<Priority> {
    rule.priority.as_deref().and_then(parse_priority)
}

// ------------------------------------------------------------------
// default bawaan
// ------------------------------------------------------------------

fn default_rules() -> Vec<Rule> {
    let below = |n: &str| Rule {
        name: n.into(),
        priority: Some("below_normal".into()),
    };
    vec![
        below("chrome.exe"),
        below("msedge.exe"),
        below("firefox.exe"),
        below("brave.exe"),
        below("onedrive.exe"),
        below("teams.exe"),
        below("discord.exe"),
        below("slack.exe"),
        below("telegram.exe"),
        Rule {
            name: "searchindexer.exe".into(),
            priority: Some("idle".into()),
        },
        // Excel adalah aplikasi kerja utama: jaga selalu di High.
        Rule {
            name: "excel.exe".into(),
            priority: Some("high".into()),
        },
    ]
}

/// Proses yang TIDAK PERNAH disentuh (prioritas/trim/affinity).
fn default_protected() -> Vec<String> {
    [
        "system",
        "registry",
        "memcompression",
        "idle",
        "smss.exe",
        "csrss.exe",
        "wininit.exe",
        "winlogon.exe",
        "services.exe",
        "lsass.exe",
        "lsm.exe",
        "svchost.exe",
        "dwm.exe",
        "explorer.exe",
        "fontdrvhost.exe",
        "sihost.exe",
        "taskhostw.exe",
        "ctfmon.exe",
        "conhost.exe",
        "openconsole.exe",
        "windowsterminal.exe",
        "wt.exe",
        "cmd.exe",
        "powershell.exe",
        "pwsh.exe",
        "runtimebroker.exe",
        "startmenuexperiencehost.exe",
        "shellexperiencehost.exe",
        "applicationframehost.exe",
        "audiodg.exe",
        "dllhost.exe",
        "python.exe",
        "perfman.exe",
        "perfman-rs.exe",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

// ------------------------------------------------------------------
// pemuatan
// ------------------------------------------------------------------

/// Semua path config yang dicari, urut prioritas.
pub fn search_paths() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        v.push(PathBuf::from(appdata).join("perfman-rs").join("perfman.toml"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            v.push(dir.join("perfman.toml"));
        }
    }
    v.push(PathBuf::from("perfman.toml"));
    v
}

/// Muat config. Mengembalikan (config, path-yang-dipakai).
/// Path None berarti sedang memakai default bawaan.
pub fn load(explicit: Option<&Path>) -> Result<(Config, Option<PathBuf>)> {
    if let Some(p) = explicit {
        let cfg = parse_file(p)?;
        return Ok((cfg, Some(p.to_path_buf())));
    }
    for p in search_paths() {
        if p.is_file() {
            let cfg = parse_file(&p)?;
            return Ok((cfg, Some(p)));
        }
    }
    Ok((Config::default(), None))
}

fn parse_file(p: &Path) -> Result<Config> {
    let s = std::fs::read_to_string(p)
        .with_context(|| format!("gagal membaca {}", p.display()))?;
    let cfg: Config =
        toml::from_str(&s).with_context(|| format!("gagal parsing {}", p.display()))?;
    cfg.validate()
        .with_context(|| format!("config tidak valid: {}", p.display()))?;
    Ok(cfg)
}

/// Isi file config default (dengan penjelasan bahasa Indonesia),
/// dipakai oleh perintah `perfman init` dan berkas perfman.example.toml.
pub const DEFAULT_TOML: &str = r##"# =====================================================================
# PerfMan - file konfigurasi (TOML)
# Letakkan di: %APPDATA%\perfman-rs\perfman.toml
# Atau buat otomatis dengan perintah:  perfman init
# Perubahan berlaku saat program dijalankan ulang.
# =====================================================================

# Jeda antar siklus mode `daemon` (latar belakang) dan `watch` (detik)
interval_secs = 5

# Proses yang TIDAK PERNAH disentuh (prioritas/trim/affinity).
# Jangan tambahkan proses inti Windows di sini kecuali Anda paham risikonya.
protected = [
  "system", "registry", "memcompression", "idle",
  "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe",
  "services.exe", "lsass.exe", "lsm.exe", "svchost.exe",
  "dwm.exe", "explorer.exe", "fontdrvhost.exe", "sihost.exe",
  "taskhostw.exe", "ctfmon.exe", "conhost.exe", "openconsole.exe",
  "windowsterminal.exe", "wt.exe", "cmd.exe", "powershell.exe", "pwsh.exe",
  "runtimebroker.exe", "startmenuexperiencehost.exe", "shellexperiencehost.exe",
  "applicationframehost.exe", "audiodg.exe", "dllhost.exe", "python.exe",
  "perfman.exe", "perfman-rs.exe",
]

[foreground]
# Naikkan prioritas aplikasi yang sedang aktif di depan otomatis.
# Saat fokus pindah, aplikasi sebelumnya dikembalikan ke prioritas aturannya
# (atau Normal). EXCEL.EXE yang sedang dipakai otomatis jadi High.
boost_enabled = true
# Pilihan: "idle", "below_normal", "normal", "above_normal", "high"
# (hindari "realtime" - berbahaya bagi sistem)
boost_priority = "high"

[guard]
# SISTEM GUARD RAM - penjaga RAM otomatis.
# Saat RAM bebas < low_pct (%), working set `top_n` proses terbesar
# otomatis di-trim (EmptyWorkingSet) - RAM "bolong" langsung terisi.
# Setelah bertindak, guard masuk masa dingin (cooldown) dan baru
# siap lagi setelah RAM bebas pulih di atas high_pct (hysteresis),
# supaya tidak trim bolak-balik.
enabled     = true
low_pct     = 15       # pemicu: RAM bebas di bawah nilai ini (%)
high_pct    = 25       # syarat pulih: RAM bebas di atas ini agar guard siap lagi
top_n       = 6        # jumlah proses teratas yang di-trim sekali aksi
cooldown_secs      = 30      # jeda minimal antar aksi guard (detik)
min_working_set_mb = 150     # proses yang RAM-nya di bawah ini tidak dianggap

# Mode APLIKASI BERAT DI DEPAN (mis. Excel file besar): saat aplikasi
# aktif memakai RAM >= fg_big_mb, guard jadi lebih peka (pemicu
# low_pct + fg_margin_pct) dan mem-trim lebih banyak background
# (fg_top_n) - PC tetap responsif justru saat Anda bekerja.
fg_big_mb     = 800    # ambang "aplikasi berat" di depan (MB working set)
fg_margin_pct = 5      # sensitivitas tambahan saat aplikasi berat (%)
fg_top_n      = 10     # jumlah proses background yang di-trim saat itu

[affinity]
# Kunci proses background tertentu ke N core TERAKHIR,
# agar aplikasi utama (Excel dsb.) bebas memakai core terdepan.
# Nonaktif secara default; aktifkan jika CPU sering jadi penyumbat.
enabled    = false
last_cores = 2
targets = ["chrome.exe", "msedge.exe", "firefox.exe", "teams.exe", "discord.exe", "onedrive.exe"]

# ---------------------------------------------------------------------
# DASHBOARD WEB (v0.4.0) - pantau PC dari HP/iPhone.
# Jalankan:  perfman web            (mode web: optimasi + dashboard)
#            perfman web --internet  (+ alamat trycloudflare.com dari mana saja)
# ---------------------------------------------------------------------

[web]
port = 8000            # port dashboard (CLI --port menimpa)
# pin = "123456"       # PIN pelindung; biarkan komentar = tanpa PIN

# ---------------------------------------------------------------------
# NOTIFIKASI TELEGRAM (opsional): alamat dashboard dikirim saat program
# dinyalakan dan saat alamatnya berubah. token dari @BotFather,
# chat_id = angka ID Anda (cara mencarinya di CARA-PAKAI.txt).
# JANGAN pernah mengunggah token ke tempat umum.
# ---------------------------------------------------------------------

[telegram]
token   = ""
chat_id = ""

# ---------------------------------------------------------------------
# Aturan prioritas per nama proses (nama exe, tidak case-sensitive).
# Pilihan prioritas: "idle", "below_normal", "normal", "above_normal", "high"
# ---------------------------------------------------------------------

[[rules]]
name     = "chrome.exe"
priority = "below_normal"

[[rules]]
name     = "msedge.exe"
priority = "below_normal"

[[rules]]
name     = "firefox.exe"
priority = "below_normal"

[[rules]]
name     = "brave.exe"
priority = "below_normal"

[[rules]]
name     = "onedrive.exe"
priority = "below_normal"

[[rules]]
name     = "teams.exe"
priority = "below_normal"

[[rules]]
name     = "discord.exe"
priority = "below_normal"

[[rules]]
name     = "slack.exe"
priority = "below_normal"

[[rules]]
name     = "telegram.exe"
priority = "below_normal"

# Windows Search indexer rakus CPU - turunkan prioritasnya
[[rules]]
name     = "searchindexer.exe"
priority = "idle"

# Aplikasi kerja utama: Excel selalu di High agar tidak tersendat
[[rules]]
name     = "excel.exe"
priority = "high"
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_valid() {
        let cfg = Config::default();
        assert!(cfg.validate().is_ok());
        assert_eq!(cfg.interval_secs, 5);
        assert!(cfg.guard.enabled);
        assert!(cfg.foreground.boost_enabled);
        assert!(!cfg.affinity.enabled);
        assert!(cfg.rules.iter().any(|r| r.name.eq_ignore_ascii_case("excel.exe")));
    }

    #[test]
    fn parse_default_toml_roundtrip() {
        // DEFAULT_TOML harus bisa diparse dan lolos validasi
        let cfg: Config = toml::from_str(DEFAULT_TOML).expect("DEFAULT_TOML rusak");
        assert!(cfg.validate().is_ok());
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn parse_minimal() {
        let s = r#"
interval_secs = 3
[[rules]]
name = "EXCEL.EXE"
priority = "high"
"#;
        let cfg: Config = toml::from_str(s).unwrap();
        assert_eq!(cfg.interval_secs, 3);
        assert_eq!(cfg.rules.len(), 1);
        assert!(cfg.rules[0].name.eq_ignore_ascii_case("excel.exe"));
        // section lain jatuh ke default
        assert!(cfg.guard.enabled);
    }

    #[test]
    fn reject_bad_priority() {
        let s = r#"
[[rules]]
name = "x.exe"
priority = "super"
"#;
        let cfg: Config = toml::from_str(s).unwrap();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn find_rule_case_insensitive() {
        let rules = default_rules();
        let r = find_rule(&rules, "EXCEL.EXE");
        assert!(r.is_some());
        assert_eq!(rule_priority(r.unwrap()), Some(Priority::High));
        assert!(find_rule(&rules, "tidak-ada.exe").is_none());
    }
}
