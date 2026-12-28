//! monitor - tampilan PEMANTAU LIVE (default saat perfman.exe di-double-click).
//!
//! Peran layar ini murni MEMANTAU: kondisi CPU/RAM diambil langsung dari
//! Windows, sementara status + riwayat aksi pengoptimal dibaca dari file
//! `daemon.state` yang ditulis daemon latar belakang. Monitor tidak pernah
//! mengubah prioritas/affinity/RAM proses apa pun - supaya membuka layar ini
//! tidak pernah menambah beban PC yang sedang sibuk.
//!
//! Sejak v0.3.0 monitor juga menggambar GRAFIK CPU vs RAM live: setiap
//! detik kondisi CPU%/RAM% dicatat ke `history` (jendela 2 menit) lalu
//! digambar sebagai dua garis - CPU (cyan) dan RAM (kuning) - lengkap
//! dengan rata-rata/maksimum jendela, bergaya Task Manager.
//!
//! Tombol: Q / Esc / Ctrl+C = keluar. Refresh tiap 1 detik.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};

use crate::history::{render_chart, History, Sample};
use crate::process::{Sampler, Snapshot};
use crate::state::{self, DaemonState};
use crate::util::fmt_bytes;
use crate::win;

/// Berapa sampel yang direkam untuk grafik (1 sampel / detik -> 2 menit).
const MONITOR_WINDOW: usize = 120;

/// Dianggap "lambat merespons" bila siklus terakhir daemon lebih tua dari
/// (3 x interval + 15) detik - beri kelonggaran saat sistem sedang berat.
fn stale_secs(st: &DaemonState) -> u64 {
    st.interval_secs.saturating_mul(3).saturating_add(15)
}

/// Titik masuk monitor.
pub fn run() -> Result<()> {
    let mut terminal = ratatui::init();
    let res = event_loop(&mut terminal);
    ratatui::restore();
    res
}

fn event_loop(terminal: &mut DefaultTerminal) -> Result<()> {
    let mut sampler = Sampler::new();
    // Dua sampel awal (jeda singkat) supaya CPU% valid sejak layar pertama
    // kali digambar - CPU% dihitung dari delta dua sampel (src/process.rs).
    let _ = sampler.refresh()?;
    std::thread::sleep(Duration::from_millis(300));
    let mut snap = sampler.refresh()?;

    let elevated = win::is_elevated();
    let mut hist = History::new(MONITOR_WINDOW);

    loop {
        // catat sampel untuk GRAFIK CPU vs RAM sebelum menggambar
        hist.push(Sample::new(snap.cpu_pct, snap.used_pct()));

        terminal.draw(|f| render(f, &snap, &hist, elevated))?;

        // tunggu maksimal 1 detik; keluar bila Q / Esc / Ctrl+C
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            if event::poll(deadline - now)? {
                if let Event::Key(k) = event::read()? {
                    if k.kind == KeyEventKind::Press && is_quit(&k) {
                        return Ok(());
                    }
                }
            }
        }
        snap = sampler.refresh()?;
    }
}

fn is_quit(k: &KeyEvent) -> bool {
    if k.code == KeyCode::Esc {
        return true;
    }
    if k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL) {
        return true;
    }
    matches!(k.code, KeyCode::Char('q') | KeyCode::Char('Q'))
}

// ------------------------------------------------------------------
// render
// ------------------------------------------------------------------

fn render(f: &mut Frame, snap: &Snapshot, hist: &History, elevated: bool) {
    let st = state::load_latest();
    let area = f.area();
    let chunks = Layout::vertical([
        Constraint::Length(5), // sistem (3 baris teks)
        Constraint::Min(6),    // GRAFIK CPU vs RAM (sisa ruang)
        Constraint::Length(9),  // status daemon
        Constraint::Length(5),  // aksi terakhir
        Constraint::Length(1),  // footer
    ])
    .split(area);

    render_sistem(f, chunks[0], snap, elevated);
    render_chart(f, chunks[1], hist, 1); // monitor: 1 titik per detik
    render_daemon(f, chunks[2], &st);
    render_aksi(f, chunks[3], &st);
    render_footer(f, chunks[4]);
}

fn render_sistem(f: &mut Frame, area: Rect, snap: &Snapshot, elevated: bool) {
    let block = Block::bordered()
        .title(format!(" PerfMan v{} - MONITOR LIVE ", env!("CARGO_PKG_VERSION")));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let cpu = format!("{:.0}%", snap.cpu_pct);
    let fg = snap
        .foreground_pid
        .and_then(|pid| snap.get(pid))
        .map(|p| p.name.clone())
        .unwrap_or_else(|| "-".into());

    let lines = vec![
        Line::from(format!(
            " CPU : {cpu:>5}    RAM : {:.0}% terpakai  (bebas {} dari {})",
            snap.used_pct(),
            fmt_bytes(snap.mem.avail),
            fmt_bytes(snap.mem.total)
        )),
        Line::from(format!(" Aplikasi aktif : {fg}")),
        Line::from(format!(
            " Hak : {}   refresh tiap 1 detik",
            if elevated { "Administrator" } else { "biasa" }
        )),
    ];
    f.render_widget(Paragraph::new(lines), inner);
}

fn render_daemon(f: &mut Frame, area: Rect, st: &Option<DaemonState>) {
    let block = Block::bordered().title(" PENGOPTIMAL LATAR BELAKANG (daemon) ");
    let inner = block.inner(area);
    f.render_widget(block, area);

    let mut lines: Vec<Line> = Vec::new();

    match st {
        None => {
            lines.push(Line::from(Span::styled(
                " BELUM TERPASANG - optimasi otomatis latar belakang belum aktif.",
                Style::new().fg(Color::Red),
            )));
            lines.push(Line::from(format!(
                " Pasang SEKALI: klik kanan {} lalu \"Run as administrator\",",
                r"scripts\install-task.bat"
            )));
            lines.push(Line::from(
                " setelah itu daemon jalan otomatis tiap login (tersembunyi).",
            ));
        }
        Some(st) => {
            let age = unix_now().saturating_sub(st.last_cycle_unix);
            let alive = pid_alive_perfman(st.pid);
            let stale_limit = stale_secs(st);
            if alive && age <= stale_limit {
                lines.push(status_line(
                    Color::Green,
                    format!(
                        " STATUS: JALAN - pid {} {}",
                        st.pid,
                        if st.elevated {
                            "(Administrator, akses penuh)"
                        } else {
                            "(hak biasa - sebagian proses sistem dilewati)"
                        }
                    ),
                ));
            } else if alive {
                lines.push(status_line(
                    Color::Yellow,
                    format!(
                        " STATUS: JALAN tapi data terakhir {} detik lalu (interval {}) -",
                        age, st.interval_secs
                    ),
                ));
                lines.push(Line::from(
                    "          sistem sedang sangat sibuk, atau daemon sedang kesulitan.",
                ));
            } else {
                lines.push(status_line(
                    Color::Red,
                    format!(
                        " STATUS: TIDAK JALAN (data terakhir milik pid {}, {} detik lalu)",
                        st.pid, age
                    ),
                ));
                lines.push(Line::from(format!(
                    " Aktifkan lagi lewat Task Scheduler > \"PerfMan Daemon\", atau {}",
                    r"scripts\install-task.bat (as administrator)."
                )));
            }
            lines.push(Line::from(format!(
                " Uptime {} | siklus {} | error {}",
                fmt_uptime(st.uptime_secs),
                st.cycles,
                st.errors
            )));
            let guard = if !st.guard_enabled {
                "nonaktif".to_string()
            } else if st.guard_armed {
                "SIAGA".to_string()
            } else {
                "DINGIN (setelah bertindak / menunggu RAM pulih)".to_string()
            };
            lines.push(Line::from(format!(
                " Guard RAM: {guard} | aksi siklus terakhir: {}",
                st.actions_last_cycle
            )));
            lines.push(Line::from(format!(
                " Total dibebaskan: {} ({} proses di-trim)",
                fmt_bytes(st.freed_total_bytes),
                st.trimmed_total
            )));
        }
    }

    f.render_widget(Paragraph::new(lines), inner);
}

fn status_line(color: Color, text: String) -> Line<'static> {
    Line::from(Span::styled(text, Style::new().fg(color)))
}

fn render_aksi(f: &mut Frame, area: Rect, st: &Option<DaemonState>) {
    let block = Block::bordered().title(" AKSI TERAKHIR DARI DAEMON ");
    let inner = block.inner(area);
    f.render_widget(block, area);

    let lines: Vec<Line> = match st {
        None => vec![Line::from(" (daemon belum pernah jalan - belum ada aksi.)")],
        Some(st) => {
            if st.actions.is_empty() {
                vec![Line::from(
                    " (belum ada aksi - sistem sehat, tidak ada yang perlu diubah.)",
                )]
            } else {
                let now = unix_now();
                st.actions
                    .iter()
                    .rev()
                    .take(inner.height as usize)
                    .map(|(unix, text)| {
                        let age = now.saturating_sub(*unix);
                        let span = if text.starts_with('!') {
                            Span::styled(
                                format!(" [{}] {}", fmt_ago(age), &text[1..]),
                                Style::new().fg(Color::Yellow),
                            )
                        } else {
                            Span::styled(
                                format!(" [{}] {text}", fmt_ago(age)),
                                Style::new().fg(Color::DarkGray),
                            )
                        };
                        Line::from(span)
                    })
                    .collect()
            }
        }
    };
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_footer(f: &mut Frame, area: Rect) {
    let hint = " Q: keluar  |  grafik: CPU (cyan) vs RAM (kuning)  |  dashboard penuh: perfman dashboard ";
    f.render_widget(Paragraph::new(hint), area);
}

// ------------------------------------------------------------------
// pembantu kecil
// ------------------------------------------------------------------

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Apakah PID itu hidup dan prosesnya perfman? Pakai snapshot milik monitor
/// sendiri (murah: data sudah ada, tidak menambah query Windows).
fn pid_alive_perfman(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let Ok(procs) = win::snapshot_processes() else {
        return false;
    };
    procs
        .iter()
        .any(|p| p.pid == pid && p.name.to_ascii_lowercase().starts_with("perfman"))
}

/// 12345 -> "03:25:45"
fn fmt_uptime(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

/// 45 -> "45s", 125 -> "2m", 9000 -> "2j 30m"
fn fmt_ago(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else {
        format!("{}j {}m", secs / 3600, (secs % 3600) / 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::ProcessInfo;
    use crate::win::MemStatus;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn uptime_fmt() {
        assert_eq!(fmt_uptime(0), "00:00:00");
        assert_eq!(fmt_uptime(12345), "03:25:45");
        assert_eq!(fmt_uptime(3600 * 26), "26:00:00");
    }

    #[test]
    fn ago_fmt() {
        assert_eq!(fmt_ago(45), "45s");
        assert_eq!(fmt_ago(125), "2m");
        assert_eq!(fmt_ago(9000), "2j 30m");
    }

    #[test]
    fn stale_limit_wajar() {
        let mut st = DaemonState::default();
        st.interval_secs = 5;
        assert_eq!(stale_secs(&st), 30); // 3x5 + 15
        st.interval_secs = 60;
        assert_eq!(stale_secs(&st), 195); // 3x60 + 15
        st.interval_secs = 0;
        assert_eq!(stale_secs(&st), 15); // tetap ada kelonggaran dasar
    }

    #[test]
    fn quit_keys() {
        use ratatui::crossterm::event::KeyEvent;
        let mk = |c: char, m: KeyModifiers| KeyEvent {
            code: KeyCode::Char(c),
            modifiers: m,
            kind: KeyEventKind::Press,
            state: ratatui::crossterm::event::KeyEventState::NONE,
        };
        assert!(is_quit(&mk('q', KeyModifiers::NONE)));
        assert!(is_quit(&mk('Q', KeyModifiers::NONE)));
        assert!(is_quit(&mk('c', KeyModifiers::CONTROL)));
        assert!(!is_quit(&mk('c', KeyModifiers::NONE)));
        assert!(is_quit(&KeyEvent {
            code: KeyCode::Esc,
            ..mk(' ', KeyModifiers::NONE)
        }));
    }

    fn fake_snap() -> Snapshot {
        let gb = 1024 * 1024 * 1024;
        Snapshot {
            mem: MemStatus { load_pct: 60, total: 16 * gb, avail: 6 * gb },
            cpu_pct: 23.5,
            per_core: vec![10.0; 4],
            processes: vec![ProcessInfo {
                pid: 1,
                ppid: 0,
                threads: 1,
                name: "EXCEL.EXE".into(),
                priority: None,
                affinity_mask: None,
                working_set: 4 * gb,
                commit: 0,
                cpu_pct: 5.0,
            }],
            foreground_pid: Some(1),
            core_mask: 0xFF,
        }
    }

    fn fake_hist() -> History {
        let mut h = History::new(MONITOR_WINDOW);
        for i in 0..MONITOR_WINDOW {
            h.push(Sample::new((i % 40) as f32, 55.0 + (i % 10) as f32));
        }
        h
    }

    /// Seluruh layar monitor (termasuk grafik) harus tergambar tanpa panic
    /// dan panel GRAFIK benar-benar hadir di buffer.
    #[test]
    fn render_monitor_lengkap_tanpa_panic() {
        let mut t = Terminal::new(TestBackend::new(110, 30)).unwrap();
        t.draw(|f| render(f, &fake_snap(), &fake_hist(), true))
            .unwrap();
        let content: String = t
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol().to_string())
            .collect();
        assert!(content.contains("MONITOR LIVE"));
        assert!(content.contains("GRAFIK CPU vs RAM"));
        assert!(content.contains("PENGOPTIMAL"));
    }

}
