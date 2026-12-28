//! history - perekaman deret waktu CPU vs RAM untuk GRAFIK LIVE.
//!
//! Ini "pita perekam" PerfMan: setiap sampel (CPU% sistem + RAM% terpakai)
//! dicatat ke buffer melingkar berkapasitas tetap, sehingga monitor dan
//! dashboard bisa menggambar grafik CPU vs RAM bergaya Task Manager:
//! titik terbaru selalu di tepi kanan, jendela waktu bergeser mulus,
//! plus statistik rata-rata/maksimum pada judul grafik.
//!
//! Modul ini juga memiliki renderer grafik (`render_chart`) yang dipakai
//! bersama oleh monitor (sampel tiap 1 detik) dan dashboard (per siklus).

use std::collections::VecDeque;

use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::symbols::Marker;
use ratatui::text::Line;
use ratatui::widgets::{Axis, Block, Chart, Dataset, GraphType, LegendPosition};
use ratatui::Frame;

// ------------------------------------------------------------------
// data
// ------------------------------------------------------------------

/// Satu titik rekaman: CPU% sistem dan RAM% terpakai (keduanya 0-100).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub cpu: f64,
    pub ram: f64,
}

impl Sample {
    pub fn new(cpu_pct: f32, ram_used_pct: f32) -> Self {
        Self {
            cpu: clamp_pct(cpu_pct),
            ram: clamp_pct(ram_used_pct),
        }
    }
}

fn clamp_pct(v: f32) -> f64 {
    v.clamp(0.0, 100.0) as f64
}

/// Statistik ringkas jendela saat ini (untuk judul grafik).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stats {
    pub cpu_avg: f64,
    pub cpu_max: f64,
    pub ram_avg: f64,
    pub ram_max: f64,
}

/// Buffer melingkar CPU/RAM (jendela bergerak ala Task Manager).
pub struct History {
    buf: VecDeque<Sample>,
    cap: usize,
    pushed: u64,
}

impl History {
    /// Kapasitas minimal 1 (nilai 0 dianggap 1 supaya grafik tetap hidup).
    pub fn new(cap: usize) -> Self {
        let cap = cap.max(1);
        Self {
            buf: VecDeque::with_capacity(cap),
            cap,
            pushed: 0,
        }
    }

    /// Catat satu sampel; bila penuh, sampel tertua terdorong keluar
    /// (garis di layar tampak "mengalir" ke kiri, terbaru di kanan).
    pub fn push(&mut self, s: Sample) {
        if self.buf.len() == self.cap {
            self.buf.pop_front();
        }
        self.buf.push_back(s);
        self.pushed = self.pushed.saturating_add(1);
    }

    pub fn cap(&self) -> usize {
        self.cap
    }

    /// Panjang jendela saat ini (jumlah sampel yang masih disimpan).
    #[allow(dead_code)] // dipakai dalam unit test; API kenyamanan
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Berapa sampel sudah dicatat sejak dibuka (termasuk yang terdorong keluar).
    #[allow(dead_code)] // dipakai dalam unit test; berguna untuk API masa depan
    pub fn pushed_total(&self) -> u64 {
        self.pushed
    }

    /// Sampel terbaru (tepi kanan grafik).
    pub fn latest(&self) -> Option<Sample> {
        self.buf.back().copied()
    }

    /// Titik grafik CPU: (x = posisi dalam jendela, y = CPU%).
    /// x terbesar = sampel terbaru.
    pub fn cpu_points(&self) -> Vec<(f64, f64)> {
        self.buf
            .iter()
            .enumerate()
            .map(|(i, s)| (i as f64, s.cpu))
            .collect()
    }

    /// Titik grafik RAM, format sama seperti `cpu_points`.
    pub fn ram_points(&self) -> Vec<(f64, f64)> {
        self.buf
            .iter()
            .enumerate()
            .map(|(i, s)| (i as f64, s.ram))
            .collect()
    }

    /// Rata-rata & maksimum jendela saat ini.
    pub fn stats(&self) -> Stats {
        if self.is_empty() {
            return Stats::default();
        }
        let n = self.buf.len() as f64;
        let mut st = Stats::default();
        for s in &self.buf {
            st.cpu_avg += s.cpu;
            st.ram_avg += s.ram;
            st.cpu_max = st.cpu_max.max(s.cpu);
            st.ram_max = st.ram_max.max(s.ram);
        }
        st.cpu_avg /= n;
        st.ram_avg /= n;
        st
    }
}

// ------------------------------------------------------------------
// renderer grafik (dipakai monitor + dashboard)
// ------------------------------------------------------------------

/// Gambar grafik CPU vs RAM ke `area`.
/// `interval_secs` = jarak antar dua titik (monitor: 1 detik;
/// dashboard: satu siklus engine) untuk label jendela waktu.
pub fn render_chart(f: &mut Frame, area: Rect, hist: &History, interval_secs: u64) {
    let latest = hist.latest();
    let st = hist.stats();
    let iv = interval_secs.max(1);
    let window_secs = hist.cap() as u64 * iv;

    let title = format!(
        " GRAFIK CPU vs RAM (jendela {}) | CPU rata {:.0}% maks {:.0}% | RAM rata {:.0}% maks {:.0}% ",
        fmt_window(window_secs),
        st.cpu_avg,
        st.cpu_max,
        st.ram_avg,
        st.ram_max,
    );

    let cpu = hist.cpu_points();
    let ram = hist.ram_points();
    let datasets = vec![
        Dataset::default()
            .name(format!("CPU {:.0}%", latest.map(|s| s.cpu).unwrap_or(0.0)))
            .marker(Marker::Braille)
            .graph_type(GraphType::Line)
            .style(Style::new().fg(Color::Cyan))
            .data(&cpu),
        Dataset::default()
            .name(format!("RAM {:.0}%", latest.map(|s| s.ram).unwrap_or(0.0)))
            .marker(Marker::Braille)
            .graph_type(GraphType::Line)
            .style(Style::new().fg(Color::Yellow))
            .data(&ram),
    ];

    let half = (window_secs / 2).max(1);
    let x_labels = vec![
        Line::from(format!("-{}", fmt_window(window_secs))),
        Line::from(format!("-{}", fmt_window(half))),
        Line::from("sekarang"),
    ];

    let chart = Chart::new(datasets)
        .block(Block::bordered().title(title))
        .x_axis(
            Axis::default()
                .bounds([0.0, (hist.cap().max(2) - 1) as f64])
                .labels(x_labels),
        )
        .y_axis(
            Axis::default()
                .bounds([0.0, 100.0])
                .labels(vec![
                    Line::from("0%"),
                    Line::from("50%"),
                    Line::from("100%"),
                ]),
        )
        .legend_position(Some(LegendPosition::TopLeft));

    f.render_widget(chart, area);
}

/// 90 -> "90s", 120 -> "2m", 600 -> "10m"
fn fmt_window(secs: u64) -> String {
    if secs >= 120 {
        format!("{}m", secs / 60)
    } else {
        format!("{secs}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn push_menghormati_kapasitas() {
        let mut h = History::new(3);
        for i in 0..10 {
            h.push(Sample::new(i as f32, i as f32 * 2.0));
        }
        assert_eq!(h.len(), 3);
        assert_eq!(h.pushed_total(), 10);
        assert_eq!(h.latest(), Some(Sample::new(9.0, 18.0)));
    }

    #[test]
    fn titik_grafik_sesuai_urutan() {
        let mut h = History::new(8);
        h.push(Sample::new(10.0, 50.0));
        h.push(Sample::new(20.0, 60.0));
        assert_eq!(h.cpu_points(), vec![(0.0, 10.0), (1.0, 20.0)]);
        assert_eq!(h.ram_points(), vec![(0.0, 50.0), (1.0, 60.0)]);
    }

    #[test]
    fn statistik_jendela() {
        let mut h = History::new(10);
        for (c, r) in [(10.0, 60.0), (30.0, 80.0), (20.0, 70.0)] {
            h.push(Sample::new(c as f32, r as f32));
        }
        let st = h.stats();
        assert!((st.cpu_avg - 20.0).abs() < 1e-9);
        assert_eq!(st.cpu_max, 30.0);
        assert!((st.ram_avg - 70.0).abs() < 1e-9);
        assert_eq!(st.ram_max, 80.0);
    }

    #[test]
    fn statistik_kosong() {
        let h = History::new(5);
        assert_eq!(h.stats(), Stats::default());
        assert!(h.latest().is_none());
        assert!(h.cpu_points().is_empty());
    }

    #[test]
    fn sampel_diclamp_ke_0_100() {
        let s = Sample::new(150.0, -5.0);
        assert_eq!(s.cpu, 100.0);
        assert_eq!(s.ram, 0.0);
    }

    #[test]
    fn kapasitas_nol_diperlakukan_satu() {
        let mut h = History::new(0);
        assert_eq!(h.cap(), 1);
        h.push(Sample::new(1.0, 1.0));
        h.push(Sample::new(2.0, 2.0));
        assert_eq!(h.len(), 1);
        assert_eq!(h.latest(), Some(Sample::new(2.0, 2.0)));
    }

    #[test]
    fn fmt_window_check() {
        assert_eq!(fmt_window(90), "90s");
        assert_eq!(fmt_window(120), "2m");
        assert_eq!(fmt_window(600), "10m");
    }

    #[test]
    fn render_chart_tergambar_tanpa_panic() {
        let mut h = History::new(10);
        for i in 0..10 {
            h.push(Sample::new(i as f32 * 7.0, 40.0 + i as f32));
        }
        let mut t = Terminal::new(TestBackend::new(100, 24)).unwrap();
        t.draw(|f| render_chart(f, f.area(), &h, 1)).unwrap();
        let content: String = t
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol().to_string())
            .collect();
        assert!(content.contains("GRAFIK"));
        assert!(content.contains("CPU"));
        assert!(content.contains("RAM"));
    }
}
