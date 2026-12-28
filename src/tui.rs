//! tui - dashboard live ala Task Manager di terminal (ratatui 0.29 + crossterm).
//!
//! Dashboard ini bukan sekadar tampilan: setiap interval siklus ia menjalankan
//! engine penuh (aturan, boost foreground, affinity, guard RAM) - jadi tugas
//! `perfman watch` bisa langsung dipantau sambil menekan tombol aksi.
//!
//! Sejak v0.3.0 dashboard juga menggambar GRAFIK CPU vs RAM (module `history`)
//! di bawah header - perekaman jendela 120 titik per siklus; tombol `M`
//! menampilkan/menyembunyikannya bila ingin tabel proses lebih lapang.

use std::time::{Duration, Instant};

use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Cell, Clear, Gauge, Paragraph, Row, Table, TableState};
use ratatui::{DefaultTerminal, Frame};

use crate::config::Config;
use crate::engine::{Action, Engine};
use crate::history::{render_chart, History, Sample};
use crate::process::{ProcessInfo, Sampler, Snapshot};
use crate::util::{fmt_bytes, Priority};
use crate::win;

/// Berapa titik yang direkam untuk grafik dashboard
/// (default interval 5 detik -> jendela 10 menit).
const DASH_WINDOW: usize = 120;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortMode {
    Ram,
    Cpu,
    Name,
}

impl SortMode {
    fn label(self) -> &'static str {
        match self {
            SortMode::Ram => "RAM",
            SortMode::Cpu => "CPU",
            SortMode::Name => "Nama",
        }
    }
}

struct App {
    engine: Engine,
    sampler: Sampler,
    snap: Snapshot,
    rows: Vec<ProcessInfo>, // snapshot terakhir, terurut sesuai mode sort
    hist: History, // perekam CPU/RAM untuk grafik
    state: TableState,
    sort: SortMode,
    log: Vec<String>,
    show_chart: bool,
    show_help: bool,
    elevated: bool,
    cycle: u64,
    should_quit: bool,
}

/// Titik masuk dashboard. `ratatui::init()` menyiapkan terminal (alternate
/// screen + raw mode + panic hook); `restore()` mengembalikan terminal.
pub fn run(cfg: Config) -> Result<()> {
    let mut app = App::new(cfg)?;
    let mut terminal = ratatui::init();
    let res = app.event_loop(&mut terminal);
    ratatui::restore();
    res
}

impl App {
    fn new(cfg: Config) -> Result<Self> {
        let mut sampler = Sampler::new();
        // Dua sampel awal (jeda singkat) supaya CPU% valid sejak siklus
        // pertama - CPU% dihitung dari delta dua sampel (src/process.rs).
        let _ = sampler.refresh()?;
        std::thread::sleep(Duration::from_millis(300));
        let snap = sampler.refresh()?;
        let engine = Engine::new(cfg);
        let elevated = win::is_elevated();
        let mut app = Self {
            engine,
            sampler,
            snap,
            rows: Vec::new(),
            hist: History::new(DASH_WINDOW),
            state: TableState::default(),
            sort: SortMode::Ram,
            log: Vec::new(),
            show_chart: true,
            show_help: false,
            elevated,
            cycle: 0,
            should_quit: false,
        };
        app.resort();
        app.state.select(Some(0));
        app.log.push("Dashboard siap. Tekan H untuk bantuan.".into());
        app.log.push("Grafik CPU vs RAM: CPU=cyan, RAM=kuning (M untuk sembunyikan).".into());
        Ok(app)
    }

    fn event_loop(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        let iv = Duration::from_secs(self.engine.cfg.interval_secs.max(1));
        while !self.should_quit {
            self.refresh_tick()?;
            terminal.draw(|f| self.render(f))?;

            let deadline = Instant::now() + iv;
            while !self.should_quit && Instant::now() < deadline {
                if event::poll(Duration::from_millis(120))? {
                    if let Event::Key(k) = event::read()? {
                        if k.kind == KeyEventKind::Press {
                            self.on_key(k);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Satu siklus: sampling -> catat grafik -> engine -> perbarui tampilan.
    fn refresh_tick(&mut self) -> Result<()> {
        self.cycle += 1;
        let snap = self.sampler.refresh()?;
        self.hist.push(Sample::new(snap.cpu_pct, snap.used_pct()));
        let report = self.engine.run_cycle(&snap);
        self.snap = snap;
        self.resort();
        for a in report.actions {
            self.push_log(a);
        }
        Ok(())
    }

    fn push_log(&mut self, a: Action) {
        let line = if a.ok {
            format!("[s{}] {}", self.cycle, a.text)
        } else {
            format!("[s{}] ! {}", self.cycle, a.text)
        };
        self.log.push(line);
        if self.log.len() > 200 {
            let excess = self.log.len() - 200;
            self.log.drain(0..excess);
        }
    }

    fn resort(&mut self) {
        let mut rows = self.snap.processes.clone();
        match self.sort {
            SortMode::Ram => rows.sort_by(|a, b| b.working_set.cmp(&a.working_set)),
            SortMode::Cpu => rows.sort_by(|a, b| b.cpu_pct.total_cmp(&a.cpu_pct)),
            SortMode::Name => rows
                .sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())),
        }
        self.rows = rows;
        if self.rows.is_empty() {
            self.state.select(None);
        } else {
            let max = self.rows.len() - 1;
            let cur = self.state.selected().unwrap_or(0).min(max);
            self.state.select(Some(cur));
        }
    }

    // ------------------------- input -------------------------

    fn on_key(&mut self, key: KeyEvent) {
        // Ctrl+C selalu keluar
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.should_quit = true;
            return;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            KeyCode::Char('h') => self.show_help = !self.show_help,
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::PageDown => self.move_selection(10),
            KeyCode::PageUp => self.move_selection(-10),
            KeyCode::Home => {
                if !self.rows.is_empty() {
                    self.state.select(Some(0));
                }
            }
            KeyCode::End => {
                if !self.rows.is_empty() {
                    let last = self.rows.len() - 1;
                    self.state.select(Some(last));
                }
            }
            KeyCode::Char('1') => {
                self.sort = SortMode::Ram;
                self.resort();
            }
            KeyCode::Char('2') => {
                self.sort = SortMode::Cpu;
                self.resort();
            }
            KeyCode::Char('3') => {
                self.sort = SortMode::Name;
                self.resort();
            }
            KeyCode::Char('m') | KeyCode::Char('M') => {
                self.show_chart = !self.show_chart;
            }
            KeyCode::Char('t') => self.act_on_selected(|app, pid| {
                app.engine.trim_one(&app.snap, pid)
            }),
            KeyCode::Char('b') => self.act_on_selected(|app, pid| {
                app.engine.boost_one(&app.snap, pid)
            }),
            KeyCode::Char('c') => self.act_on_selected(|app, pid| {
                app.engine.calm_one(&app.snap, pid)
            }),
            KeyCode::Char('g') => {
                let snap = self.snap.clone();
                let (actions, freed) = self.engine.force_trim(&snap, None);
                for a in actions {
                    self.push_log(a);
                }
                self.log.push(format!(
                    "[s{}] guard manual: total membebaskan {}",
                    self.cycle,
                    fmt_bytes(freed)
                ));
            }
            _ => {}
        }
    }

    fn move_selection(&mut self, delta: i32) {
        if self.rows.is_empty() {
            return;
        }
        let max = self.rows.len() - 1;
        let cur = self.state.selected().unwrap_or(0);
        let next = if delta >= 0 {
            cur.saturating_add(delta.unsigned_abs() as usize).min(max)
        } else {
            cur.saturating_sub(delta.unsigned_abs() as usize)
        };
        self.state.select(Some(next));
    }

    fn act_on_selected<F>(&mut self, f: F)
    where
        F: for<'a> Fn(&'a App, u32) -> Action,
    {
        if let Some(i) = self.state.selected() {
            if let Some(p) = self.rows.get(i) {
                let a = f(self, p.pid);
                self.push_log(a);
            }
        }
    }

    // ------------------------- render -------------------------

    fn render(&mut self, f: &mut Frame) {
        let area = f.area();
        let chart_h: u16 = if self.show_chart { 9 } else { 0 };
        let chunks = Layout::vertical([
            Constraint::Length(4),
            Constraint::Length(chart_h), // grafik CPU vs RAM (0 = disembunyikan)
            Constraint::Min(8),
            Constraint::Length(7),
            Constraint::Length(2),
        ])
        .split(area);

        self.render_header(f, chunks[0]);
        if self.show_chart {
            render_chart(f, chunks[1], &self.hist, self.engine.cfg.interval_secs.max(1));
        }
        self.render_table(f, chunks[2]);
        self.render_log(f, chunks[3]);
        self.render_footer(f, chunks[4]);
        if self.show_help {
            self.render_help(f, area);
        }
    }

    fn render_header(&self, f: &mut Frame, area: Rect) {
        let block = Block::bordered()
            .title(" PerfMan - dashboard | Q: keluar  H: bantuan ");
        let inner = block.inner(area);
        f.render_widget(block, area);

        let rows = Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).split(inner);
        let info_area = rows[0];
        let gauges_area = rows[1];

        let fg = self
            .snap
            .foreground_pid
            .map(|p| p.to_string())
            .unwrap_or_else(|| "-".into());
        let info = format!(
            " siklus {}  |  foreground: pid {}  |  core: {}  |  hak: {}  |  urut: {}",
            self.cycle,
            fg,
            core_count(self.snap.core_mask),
            if self.elevated { "admin" } else { "biasa" },
            self.sort.label(),
        );
        f.render_widget(Paragraph::new(info), info_area);

        let halves = Layout::horizontal([
            Constraint::Percentage(50),
            Constraint::Percentage(50),
        ])
        .split(gauges_area);

        let cpu = (self.snap.cpu_pct.clamp(0.0, 100.0) / 100.0) as f64;
        f.render_widget(
            Gauge::default()
                .ratio(cpu)
                .label(format!(" CPU {:.0}% ", self.snap.cpu_pct))
                .gauge_style(Style::new().fg(load_color(self.snap.cpu_pct))),
            halves[0],
        );

        let ram_used = self.snap.used_pct();
        f.render_widget(
            Gauge::default()
                .ratio((ram_used / 100.0) as f64)
                .label(format!(
                    " RAM {:.0}% - bebas {} ",
                    ram_used,
                    fmt_bytes(self.snap.mem.avail)
                ))
                .gauge_style(Style::new().fg(load_color(ram_used))),
            halves[1],
        );
    }

    fn render_table(&mut self, f: &mut Frame, area: Rect) {
        let fg_pid = self.snap.foreground_pid;
        let rows: Vec<Row> = self
            .rows
            .iter()
            .map(|p| {
                let mut name_spans = vec![Span::raw(p.name.clone())];
                if fg_pid == Some(p.pid) {
                    name_spans.push(Span::styled(
                        " *FG*",
                        Style::new().fg(Color::Cyan).bold(),
                    ));
                }
                Row::new(vec![
                    Cell::from(Text::from(p.pid.to_string()).alignment(Alignment::Right)),
                    Cell::from(Line::from(name_spans)),
                    Cell::from(Line::from(Span::styled(
                        p.priority.map(|x| x.label().to_string()).unwrap_or_else(|| "-".into()),
                        Style::new().fg(prio_color(p.priority)),
                    ))),
                    Cell::from(Text::from(fmt_bytes(p.working_set)).alignment(Alignment::Right)),
                    Cell::from(
                        Text::from(format!("{:.1}%", p.cpu_pct)).alignment(Alignment::Right),
                    ),
                ])
            })
            .collect();

        let widths = [
            Constraint::Percentage(8),
            Constraint::Percentage(36),
            Constraint::Percentage(16),
            Constraint::Percentage(21),
            Constraint::Percentage(19),
        ];
        let table = Table::new(rows, widths)
            .header(
                Row::new(vec![
                    Cell::from("PID"),
                    Cell::from("NAMA"),
                    Cell::from("PRIORITAS"),
                    Cell::from("RAM (WS)"),
                    Cell::from("CPU%"),
                ])
                .style(Style::new().bold()),
            )
            .block(Block::bordered().title(format!(
                " Proses ({}) - urut: {} | FG = aplikasi di depan ",
                self.rows.len(),
                self.sort.label()
            )))
            .row_highlight_style(Style::new().bg(Color::Rgb(40, 60, 90)))
            .highlight_symbol("> ");
        f.render_stateful_widget(table, area, &mut self.state);
    }

    fn render_log(&self, f: &mut Frame, area: Rect) {
        let start = self.log.len().saturating_sub(5);
        let text = self.log[start..].join("\n");
        let widget = Paragraph::new(text).block(Block::bordered().title(" Log tindakan "));
        f.render_widget(widget, area);
    }

    fn render_footer(&self, f: &mut Frame, area: Rect) {
        let rows = Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).split(area);
        let keys = " T:trim  B:boost  C:calm  G:guard  M:grafik  1/2/3:urut  H:bantuan  Q:keluar";
        f.render_widget(
            Paragraph::new(Span::styled(keys, Style::new().fg(Color::Cyan))),
            rows[0],
        );

        let g = &self.engine.cfg.guard;
        let status = format!(
            " Guard RAM: {}  |  Boost FG: {}  |  Affinity: {}",
            on_off(g.enabled, &format!("<{}% bebas, top {}", g.low_pct, g.top_n)),
            on_off(
                self.engine.cfg.foreground.boost_enabled,
                &self.engine.cfg.foreground.boost_priority
            ),
            on_off(
                self.engine.cfg.affinity.enabled,
                &format!("{} core terakhir", self.engine.cfg.affinity.last_cores)
            ),
        );
        f.render_widget(Paragraph::new(status.dim()), rows[1]);
    }

    fn render_help(&self, f: &mut Frame, area: Rect) {
        let popup = centered_rect(62, 55, area);
        let text = vec![
            Line::from(""),
            Line::from(Span::styled("Tombol", Style::new().bold().fg(Color::Cyan))),
            Line::from("  j / k, panah     : pilih proses"),
            Line::from("  T                : trim (bebaskan RAM) proses terpilih"),
            Line::from("  B                : boost proses terpilih ke High"),
            Line::from("  C                : calm proses terpilih (Below Normal + trim)"),
            Line::from("  G                : jalankan guard RAM sekarang (top-N terbesar)"),
            Line::from("  M                : tampil/sembunyikan grafik CPU vs RAM"),
            Line::from("  1 / 2 / 3        : urut berdasar RAM / CPU / nama"),
            Line::from("  Ctrl+C, Q, Esc   : keluar"),
            Line::from(""),
            Line::from(Span::styled(
                "Catatan keamanan:",
                Style::new().bold().fg(Color::Green),
            )),
            Line::from("  - Aplikasi yang sedang dipakai (FG) tidak pernah di-trim."),
            Line::from("  - Proses terlindungi Windows tidak disentuh."),
            Line::from("  - Trim hanya melepas halaman jarang-pakai ke standby,"),
            Line::from("    aman: OS memuat ulang otomatis bila dibutuhkan."),
            Line::from(""),
            Line::from("  h : tutup bantuan ini"),
        ];
        f.render_widget(Clear, popup);
        let widget = Paragraph::new(text).block(Block::bordered().title(" Bantuan "));
        f.render_widget(widget, popup);
    }
}

// ------------------------- pembantu kecil -------------------------

fn on_off(enabled: bool, detail: &str) -> String {
    if enabled {
        format!("AKTIF ({detail})")
    } else {
        "nonaktif".into()
    }
}

fn core_count(mask: u64) -> u64 {
    mask.count_ones() as u64
}

fn load_color(pct: f32) -> Color {
    if pct < 60.0 {
        Color::Green
    } else if pct < 85.0 {
        Color::Yellow
    } else {
        Color::Red
    }
}

fn prio_color(p: Option<Priority>) -> Color {
    match p {
        Some(Priority::Realtime) => Color::Red,
        Some(Priority::High) => Color::LightGreen,
        Some(Priority::AboveNormal) => Color::Green,
        Some(Priority::Normal) => Color::Reset,
        Some(Priority::BelowNormal) => Color::Yellow,
        Some(Priority::Idle) | None => Color::DarkGray,
    }
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let v = Layout::vertical([
        Constraint::Percentage((100 - percent_y) / 2),
        Constraint::Percentage(percent_y),
        Constraint::Percentage((100 - percent_y) / 2),
    ])
    .split(r);
    Layout::horizontal([
        Constraint::Percentage((100 - percent_x) / 2),
        Constraint::Percentage(percent_x),
        Constraint::Percentage((100 - percent_x) / 2),
    ])
    .split(v[1])[1]
}
