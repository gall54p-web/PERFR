//! daemon - PENGOPTIMAL LATAR BELAKANG.
//!
//! Ini jantung PerfMan v0.2.0: sebuah proses yang berjalan tersembunyi
//! (dipasang Task Scheduler saat login lewat `scripts\daemon-launcher.vbs`,
//! dengan hak tertinggi / RunLevel Highest) dan menjalankan siklus engine
//! penuh - aturan prioritas, boost aplikasi di depan, affinity, GUARD RAM -
//! setiap `interval_secs` detik, tanpa perlu jendela apa pun.
//!
//! Hasil setiap siklus ditulis ke `daemon.state` (lihat modul `state`)
//! supaya `perfman.exe` yang dijalankan user (monitor) tinggal membaca.
//! Anti dobel: file kunci `daemon.lock` berisi PID; bila PID itu masih
//! hidup dan bernama perfman, instance baru menolak jalan.

use std::io::Write;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Result};

use crate::config::Config;
use crate::engine::Engine;
use crate::process::Sampler;
use crate::state::{DaemonState, HISTORY_MAX};
use crate::win;

/// Tulis ke stdout TANPA risiko panic. Daemon sering berjalan tanpa
/// konsol terlihat; `println!` biasa bisa panic bila stdout invalid,
/// dan daemon tidak boleh mati gara-gara logging.
fn out(s: &str) {
    let mut so = std::io::stdout().lock();
    let _ = writeln!(so, "{s}");
    let _ = so.flush();
}

/// Sama seperti `out`, ke stderr.
fn err(s: &str) {
    let mut se = std::io::stderr().lock();
    let _ = writeln!(se, "{s}");
    let _ = se.flush();
}

/// Titik masuk `perfman daemon`.
pub fn run(cfg: Config, interval_secs: u64) -> Result<()> {
    let iv = Duration::from_secs(interval_secs.max(1));
    ensure_single_instance()?;

    let mut engine = Engine::new(cfg);
    let mut sampler = Sampler::new();
    let started_unix = unix_now();
    let started = Instant::now();

    let mut st = DaemonState {
        pid: std::process::id(),
        elevated: win::is_elevated(),
        interval_secs: iv.as_secs(),
        started_unix,
        guard_enabled: engine.cfg.guard.enabled,
        foreground: String::new(),
        ..DaemonState::default()
    };

    // Banner hanya terlihat bila daemon dijalankan manual dari terminal
    // (untuk menguji); lewat VBS/Task Scheduler tidak ada yang melihatnya.
    out(&format!(
        "PerfMan v{} daemon - pengoptimal latar belakang",
        env!("CARGO_PKG_VERSION")
    ));
    out(&format!(
        "pid {} | hak: {} | siklus tiap {} detik | Ctrl+C untuk berhenti",
        st.pid,
        if st.elevated { "Administrator" } else { "biasa" },
        iv.as_secs()
    ));
    if !st.elevated {
        out("Catatan: bukan Administrator - proses sistem dilewati.");
        out("Untuk akses penuh: jalankan scripts\\install-task.bat as admin.");
    }
    out("Status bisa dipantau lewat: perfman monitor");
    out("");

    let mut cycles: u64 = 0;
    let mut freed_total: u64 = 0;
    let mut trimmed_total: usize = 0;
    let mut errors: u64 = 0;

    loop {
        let t0 = Instant::now();
        cycles += 1;

        match sampler.refresh() {
            Ok(snap) => {
                let report = engine.run_cycle(&snap);
                freed_total += report.freed_bytes;
                trimmed_total += report.trimmed_count;

                st.cpu_pct = snap.cpu_pct;
                st.ram_used_pct = snap.used_pct();
                st.ram_free_bytes = snap.mem.avail;
                st.ram_total_bytes = snap.mem.total;
                st.guard_armed = engine.guard_armed();
                st.actions_last_cycle = report.actions.len();
                st.foreground = snap
                    .foreground_pid
                    .and_then(|pid| snap.get(pid))
                    .map(|p| p.name.clone())
                    .unwrap_or_default();

                let now = unix_now();
                for a in &report.actions {
                    let prefix = if a.ok { "" } else { "! " };
                    st.actions
                        .push((now, format!("{prefix}{}", a.text)));
                }
                if st.actions.len() > HISTORY_MAX {
                    let excess = st.actions.len() - HISTORY_MAX;
                    st.actions.drain(0..excess);
                }

                out(&format!(
                    "[siklus {cycles}] CPU {:.0}% | RAM {:.0}% terpakai | bebas {} | aksi: {}",
                    snap.cpu_pct,
                    snap.used_pct(),
                    crate::util::fmt_bytes(snap.mem.avail),
                    report.actions.len()
                ));
                for a in &report.actions {
                    if a.ok {
                        out(&format!("    {}", a.text));
                    } else {
                        out(&format!("  ! {}", a.text));
                    }
                }
            }
            Err(e) => {
                errors += 1;
                err(&format!("[siklus {cycles}] sampling gagal: {e}"));
            }
        }

        st.cycles = cycles;
        st.errors = errors;
        st.freed_total_bytes = freed_total;
        st.trimmed_total = trimmed_total;
        st.last_cycle_unix = unix_now();
        st.uptime_secs = started.elapsed().as_secs();
        if let Err(e) = st.save() {
            errors += 1;
            st.errors = errors;
            err(&format!("gagal menulis daemon.state: {e}"));
        }

        let elapsed = t0.elapsed();
        if elapsed < iv {
            std::thread::sleep(iv - elapsed);
        }
    }
}

/// Tolak jalan bila daemon lain masih hidup (cek kunci berisi PID).
/// File kunci yang tertinggal dari sesi mati tidak masalah: PID-nya sudah
/// tidak ada di daftar proses, jadi kunci dianggap basi dan ditimpa.
fn ensure_single_instance() -> Result<()> {
    let Some(lock) = crate::state::lock_path() else {
        bail!("folder data PerfMan tidak dapat ditemukan (APPDATA?)");
    };
    if let Ok(text) = std::fs::read_to_string(&lock) {
        if let Ok(pid) = text.trim().parse::<u32>() {
            if pid != std::process::id() && pid_alive_perfman(pid) {
                bail!(
                    "daemon sudah berjalan (pid {pid}). Jalankan satu saja; \
                     pantau lewat: perfman monitor"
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

/// Apakah PID itu hidup DAN prosesnya perfman? (bukan sembarang PID
/// daur ulang milik program lain - itu penting agar kunci basi aman.)
pub fn pid_alive_perfman(pid: u32) -> bool {
    let Ok(procs) = win::snapshot_processes() else {
        return false; // platform non-Windows / snapshot gagal: anggap tidak
    };
    procs
        .iter()
        .any(|p| p.pid == pid && p.name.to_ascii_lowercase().starts_with("perfman"))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
