//! perfman - Windows Performance Management (native Rust).
//! Tujuan: PC Windows 10 Pro tetap responsif saat multitasking berat -
//! banyak aplikasi + file Excel besar dibuka bersamaan, dipakai sehari-hari.
//!
//! Sejak v0.2.0 arsitekturnya dua peran dalam SATU file exe:
//! - `perfman daemon` : PENGOPTIMAL LATAR BELAKANG (dipasang Task Scheduler,
//!   jendela tersembunyi, hak penuh) yang menjalankan engine tiap siklus.
//! - `perfman` / `perfman monitor` : PEMANTAU LIVE - hanya menampilkan,
//!   tidak pernah mengubah apa pun.

mod config;
mod daemon;
mod engine;
mod guard;
mod history;
mod http;
mod monitor;
mod process;
mod sensors;
mod state;
mod telegram;
mod tunnel;
mod tui;
mod updater;
mod util;
mod web;
mod win;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};

use engine::{Action, Engine};
use process::Sampler;
use util::fmt_bytes;

const ABOUT: &str = "PerfMan - Windows Performance Management (native Rust)\n\
Dua peran dalam satu exe: (1) DAEMON pengoptimal latar belakang yang\n\
jalan tersembunyi dengan hak penuh - guard RAM, auto-prioritas, affinity,\n\
aturan per aplikasi (TOML); (2) MONITOR live yang hanya memantau dan\n\
menampilkan status sistem + aksi daemon.";

#[derive(Parser)]
#[command(name = "perfman", version, about = ABOUT)]
struct Cli {
    /// Path file config TOML (default: dicari otomatis, lihat `perfman rules`)
    #[arg(short, long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,

    /// Tampilkan info ekstra
    #[arg(short, long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// PEMANTAU LIVE (default saat double-click): tampilan CPU/RAM + status
    /// daemon latar belakang + riwayat aksinya. Hanya memantau, tidak mengubah.
    Monitor,
    /// JALANKAN PENGOPTIMAL LATAR BELAKANG (dipasang otomatis oleh
    /// scripts\install-task.bat; biasanya tidak perlu dijalankan manual)
    Daemon {
        /// Jeda antar siklus dalam detik (default: dari config, 5 detik)
        #[arg(short = 'i', long)]
        interval: Option<u64>,
    },
    /// Ringkasan sekali jalan: CPU, RAM, dan proses teratas
    Status,
    /// Optimasi sekali jalan: aturan + boost foreground + affinity + guard RAM
    Optimize {
        /// Paksa trim RAM meski watermark guard belum terlampaui
        #[arg(long)]
        force: bool,
    },
    /// Mode pemantau lama: optimasi berulang DI JENDELA INI (Ctrl+C berhenti).
    /// Gunakan `daemon` bila ingin optimasi berjalan tersembunyi di latar belakang.
    Watch {
        /// Jeda antar siklus dalam detik (default: dari config, 5 detik)
        #[arg(short = 'i', long)]
        interval: Option<u64>,
    },
    /// Bebaskan RAM sekarang: trim working set proses teratas
    Trim {
        /// Berapa proses teratas yang di-trim (default: guard.top_n)
        #[arg(short = 'n', long)]
        top: Option<usize>,
    },
    /// Naikkan prioritas proses ke High (target: PID atau nama proses)
    Boost {
        /// PID (angka) atau nama proses, mis. "excel"
        target: String,
    },
    /// Turunkan prioritas proses ke BelowNormal lalu trim memorinya
    Calm {
        /// PID (angka) atau nama proses
        target: String,
    },
    /// Tampilkan config aktif dan semua aturan
    Rules,
    /// Tulis file config default (%APPDATA%, atau --path, atau --stdout)
    Init {
        /// Lokasi file output
        #[arg(long, value_name = "FILE")]
        path: Option<PathBuf>,
        /// Cetak isi ke layar saja, jangan tulis file
        #[arg(long)]
        stdout: bool,
    },
    /// Dashboard TUI live: lihat proses + tombol aksi langsung
    Dashboard,
    /// DASHBOARD WEB dari HP/iPhone + optimasi berjalan bersamaan (v0.4.0).
    /// Alamat tampil di layar; dari mana saja dengan --internet (tunnel
    /// Cloudflare); alamat juga dikirim ke Telegram bila diisi.
    Web {
        /// Port server (default: dari config [web], 8000)
        #[arg(long)]
        port: Option<u16>,
        /// PIN pelindung dashboard (default: dari config [web])
        #[arg(long)]
        pin: Option<String>,
        /// Bisa dibuka dari mana saja lewat tunnel Cloudflare (trycloudflare.com)
        #[arg(long)]
        internet: bool,
        /// Hanya memantau - jangan menjalankan optimasi di sesi ini
        #[arg(long)]
        no_optimize: bool,
        /// Jalankan tanpa jendela di latar belakang (alamat tetap ditulis)
        #[arg(long)]
        background: bool,
        /// Hentikan dashboard yang berjalan di latar belakang
        #[arg(long)]
        stop: bool,
        /// Kirim pesan percobaan ke Telegram lalu keluar
        #[arg(long)]
        telegram_test: bool,
        /// DIAGNOSA koneksi internet/tunnel: periksa cloudflared + internet
        /// lalu coba 4 cara koneksi tunnel (hasilnya tercetak di layar)
        #[arg(long)]
        diagnosa: bool,
        /// tersembunyi: penanda instance hasil mulai-ulang otomatis
        /// pembaruan (sabar menunggu port dilepas instance lama)
        #[arg(long, hide = true)]
        menunggu_restart: bool,
    },
}

fn main() {
    let from_explorer = launched_from_explorer();
    if let Err(e) = real_main(from_explorer) {
        eprintln!();
        eprintln!("ERROR: {e:#}");
        if from_explorer {
            // dijalankan lewat double-click: jangan biarkan pesan error
            // lenyap begitu jendela tertutup
            pause_before_close();
        }
        std::process::exit(1);
    }
}

fn real_main(from_explorer: bool) -> Result<()> {
    let cli = Cli::parse();
    dispatch(cli, from_explorer)
}

/// Semua perintah di bawah bisa dikompilasi untuk platform apa pun;
/// pemanggilan API Windows lewat modul `win` otomatis memberi error
/// yang rapi bila binary dibangun untuk OS lain.
fn dispatch(cli: Cli, from_explorer: bool) -> Result<()> {
    let (cfg, cfg_path) = config::load(cli.config.as_deref())?;

    if cli.verbose {
        match &cfg_path {
            Some(p) => println!("Config   : {}", p.display()),
            None => println!("Config   : default bawaan (file belum ada)"),
        }
    }

    match cli.cmd {
        // Tanpa subcommand = kemungkinan besar dijalankan lewat double-click:
        // buka MONITOR LIVE (tampilan terus-menerus, bukan sekali jalan).
        None => {
            monitor::run()?;
            if from_explorer {
                println!();
                println!("(Monitor ditutup. Optimasi tetap berjalan di latar");
                println!(" belakang bila daemon sudah dipasang lewat");
                println!(" scripts\\install-task.bat. Bila belum: jalankan file");
                println!(" itu sekali sebagai Administrator.)");
                pause_before_close();
            }
            Ok(())
        }
        Some(Cmd::Monitor) => monitor::run(),
        Some(Cmd::Daemon { interval }) => {
            let iv = interval.unwrap_or(cfg.interval_secs).max(1);
            daemon::run(cfg, iv)
        }
        Some(Cmd::Status) => cmd_status(),
        Some(Cmd::Optimize { force }) => cmd_optimize(cfg, force),
        Some(Cmd::Watch { interval }) => cmd_watch(cfg, interval),
        Some(Cmd::Trim { top }) => cmd_trim(cfg, top),
        Some(Cmd::Boost { target }) => cmd_boost(cfg, target),
        Some(Cmd::Calm { target }) => cmd_calm(cfg, target),
        Some(Cmd::Rules) => cmd_rules(cfg, cfg_path),
        Some(Cmd::Init { path, stdout }) => cmd_init(path, stdout),
        Some(Cmd::Dashboard) => tui::run(cfg),
        Some(Cmd::Web {
            port,
            pin,
            internet,
            no_optimize,
            background,
            stop,
            telegram_test,
            diagnosa,
            menunggu_restart,
        }) => {
            let port_final = port.unwrap_or(cfg.web.port);
            web::run(
                cfg,
                web::OpsiWeb {
                    port: port_final,
                    pin,
                    internet,
                    tanpa_optimasi: no_optimize,
                    background,
                    stop,
                    telegram_test,
                    menunggu_restart,
                    diagnosa,
                    config_path: cli.config.clone(),
                },
            )
        }
    }
}

/// True bila proses ini diluncurkan langsung oleh Explorer (double-click).
/// Dipakai agar jendela konsol tidak langsung tertutup sebelum output
/// sempat terbaca; dari cmd/PowerShell/Windows Terminal hasilnya false.
fn launched_from_explorer() -> bool {
    let my_pid = std::process::id();
    let Ok(procs) = win::snapshot_processes() else {
        return false; // platform non-Windows / snapshot gagal: jangan pause
    };
    let Some(ppid) = procs.iter().find(|p| p.pid == my_pid).map(|p| p.ppid) else {
        return false;
    };
    procs
        .iter()
        .any(|p| p.pid == ppid && p.name.eq_ignore_ascii_case("explorer.exe"))
}

/// Tunggu Enter sebelum keluar (hanya dipanggil saat double-click).
fn pause_before_close() {
    use std::io::BufRead;
    println!();
    println!("Tekan Enter untuk menutup jendela...");
    let _ = std::io::stdin().lock().read_line(&mut String::new());
}

// ------------------------------------------------------------------
// pembantu umum
// ------------------------------------------------------------------

fn print_admin_notice() {
    if !win::is_elevated() {
        println!("Catatan: tidak berjalan sebagai Administrator -");
        println!("sebagian proses sistem akan dilewati (akses ditolak).");
        println!("Untuk hasil maksimal, klik kanan > Run as administrator.");
        println!();
    }
}

fn print_actions(actions: &[Action]) {
    if actions.is_empty() {
        println!("  (tidak ada perubahan diperlukan)");
        return;
    }
    for a in actions {
        if a.ok {
            println!("  {}", a.text);
        } else {
            println!("  ! {}", a.text);
        }
    }
}

fn fresh_snapshot() -> Result<process::Snapshot> {
    // dua sampel singkat agar CPU% per proses valid
    let mut s = Sampler::new();
    let _ = s.refresh()?;
    std::thread::sleep(Duration::from_millis(350));
    s.refresh()
}

fn single_snapshot() -> Result<process::Snapshot> {
    // untuk aksi yang tidak butuh CPU% (trim, boost, calm)
    let mut s = Sampler::new();
    s.refresh()
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let head: String = s.chars().take(n.saturating_sub(3)).collect();
    format!("{head}...")
}

fn resolve_targets(
    snap: &process::Snapshot,
    target: &str,
) -> Result<Vec<u32>> {
    if let Ok(pid) = target.parse::<u32>() {
        return Ok(vec![pid]);
    }
    let matches = snap.find_by_name(target);
    if matches.is_empty() {
        bail!(
            "proses \"{target}\" tidak ditemukan. Coba nama exe lengkap \
             (mis. \"excel.exe\") atau PID dari kolom PID."
        );
    }
    Ok(matches.iter().map(|p| p.pid).collect())
}

// ------------------------------------------------------------------
// perintah
// ------------------------------------------------------------------

fn cmd_status() -> Result<()> {
    let snap = fresh_snapshot()?;
    println!("================ PerfMan - Status Sistem ================");
    println!("CPU       : {:>5.1}%", snap.cpu_pct);
    println!(
        "RAM       : {:.0}% terpakai  (bebas: {} dari {})",
        snap.used_pct(),
        fmt_bytes(snap.mem.avail),
        fmt_bytes(snap.mem.total)
    );
    println!(
        "Foreground: {}",
        snap.foreground_pid
            .map(|p| format!("pid {p}"))
            .unwrap_or_else(|| "-".into())
    );
    println!(
        "Hak       : {}",
        if win::is_elevated() {
            "Administrator (akses penuh)"
        } else {
            "biasa (proses terproteksi dilewati)"
        }
    );
    println!();

    let mut list: Vec<&process::ProcessInfo> = snap.processes.iter().collect();
    list.sort_by(|a, b| b.working_set.cmp(&a.working_set));
    println!(
        "{:<8} {:<34} {:<14} {:>12} {:>8}",
        "PID", "NAMA", "PRIORITAS", "RAM", "CPU%"
    );
    println!("{}", "-".repeat(80));
    for p in list.iter().take(15) {
        println!(
            "{:<8} {:<34} {:<14} {:>12} {:>7.1}%",
            p.pid,
            truncate(&p.name, 34),
            p.priority.map(|x| x.label()).unwrap_or("-"),
            fmt_bytes(p.working_set),
            p.cpu_pct
        );
    }
    println!();
    println!("Tip: `perfman monitor` = pemantau live (default double-click).");
    println!("Optimasi latar belakang: pasang lewat scripts\\install-task.bat.");
    Ok(())
}

fn cmd_optimize(cfg: config::Config, force: bool) -> Result<()> {
    print_admin_notice();
    let snap = fresh_snapshot()?;
    let mut engine = Engine::new(cfg);
    println!("Menjalankan satu siklus optimasi penuh...");
    let report = engine.run_cycle(&snap);
    print_actions(&report.actions);
    if report.trimmed_count > 0 {
        println!(
            "  Guard RAM membebaskan {} dari {} proses",
            fmt_bytes(report.freed_bytes),
            report.trimmed_count
        );
    }

    if force {
        let (actions, freed) = engine.force_trim(&snap, None);
        print_actions(&actions);
        println!("  Total RAM dibebaskan (force trim): {}", fmt_bytes(freed));
    }

    println!();
    println!(
        "Selesai. RAM bebas sekarang: {} ({:.0}%)",
        fmt_bytes(snap.mem.avail),
        snap.free_pct()
    );
    Ok(())
}

fn cmd_watch(cfg: config::Config, interval: Option<u64>) -> Result<()> {
    println!(
        "PerfMan v{} - mode pemantau (biarkan berjalan, Ctrl+C untuk berhenti)",
        env!("CARGO_PKG_VERSION")
    );
    print_admin_notice();

    let iv = interval.unwrap_or(cfg.interval_secs).max(1);
    if cfg.guard.enabled {
        println!(
            "Guard RAM: AKTIF (pemicu < {}% RAM bebas, top {} proses, cooldown {}s)",
            cfg.guard.low_pct, cfg.guard.top_n, cfg.guard.cooldown_secs
        );
    } else {
        println!("Guard RAM: nonaktif");
    }
    println!("Siklus setiap {iv} detik. Tip: pasang auto-start lewat scripts/install-task.bat");
    println!();

    let mut engine = Engine::new(cfg);
    let mut sampler = Sampler::new();
    let mut cycle: u64 = 0;
    loop {
        cycle += 1;
        let started = Instant::now();
        match sampler.refresh() {
            Ok(snap) => {
                let report = engine.run_cycle(&snap);
                println!(
                    "[siklus {cycle}] CPU {:.0}% | RAM {:.0}% terpakai | bebas {} | aksi: {}",
                    snap.cpu_pct,
                    snap.used_pct(),
                    fmt_bytes(snap.mem.avail),
                    report.actions.len()
                );
                for a in &report.actions {
                    if a.ok {
                        println!("    {}", a.text);
                    } else {
                        println!("  ! {}", a.text);
                    }
                }
            }
            Err(e) => eprintln!("[siklus {cycle}] sampling gagal: {e}"),
        }
        let elapsed = started.elapsed();
        if elapsed < Duration::from_secs(iv) {
            std::thread::sleep(Duration::from_secs(iv) - elapsed);
        }
    }
}

fn cmd_trim(cfg: config::Config, top: Option<usize>) -> Result<()> {
    print_admin_notice();
    let snap = single_snapshot()?;
    println!(
        "RAM bebas: {} ({:.0}%). Memilih target trim...",
        fmt_bytes(snap.mem.avail),
        snap.free_pct()
    );
    let mut engine = Engine::new(cfg);
    let (actions, freed) = engine.force_trim(&snap, top);
    print_actions(&actions);
    println!("Total RAM dibebaskan: {}", fmt_bytes(freed));
    Ok(())
}

fn cmd_boost(cfg: config::Config, target: String) -> Result<()> {
    print_admin_notice();
    let snap = single_snapshot()?;
    let engine = Engine::new(cfg);
    for pid in resolve_targets(&snap, &target)? {
        let a = engine.boost_one(&snap, pid);
        print_one(a);
    }
    Ok(())
}

fn cmd_calm(cfg: config::Config, target: String) -> Result<()> {
    print_admin_notice();
    let snap = single_snapshot()?;
    let engine = Engine::new(cfg);
    for pid in resolve_targets(&snap, &target)? {
        let a = engine.calm_one(&snap, pid);
        print_one(a);
    }
    Ok(())
}

fn print_one(a: Action) {
    if a.ok {
        println!("  {}", a.text);
    } else {
        println!("  ! {}", a.text);
    }
}

fn cmd_rules(cfg: config::Config, path: Option<PathBuf>) -> Result<()> {
    println!("================ PerfMan - Config Aktif =================");
    match &path {
        Some(p) => println!("Sumber    : {}", p.display()),
        None => println!(
            "Sumber    : default bawaan (belum ada file config - jalankan `perfman init`)"
        ),
    }
    println!(
        "Hak       : {}",
        if win::is_elevated() {
            "Administrator"
        } else {
            "biasa"
        }
    );
    println!("Interval  : {} detik (mode watch)", cfg.interval_secs);
    println!();
    println!(
        "[foreground] boost aplikasi di depan: {}",
        if cfg.foreground.boost_enabled {
            format!("AKTIF -> {}", cfg.foreground.boost_priority)
        } else {
            "nonaktif".into()
        }
    );
    if cfg.guard.enabled {
        println!(
            "[guard]     RAM: AKTIF - pemicu < {}% bebas, pulih > {}% bebas, top {} proses, \
             cooldown {}s, proses min {} MB",
            cfg.guard.low_pct,
            cfg.guard.high_pct,
            cfg.guard.top_n,
            cfg.guard.cooldown_secs,
            cfg.guard.min_working_set_mb
        );
    } else {
        println!("[guard]     RAM: nonaktif");
    }
    println!(
        "[affinity] background: {}",
        if cfg.affinity.enabled {
            format!(
                "AKTIF - {} ke {} core terakhir",
                cfg.affinity.targets.join(", "),
                cfg.affinity.last_cores
            )
        } else {
            "nonaktif".into()
        }
    );
    println!();
    println!("Aturan prioritas ({}):", cfg.rules.len());
    for r in &cfg.rules {
        println!(
            "  {:<26} -> {}",
            r.name,
            r.priority.as_deref().unwrap_or("?")
        );
    }
    println!();
    println!("Proses terlindungi ({}):", cfg.protected.len());
    println!("  {}", cfg.protected.join(", "));
    Ok(())
}

fn cmd_init(path: Option<PathBuf>, stdout: bool) -> Result<()> {
    if stdout {
        print!("{}", config::DEFAULT_TOML);
        return Ok(());
    }
    let out = match path {
        Some(p) => p,
        None => {
            let appdata = std::env::var_os("APPDATA")
                .context("variabel APPDATA tidak ditemukan (bukan sesi desktop?)")?;
            PathBuf::from(appdata).join("perfman-rs").join("perfman.toml")
        }
    };
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("gagal membuat folder {}", dir.display()))?;
    }
    if out.exists() {
        bail!("file sudah ada: {} (hapus dulu bila ingin menimpa)", out.display());
    }
    std::fs::write(&out, config::DEFAULT_TOML)
        .with_context(|| format!("gagal menulis {}", out.display()))?;
    println!("File config default dibuat: {}", out.display());
    println!("Edit sesuai kebutuhan lalu periksa dengan: perfman rules");
    Ok(())
}
