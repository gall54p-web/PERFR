//! guard - SISTEM GUARD RAM.
//!
//! Cara kerja:
//! 1. Setiap siklus, guard melihat % RAM yang masih bebas.
//! 2. Bila turun di bawah `low_pct` (mis. 15%) dan masa dingin sudah lewat,
//!    guard memilih `top_n` proses dengan working set terbesar - yang BUKAN
//!    proses terlindungi, yang BUKAN aplikasi yang sedang dipakai (foreground),
//!    dan yang BUKAN perfman sendiri - lalu mem-trim working set-nya.
//! 3. Halaman RAM yang dilepas masuk ke standby list Windows; jika suatu saat
//!    proses itu membutuhkannya lagi, OS otomatis memuat ulang. Aman: tidak ada
//!    proses yang dibunuh, tidak ada data yang hilang.
//! 4. Guard lalu "turun senjata" (armed = false) dan hanya siap lagi setelah
//!    RAM bebas pulih di atas `high_pct` (mis. 25%) - ini hysteresis agar tidak
//!    trim bolak-balik setiap detik yang justru membuat sistem sibuk sendiri.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use crate::config::GuardCfg;
use crate::process::{ProcessInfo, Snapshot};

pub struct Guard {
    cfg: GuardCfg,
    armed: bool,
    last_action: Option<Instant>,
}

impl Guard {
    pub fn new(cfg: GuardCfg) -> Self {
        Self {
            cfg,
            armed: true,
            last_action: None,
        }
    }

    #[allow(dead_code)] // dipakai dalam unit test; berguna untuk API masa depan
    pub fn is_armed(&self) -> bool {
        self.armed
    }

    /// Bolehkah guard bertindak sekarang? Jika ya, tandai bahwa ia bertindak.
    pub fn should_act(&mut self, free_pct: f32) -> bool {
        if !self.cfg.enabled {
            return false;
        }
        let now = Instant::now();
        let cooled = self
            .last_action
            .map_or(true, |t| now.duration_since(t) >= Duration::from_secs(self.cfg.cooldown_secs));
        if self.armed && cooled && free_pct < self.cfg.low_pct as f32 {
            self.armed = false;
            self.last_action = Some(now);
            return true;
        }
        if !self.armed && free_pct >= self.cfg.high_pct as f32 {
            self.armed = true;
        }
        false
    }

    /// Tandai aksi manual (perintah `trim` / opsi `--force`) sebagai aksi guard
    /// agar masa dingin ikut berjalan.
    pub fn mark_acted(&mut self) {
        self.armed = false;
        self.last_action = Some(Instant::now());
    }
}

/// Pilih kandidat trim: top-N berdasarkan working set,
/// kecuali proses terlindungi, foreground, dan perfman sendiri.
pub fn select_targets<'a>(
    snap: &'a Snapshot,
    cfg: &GuardCfg,
    protected: &HashSet<String>,
    self_pid: u32,
) -> Vec<&'a ProcessInfo> {
    let fg = snap.foreground_pid.unwrap_or(0);
    let min_ws = cfg.min_working_set_mb.saturating_mul(1024 * 1024);
    let mut cands: Vec<&ProcessInfo> = snap
        .processes
        .iter()
        .filter(|p| {
            p.pid != 0
                && p.pid != self_pid
                && p.pid != fg
                && p.working_set >= min_ws
                && !protected.contains(&p.name.to_ascii_lowercase())
        })
        .collect();
    cands.sort_by(|a, b| b.working_set.cmp(&a.working_set));
    cands.truncate(cfg.top_n);
    cands
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::ProcessInfo;
    use crate::win::MemStatus;

    fn gcfg() -> GuardCfg {
        GuardCfg {
            enabled: true,
            low_pct: 15,
            high_pct: 25,
            top_n: 3,
            cooldown_secs: 0, // 0 supaya test tidak tergantung waktu nyata
            min_working_set_mb: 100,
        }
    }

    #[test]
    fn guard_cooldown_blocks() {
        let mut cfg = gcfg();
        cfg.cooldown_secs = 30;
        let mut g = Guard::new(cfg);
        assert!(g.should_act(10.0)); // bertindak
        // masih armed? tidak - hysteresis menjaga; tapi cukup cek tidak bertindak lagi
        assert!(!g.should_act(10.0));
    }

    #[test]
    fn guard_hysteresis() {
        let mut g = Guard::new(gcfg());
        assert!(g.is_armed());
        // RAM sehat: tidak bertindak
        assert!(!g.should_act(50.0));
        // RAM mepet: bertindak, lalu turun senjata
        assert!(g.should_act(10.0));
        assert!(!g.is_armed());
        // masih mepet tapi belum pulih: tidak bertindak lagi (hysteresis)
        assert!(!g.should_act(12.0));
        // pulih di atas high_pct: siap lagi (armed) tapi tidak auto bertindak
        assert!(!g.should_act(30.0));
        assert!(g.is_armed());
        // turun lagi: bertindak lagi
        assert!(g.should_act(5.0));
    }

    #[test]
    fn guard_disabled() {
        let mut cfg = gcfg();
        cfg.enabled = false;
        let mut g = Guard::new(cfg);
        assert!(!g.should_act(2.0));
    }

    fn fake_snap() -> Snapshot {
        let mk = |pid: u32, name: &str, ws: u64| ProcessInfo {
            pid,
            ppid: 0,
            threads: 1,
            name: name.into(),
            priority: None,
            affinity_mask: None,
            working_set: ws,
            commit: 0,
            cpu_pct: 0.0,
        };
        let gb = 1024 * 1024 * 1024;
        Snapshot {
            mem: MemStatus { load_pct: 90, total: 16 * gb, avail: 1 * gb },
            cpu_pct: 0.0,
            processes: vec![
                mk(100, "EXCEL.EXE", 4 * gb),
                mk(101, "chrome.exe", 3 * gb),
                mk(102, "msedge.exe", 2 * gb),
                mk(103, "spotify.exe", gb),          // 1 GB, di atas ambang 100 MB
                mk(104, "notepad.exe", 10 * 1024 * 1024), // terlalu kecil -> dibuang
                mk(999, "perfman.exe", 2 * gb),       // diri sendiri -> dibuang
            ],
            foreground_pid: Some(100), // Excel di depan -> tidak boleh di-trim
            core_mask: 0xFF,
        }
    }

    #[test]
    fn select_excludes_protected_fg_self_and_small() {
        let snap = fake_snap();
        let protected: HashSet<String> = ["msedge.exe".into()].iter().cloned().collect();
        let targets = select_targets(&snap, &gcfg(), &protected, 999);
        let names: Vec<&str> = targets.iter().map(|p| p.name.as_str()).collect();
        // hanya chrome.exe dan spotify.exe lolos; urut menurut RAM
        assert_eq!(names, vec!["chrome.exe", "spotify.exe"]);
    }
}
