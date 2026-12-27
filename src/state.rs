//! state - jembatan data antara daemon (pengoptimal latar belakang) dan
//! monitor (tampilan).
//!
//! Daemon menulis ringkasan kondisi sistem + daftar aksi terakhir ke file
//! kecil `daemon.state` setiap siklus (tulis atomik: tmp lalu rename).
//! Monitor membacanya untuk ditampilkan, sehingga monitor TIDAK pernah
//! melakukan optimasi apa pun - tugasnya murni memantau.
//!
//! Format file sengaja sederhana (baris `kunci = nilai`), bukan JSON,
//! supaya tidak butuh dependensi tambahan dan tetap mudah dibaca manusia:
//!
//! ```text
//! version  = 1
//! pid      = 9123
//! elevated = 1
//! ...
//! action   = 1798340100|teks aksi pertama
//! action   = 1798340050|teks aksi berikutnya
//! ```

use std::io;
use std::path::{Path, PathBuf};

/// Maksimal aksi yang diingat daemon dalam sejarah (terbaru di akhir).
pub const HISTORY_MAX: usize = 30;

/// Versi format file (untuk kompatibilitas ke depan).
const FORMAT_VERSION: u32 = 1;

/// Kondisi daemon yang terakhir ditulis / terbaca.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DaemonState {
    pub pid: u32,
    pub elevated: bool,
    /// Jeda antar siklus yang dipakai daemon (detik) - dipakai monitor
    /// untuk menilai apakah data terakhir masih segar.
    pub interval_secs: u64,
    pub started_unix: u64,
    pub uptime_secs: u64,
    pub last_cycle_unix: u64,
    pub cycles: u64,
    pub cpu_pct: f32,
    pub ram_used_pct: f32,
    pub ram_free_bytes: u64,
    pub ram_total_bytes: u64,
    pub guard_enabled: bool,
    pub guard_armed: bool,
    pub freed_total_bytes: u64,
    pub trimmed_total: usize,
    pub actions_last_cycle: usize,
    pub errors: u64,
    /// Nama proses yang sedang di depan saat siklus terakhir (bisa kosong).
    pub foreground: String,
    /// Sejarah aksi: (unix detik, teks). Terbaru di akhir.
    pub actions: Vec<(u64, String)>,
}

// ------------------------------------------------------------------
// lokasi file
// ------------------------------------------------------------------

/// Folder data PerfMan: `%APPDATA%\perfman-rs`.
/// Jika APPDATA tidak ada (sesi non-desktop), jatuh ke folder sebelah exe.
pub fn data_dir() -> Option<PathBuf> {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return Some(PathBuf::from(appdata).join("perfman-rs"));
    }
    let exe = std::env::current_exe().ok()?;
    exe.parent().map(|d| d.to_path_buf())
}

/// Path file status daemon.
pub fn state_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("daemon.state"))
}

/// Path file kunci anti-instance-ganda.
pub fn lock_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join("daemon.lock"))
}

// ------------------------------------------------------------------
// penulisan (dipakai daemon)
// ------------------------------------------------------------------

impl DaemonState {
    /// Render isi file sebagai teks.
    pub fn render(&self) -> String {
        let mut s = String::with_capacity(1024);
        let mut line = |k: &str, v: String| {
            s.push_str(k);
            s.push_str(" = ");
            s.push_str(&v);
            s.push('\n');
        };
        line("version", FORMAT_VERSION.to_string());
        line("pid", self.pid.to_string());
        line("elevated", bool_num(self.elevated).to_string());
        line("interval", self.interval_secs.to_string());
        line("started", self.started_unix.to_string());
        line("uptime", self.uptime_secs.to_string());
        line("last_cycle", self.last_cycle_unix.to_string());
        line("cycles", self.cycles.to_string());
        line("cpu_pct", format!("{:.1}", self.cpu_pct));
        line("ram_used_pct", format!("{:.1}", self.ram_used_pct));
        line("ram_free", self.ram_free_bytes.to_string());
        line("ram_total", self.ram_total_bytes.to_string());
        line("guard_enabled", bool_num(self.guard_enabled).to_string());
        line("guard_armed", bool_num(self.guard_armed).to_string());
        line("freed_total", self.freed_total_bytes.to_string());
        line("trimmed_total", self.trimmed_total.to_string());
        line("actions_last_cycle", self.actions_last_cycle.to_string());
        line("errors", self.errors.to_string());
        line("foreground", self.foreground.clone());
        for (unix, text) in &self.actions {
            // '|' pemisah kolom; teks aksi dibersihkan dari '|' dan newline
            let clean: String = text
                .chars()
                .map(|c| if c == '|' || c == '\n' || c == '\r' { '/' } else { c })
                .collect();
            s.push_str("action = ");
            s.push_str(&unix.to_string());
            s.push('|');
            s.push_str(&clean);
            s.push('\n');
        }
        s
    }

    /// Tulis atomik ke `daemon.state` (tmp + rename, buat folder bila perlu).
    pub fn save(&self) -> io::Result<()> {
        let path = state_path().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "folder data PerfMan tidak ditemukan")
        })?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("state.tmp");
        std::fs::write(&tmp, self.render())?;
        std::fs::rename(&tmp, &path)?; // Windows: replace_existing
        Ok(())
    }
}

// ------------------------------------------------------------------
// pembacaan (dipakai monitor)
// ------------------------------------------------------------------

/// Baca status daemon dari path baku. None = file belum ada / tidak terbaca.
pub fn load_latest() -> Option<DaemonState> {
    let path = state_path()?;
    load(&path).ok()
}

/// Baca + parse file status dari path tertentu.
pub fn load(path: &Path) -> io::Result<DaemonState> {
    let text = std::fs::read_to_string(path)?;
    Ok(parse(&text))
}

/// Parse isi file status. Baris yang tidak dikenal dilewati tanpa error,
/// supaya file lama/hambar tidak merusak monitor.
pub fn parse(text: &str) -> DaemonState {
    let mut st = DaemonState::default();
    let mut actions: Vec<(u64, String)> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let Some(eq) = line.find('=') else { continue };
        let key = line[..eq].trim();
        let val = line[eq + 1..].trim();
        match key {
            "pid" => set_u32(&mut st.pid, val),
            "interval" => set_u64(&mut st.interval_secs, val),
            "started" => set_u64(&mut st.started_unix, val),
            "uptime" => set_u64(&mut st.uptime_secs, val),
            "last_cycle" => set_u64(&mut st.last_cycle_unix, val),
            "cycles" => set_u64(&mut st.cycles, val),
            "cpu_pct" => st.cpu_pct = val.parse().unwrap_or(st.cpu_pct),
            "ram_used_pct" => st.ram_used_pct = val.parse().unwrap_or(st.ram_used_pct),
            "ram_free" => set_u64(&mut st.ram_free_bytes, val),
            "ram_total" => set_u64(&mut st.ram_total_bytes, val),
            "freed_total" => set_u64(&mut st.freed_total_bytes, val),
            "trimmed_total" => {
                if let Ok(v) = val.parse() {
                    st.trimmed_total = v;
                }
            }
            "actions_last_cycle" => {
                if let Ok(v) = val.parse() {
                    st.actions_last_cycle = v;
                }
            }
            "errors" => set_u64(&mut st.errors, val),
            "elevated" => st.elevated = val == "1",
            "guard_enabled" => st.guard_enabled = val == "1",
            "guard_armed" => st.guard_armed = val == "1",
            "foreground" => st.foreground = val.to_string(),
            "action" => {
                if let Some(sep) = val.find('|') {
                    let unix = val[..sep].parse().unwrap_or(0);
                    actions.push((unix, val[sep + 1..].to_string()));
                }
            }
            _ => {} // "version" dan kunci tak dikenal: abaikan
        }
    }
    st.actions = actions;
    st
}

fn set_u64(dst: &mut u64, val: &str) {
    if let Ok(v) = val.parse() {
        *dst = v;
    }
}

fn set_u32(dst: &mut u32, val: &str) {
    if let Ok(v) = val.parse() {
        *dst = v;
    }
}

fn bool_num(b: bool) -> &'static str {
    if b { "1" } else { "0" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_parse_roundtrip() {
        let st = DaemonState {
            pid: 9123,
            elevated: true,
            interval_secs: 5,
            started_unix: 1798340000,
            uptime_secs: 12345,
            last_cycle_unix: 1798352345,
            cycles: 2286,
            cpu_pct: 23.4,
            ram_used_pct: 61.2,
            ram_free_bytes: 6_576_123_456,
            ram_total_bytes: 17_179_869_184,
            guard_enabled: true,
            guard_armed: false,
            freed_total_bytes: 12_345_678_901,
            trimmed_total: 87,
            actions_last_cycle: 2,
            errors: 3,
            foreground: "EXCEL.EXE".into(),
            actions: vec![
                (1798340100, "[GUARD] trim chrome.exe (pid 101)".into()),
                (1798340050, "! [ATURAN] onedrive.exe gagal: akses ditolak".into()),
            ],
        };
        let text = st.render();
        let back = parse(&text);
        assert_eq!(back, st);
    }

    #[test]
    fn parse_toleran_file_kosong_dan_sampah() {
        let st = parse("");
        assert_eq!(st, DaemonState::default());
        assert_eq!(st.interval_secs, 0);
        // baris aneh / sebagian saja tidak boleh membuat panic
        let st = parse("pid = abc\nbogus\nram_free = 123\nx = y = z");
        assert_eq!(st.ram_free_bytes, 123);
        assert_eq!(st.pid, 0);
    }

    #[test]
    fn interval_terbaca() {
        let st = parse("interval = 30\npid = 5\n");
        assert_eq!(st.interval_secs, 30);
        assert_eq!(st.pid, 5);
    }

    #[test]
    fn parse_action_tanpa_pemisah_dilewati() {
        let st = parse("action = tanpa-pipa\naction = 100|teks\n");
        assert_eq!(st.actions.len(), 1);
        assert_eq!(st.actions[0], (100, "teks".to_string()));
    }

    #[test]
    fn char_pemisah_dibersihkan() {
        let st = DaemonState {
            actions: vec![(7, "a|b\nc".into())],
            ..Default::default()
        };
        let text = st.render();
        assert!(!text.contains("a|b"));
        let back = parse(&text);
        assert_eq!(back.actions[0].1, "a/b/c");
    }

    #[test]
    fn history_max_terjaga_oleh_pemanggil() {
        // parse mengembalikan semua; daemon yang memotong ke HISTORY_MAX
        let mut text = String::new();
        for i in 0..50 {
            text.push_str(&format!("action = {i}|aksi ke-{i}\n"));
        }
        let st = parse(&text);
        assert_eq!(st.actions.len(), 50);
        assert!(HISTORY_MAX <= 50);
    }
}
