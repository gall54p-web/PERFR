//! engine - otak PerfMan.
//! Satu siklus engine melakukan urutan berikut terhadap snapshot terbaru:
//! 1. ATURAN   : terapkan prioritas per nama proses dari config (TOML)
//! 2. BOOST-FG : naikkan prioritas aplikasi yang sedang di depan,
//!               kembalikan aplikasi sebelumnya ke prioritas dasarnya
//! 3. AFFINITY : kunci proses background tertentu ke core terakhir
//! 4. GUARD RAM: jika RAM bebas mepet, trim working set top-N proses

use std::collections::HashSet;

use anyhow::Result;

use crate::config::{find_rule, rule_priority, Config};
use crate::guard::{select_targets, Guard};
use crate::process::{ProcessInfo, Snapshot};
use crate::util::{fmt_bytes, last_cores_mask, Priority};
use crate::win;

/// Satu tindakan yang sudah dilakukan (untuk log CLI dan TUI).
pub struct Action {
    pub text: String,
    pub ok: bool,
}

impl Action {
    pub fn ok(text: String) -> Self {
        Self { text, ok: true }
    }
    pub fn fail(text: String) -> Self {
        Self { text, ok: false }
    }
}

/// Ringkasan hasil satu siklus.
pub struct CycleReport {
    pub actions: Vec<Action>,
    pub freed_bytes: u64,
    pub trimmed_count: usize,
}

pub struct Engine {
    pub cfg: Config,
    guard: Guard,
    protected: HashSet<String>,
    last_foreground: Option<u32>,
    self_pid: u32,
}

impl Engine {
    pub fn new(cfg: Config) -> Self {
        let protected: HashSet<String> =
            cfg.protected.iter().map(|s| s.to_ascii_lowercase()).collect();
        let guard = Guard::new(cfg.guard.clone());
        Self {
            cfg,
            guard,
            protected,
            last_foreground: None,
            self_pid: std::process::id(),
        }
    }

    pub fn is_protected(&self, name: &str) -> bool {
        self.protected.contains(&name.to_ascii_lowercase())
    }

    /// Status guard RAM saat ini (untuk daemon state / monitor).
    pub fn guard_armed(&self) -> bool {
        self.guard.is_armed()
    }

    /// Prioritas dasar sebuah proses: dari aturan config, atau Normal.
    fn baseline_priority(&self, name: &str) -> Priority {
        self.cfg
            .rules
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case(name))
            .and_then(rule_priority)
            .unwrap_or(Priority::Normal)
    }

    fn change_priority(&self, p: &ProcessInfo, want: Priority, tag: &str) -> Action {
        match win::set_priority(p.pid, want.raw()) {
            Ok(()) => Action::ok(format!(
                "[{tag}] {} (pid {}) -> {}",
                p.name,
                p.pid,
                want.label()
            )),
            Err(e) => Action::fail(format!(
                "[{tag}] {} (pid {}) gagal: {e}",
                p.name, p.pid
            )),
        }
    }

    /// Bolehkah proses ini disentuh? (bukan diri sendiri, bukan terlindungi,
    /// dan bukan proses Realtime milik sistem)
    fn may_touch(&self, p: &ProcessInfo) -> bool {
        p.pid != self.self_pid
            && !self.is_protected(&p.name)
            && p.priority != Some(Priority::Realtime)
    }

    /// Jalankan satu siklus penuh terhadap snapshot terbaru.
    pub fn run_cycle(&mut self, snap: &Snapshot) -> CycleReport {
        let mut actions: Vec<Action> = Vec::new();
        let fg = snap.foreground_pid;

        // ---- 1) ATURAN: prioritas statis dari config -------------------
        for p in &snap.processes {
            if !self.may_touch(p) {
                continue;
            }
            if let Some(rule) = find_rule(&self.cfg.rules, &p.name) {
                if let Some(want) = rule_priority(rule) {
                    if p.priority != Some(want) {
                        // Jangan menurunkan prioritas aplikasi yang sedang
                        // aktif dipakai (foreground) - itu justru bikin lag.
                        let is_fg = fg == Some(p.pid);
                        let demotion = p.priority.map_or(false, |cur| want < cur);
                        if is_fg && demotion {
                            continue;
                        }
                        actions.push(self.change_priority(p, want, "ATURAN"));
                    }
                }
            }
        }

        // ---- 2) BOOST-FG: aplikasi yang sedang di depan -----------------
        if self.cfg.foreground.boost_enabled {
            if let Some(level) = self.cfg.foreground.boost_level() {
                if self.last_foreground != fg {
                    // kembalikan foreground lama ke prioritas dasarnya
                    if let Some(old_pid) = self.last_foreground {
                        if let Some(p) = snap.get(old_pid) {
                            if self.may_touch(p) && p.priority != Some(Priority::Realtime) {
                                let base = self.baseline_priority(&p.name);
                                if p.priority != Some(base) {
                                    actions.push(self.change_priority(p, base, "NORMALISASI"));
                                }
                            }
                        }
                    }
                    // boost foreground baru
                    if let Some(p) = fg.and_then(|pid| snap.get(pid)) {
                        if self.may_touch(p) && p.priority.map_or(true, |cur| level > cur) {
                            actions.push(self.change_priority(p, level, "BOOST-FG"));
                        }
                    }
                    self.last_foreground = fg;
                }
            }
        }

        // ---- 3) AFFINITY: proses background ke core terakhir -----------
        if self.cfg.affinity.enabled && snap.core_mask != 0 && self.cfg.affinity.last_cores > 0 {
            let mask = last_cores_mask(snap.core_mask, self.cfg.affinity.last_cores);
            for p in &snap.processes {
                if !self.may_touch(p) || fg == Some(p.pid) {
                    continue;
                }
                if !self
                    .cfg
                    .affinity
                    .targets
                    .iter()
                    .any(|t| t.eq_ignore_ascii_case(&p.name))
                {
                    continue;
                }
                if p.affinity_mask != Some(mask) {
                    match win::set_affinity_mask(p.pid, mask) {
                        Ok(()) => actions.push(Action::ok(format!(
                            "[AFFINITY] {} (pid {}) -> core terakhir (mask {mask:#x})",
                            p.name, p.pid
                        ))),
                        Err(e) => actions.push(Action::fail(format!(
                            "[AFFINITY] {} (pid {}) gagal: {e}",
                            p.name, p.pid
                        ))),
                    }
                }
            }
        }

        // ---- 4) GUARD RAM (sadar aplikasi berat di depan, v0.4.0) ---------
        // Saat aplikasi yang sedang dipakai (mis. EXCEL dengan file besar)
        // memakai RAM >= fg_big_mb, guard lebih peka (pemicu ditambah
        // fg_margin_pct) dan mem-trim lebih banyak background (fg_top_n)
        // supaya PC tidak lag justru saat Anda sedang bekerja.
        let mut freed_bytes: u64 = 0;
        let mut trimmed_count: usize = 0;
        let fg_ws = fg
            .and_then(|pid| snap.get(pid))
            .map(|p| p.working_set)
            .unwrap_or(0);
        let fg_big = self.cfg.guard.fg_big_mb.saturating_mul(1024 * 1024);
        let heavy_fg = fg_ws >= fg_big;
        let eff_low = if heavy_fg {
            self.cfg.guard.low_pct.saturating_add(self.cfg.guard.fg_margin_pct)
        } else {
            self.cfg.guard.low_pct
        };
        if self.guard.should_act(snap.free_pct(), eff_low) {
            let mut gcfg = self.cfg.guard.clone();
            if heavy_fg {
                gcfg.top_n = gcfg.top_n.max(self.cfg.guard.fg_top_n);
            }
            let tag = if heavy_fg { "GUARD-FG" } else { "GUARD" };
            let fg_note = if heavy_fg {
                format!(
                    " ({} di depan: {} dipakai)",
                    fg.and_then(|pid| snap.get(pid)).map(|p| p.name.as_str()).unwrap_or("?"),
                    fmt_bytes(fg_ws)
                )
            } else {
                String::new()
            };
            let targets = select_targets(snap, &gcfg, &self.protected, self.self_pid);
            for p in targets {
                match trim_and_measure(p.pid) {
                    Ok(freed) => {
                        freed_bytes += freed;
                        trimmed_count += 1;
                        actions.push(Action::ok(format!(
                            "[{tag}] RAM bebas {:.0}%{fg_note} - trim {} (pid {}): membebaskan {}",
                            snap.free_pct(),
                            p.name,
                            p.pid,
                            fmt_bytes(freed)
                        )));
                    }
                    Err(e) => actions.push(Action::fail(format!(
                        "[{tag}] trim {} (pid {}) gagal: {e}",
                        p.name, p.pid
                    ))),
                }
            }
        }

        CycleReport {
            actions,
            freed_bytes,
            trimmed_count,
        }
    }

    /// Paksa trim top-N sekarang (dipakai `perfman trim` dan `--force`).
    pub fn force_trim(&mut self, snap: &Snapshot, top: Option<usize>) -> (Vec<Action>, u64) {
        let mut gcfg = self.cfg.guard.clone();
        if let Some(n) = top {
            gcfg.top_n = n;
        }
        self.guard.mark_acted();
        let targets = select_targets(snap, &gcfg, &self.protected, self.self_pid);
        let mut actions = Vec::new();
        let mut freed_total: u64 = 0;
        for p in targets {
            match trim_and_measure(p.pid) {
                Ok(freed) => {
                    freed_total += freed;
                    actions.push(Action::ok(format!(
                        "[TRIM] {} (pid {}): membebaskan {}",
                        p.name,
                        p.pid,
                        fmt_bytes(freed)
                    )));
                }
                Err(e) => actions.push(Action::fail(format!(
                    "[TRIM] {} (pid {}) gagal: {e}",
                    p.name, p.pid
                ))),
            }
        }
        (actions, freed_total)
    }

    // ---- aksi satu proses (perintah CLI `boost`/`calm`, tombol TUI) ----

    pub fn boost_one(&self, snap: &Snapshot, pid: u32) -> Action {
        match snap.get(pid) {
            None => Action::fail(format!("pid {pid} tidak ditemukan")),
            Some(p) => {
                if p.pid == self.self_pid {
                    return Action::fail("[BOOST] perfman sendiri: tidak diubah".into());
                }
                if self.is_protected(&p.name) {
                    return Action::fail(format!(
                        "[BOOST] {} (pid {}): masuk daftar terlindungi",
                        p.name, p.pid
                    ));
                }
                if p.priority == Some(Priority::Realtime) {
                    return Action::fail(format!(
                        "[BOOST] {} (pid {}): sudah Realtime",
                        p.name, p.pid
                    ));
                }
                self.change_priority(p, Priority::High, "BOOST")
            }
        }
    }

    pub fn calm_one(&self, snap: &Snapshot, pid: u32) -> Action {
        match snap.get(pid) {
            None => Action::fail(format!("pid {pid} tidak ditemukan")),
            Some(p) => {
                if p.pid == self.self_pid {
                    return Action::fail("[CALM] perfman sendiri: tidak diubah".into());
                }
                if self.is_protected(&p.name) {
                    return Action::fail(format!(
                        "[CALM] {} (pid {}): masuk daftar terlindungi",
                        p.name, p.pid
                    ));
                }
                let mut a = self.change_priority(p, Priority::BelowNormal, "CALM");
                if a.ok {
                    if let Ok(freed) = trim_and_measure(p.pid) {
                        a.text
                            .push_str(&format!(" (+ trim {})", fmt_bytes(freed)));
                    }
                }
                a
            }
        }
    }

    pub fn trim_one(&self, snap: &Snapshot, pid: u32) -> Action {
        match snap.get(pid) {
            None => Action::fail(format!("pid {pid} tidak ditemukan")),
            Some(p) => {
                if p.pid == self.self_pid {
                    return Action::fail("[TRIM] perfman sendiri: tidak diubah".into());
                }
                if self.is_protected(&p.name) {
                    return Action::fail(format!(
                        "[TRIM] {} (pid {}): masuk daftar terlindungi",
                        p.name, p.pid
                    ));
                }
                match trim_and_measure(p.pid) {
                    Ok(freed) => Action::ok(format!(
                        "[TRIM] {} (pid {}): membebaskan {}",
                        p.name,
                        p.pid,
                        fmt_bytes(freed)
                    )),
                    Err(e) => Action::fail(format!(
                        "[TRIM] {} (pid {}) gagal: {e}",
                        p.name, p.pid
                    )),
                }
            }
        }
    }
}

/// Trim working set sebuah proses dan ukur RAM yang dibebaskan
/// (bandingkan working set sebelum vs sesudah).
fn trim_and_measure(pid: u32) -> Result<u64> {
    let before = win::query_process(pid).map(|q| q.working_set).unwrap_or(0);
    win::trim_working_set(pid)?;
    let after = win::query_process(pid).map(|q| q.working_set).unwrap_or(0);
    Ok(before.saturating_sub(after))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::process::ProcessInfo;
    use crate::win::MemStatus;

    fn snap_dengan_fg(fg_ws: u64) -> Snapshot {
        let gb = 1024 * 1024 * 1024;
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
        Snapshot {
            mem: MemStatus { load_pct: 83, total: 10 * gb, avail: 1_700_000_000 }, // bebas 17%
            cpu_pct: 5.0,
            per_core: vec![5.0; 2],
            processes: vec![
                mk(100, "EXCEL.EXE", fg_ws), // foreground aplikasi kerja
                mk(101, "chrome.exe", 2 * gb),
            ],
            foreground_pid: Some(100),
            core_mask: 0xFF,
        }
    }

    /// v0.4.0: RAM bebas 17% (di atas pemicu normal 15%) TIDAK memicu
    /// guard biasa - TAPI memicu saat aplikasi berat di depan karena
    /// ambang efektifnya 15+5=20%. (Di Linux trim gagal - yang penting
    /// aksinya muncul dengan tag GUARD-FG, membuktikan ambang aktif.)
    #[test]
    fn guard_lebih_peka_saat_fg_berat() {
        let mut engine = Engine::new(Config::default());
        let snap = snap_dengan_fg(4 * 1024 * 1024 * 1024); // Excel 4 GB
        let report = engine.run_cycle(&snap);
        assert!(
            report.actions.iter().any(|a| a.text.contains("[GUARD-FG]")),
            "aksi GUARD-FG harus muncul saat FG berat: {:?}",
            report.actions.iter().map(|a| a.text.as_str()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn guard_normal_tidak_peka_di_17_persen() {
        let mut engine = Engine::new(Config::default());
        let snap = snap_dengan_fg(100 * 1024 * 1024); // fg kecil: 100 MB
        let report = engine.run_cycle(&snap);
        assert!(
            !report.actions.iter().any(|a| a.text.contains("[GUARD")),
            "RAM bebas 17% di atas pemicu 15% - tidak boleh ada aksi guard: {:?}",
            report.actions.iter().map(|a| a.text.as_str()).collect::<Vec<_>>()
        );
    }
}
