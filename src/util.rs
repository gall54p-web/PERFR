//! util - tipe prioritas & pembantu kecil (murni, tanpa API Windows).

use std::fmt;

/// Kelas prioritas proses Windows (setara SetPriorityClass).
/// Urutan penyebutan = urutan prioritas (paling rendah -> paling tinggi).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
    Realtime,
}

impl Priority {
    /// Nilai mentah DWORD yang dipakai Win32 API.
    pub fn raw(self) -> u32 {
        match self {
            Priority::Idle => 0x0000_0040,
            Priority::BelowNormal => 0x0000_4000,
            Priority::Normal => 0x0000_0020,
            Priority::AboveNormal => 0x0000_8000,
            Priority::High => 0x0000_0080,
            Priority::Realtime => 0x0000_0100,
        }
    }

    /// Balik nilai DWORD Win32 menjadi enum (None jika tidak dikenal).
    pub fn from_raw(v: u32) -> Option<Priority> {
        match v {
            0x0000_0040 => Some(Priority::Idle),
            0x0000_4000 => Some(Priority::BelowNormal),
            0x0000_0020 => Some(Priority::Normal),
            0x0000_8000 => Some(Priority::AboveNormal),
            0x0000_0080 => Some(Priority::High),
            0x0000_0100 => Some(Priority::Realtime),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Priority::Idle => "Idle",
            Priority::BelowNormal => "Below Normal",
            Priority::Normal => "Normal",
            Priority::AboveNormal => "Above Normal",
            Priority::High => "High",
            Priority::Realtime => "Realtime",
        }
    }
}

impl fmt::Display for Priority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Parsing nama prioritas dari file config / argumen CLI.
pub fn parse_priority(s: &str) -> Option<Priority> {
    match s.trim().to_ascii_lowercase().as_str() {
        "idle" | "low" => Some(Priority::Idle),
        "below_normal" | "below normal" | "belownormal" | "bawah normal" => {
            Some(Priority::BelowNormal)
        }
        "normal" => Some(Priority::Normal),
        "above_normal" | "above normal" | "abovenormal" => Some(Priority::AboveNormal),
        "high" | "tinggi" => Some(Priority::High),
        "realtime" => Some(Priority::Realtime),
        _ => None,
    }
}

/// Format byte menjadi bentuk ringkas yang enak dibaca.
pub fn fmt_bytes(b: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let v = b as f64;
    if v >= GB {
        format!("{:.2} GB", v / GB)
    } else if v >= MB {
        format!("{:.1} MB", v / MB)
    } else if v >= KB {
        format!("{:.1} KB", v / KB)
    } else {
        format!("{b} B")
    }
}

/// Hitung mask affinity untuk N core TERAKHIR dari mask sistem.
/// Contoh: system_mask = 0b1111, n = 2  ->  0b1100.
/// Dipakai agar proses background hanya menghuni core belakang,
/// sementara aplikasi utama (mis. Excel) bebas memakai core terdepan.
pub fn last_cores_mask(system_mask: u64, n: u32) -> u64 {
    let mut bits: Vec<u32> = Vec::new();
    for i in 0..64 {
        if system_mask & (1u64 << i) != 0 {
            bits.push(i);
        }
    }
    bits.iter().rev().take(n as usize).fold(0u64, |acc, &i| acc | (1u64 << i))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_raw_roundtrip() {
        for p in [
            Priority::Idle,
            Priority::BelowNormal,
            Priority::Normal,
            Priority::AboveNormal,
            Priority::High,
            Priority::Realtime,
        ] {
            assert_eq!(Priority::from_raw(p.raw()), Some(p));
        }
        assert_eq!(Priority::from_raw(0), None);
    }

    #[test]
    fn priority_order() {
        assert!(Priority::Idle < Priority::Realtime);
        assert!(Priority::BelowNormal < Priority::Normal);
        assert!(Priority::High < Priority::Realtime);
    }

    #[test]
    fn priority_parse() {
        assert_eq!(parse_priority("high"), Some(Priority::High));
        assert_eq!(parse_priority(" HIGH "), Some(Priority::High));
        assert_eq!(parse_priority("below_normal"), Some(Priority::BelowNormal));
        assert_eq!(parse_priority("low"), Some(Priority::Idle));
        assert_eq!(parse_priority("tidak-valid"), None);
    }

    #[test]
    fn fmt_bytes_check() {
        assert_eq!(fmt_bytes(0), "0 B");
        assert_eq!(fmt_bytes(2048), "2.0 KB");
        assert_eq!(fmt_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(fmt_bytes(5 * 1024 * 1024 * 1024), "5.00 GB");
    }

    #[test]
    fn last_cores_check() {
        assert_eq!(last_cores_mask(0b1111, 2), 0b1100);
        // core aktif {0,1,3} -> dua core terakhir = {1,3}
        assert_eq!(last_cores_mask(0b1011, 2), 0b1010);
        assert_eq!(last_cores_mask(0, 2), 0);
        assert_eq!(last_cores_mask(u64::MAX, 4), 0xF000_0000_0000_0000);
    }
}
