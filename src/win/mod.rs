//! Lapisan API Windows: tipe data bersama + fungsi per-platform.
//! Implementasi asli (Win32, `windows` crate) ada di modul `native`.
//! Di platform lain, modul `fallback` mengembalikan error yang rapi
//! sehingga proyek tetap bisa di-compile (dan diuji) di mana pun.

/// Satu entri dari CreateToolhelp32Snapshot.
pub struct RawProcess {
    pub pid: u32,
    pub ppid: u32,
    pub threads: u32,
    pub name: String,
}

/// Hasil query per-proses lewat satu handle.
pub struct ProcQuery {
    pub priority_raw: u32,
    pub working_set: u64,
    pub commit: u64,
    pub kernel_100ns: u64,
    pub user_100ns: u64,
    pub affinity_mask: Option<u64>,
}

/// Ringkasan memori fisik (GlobalMemoryStatusEx).
#[allow(dead_code)] // load_pct disimpan untuk API/tampilan masa depan
#[derive(Clone)]
pub struct MemStatus {
    pub load_pct: u32,
    pub total: u64,
    pub avail: u64,
}

impl Default for MemStatus {
    fn default() -> Self {
        Self { load_pct: 0, total: 0, avail: 0 }
    }
}

#[cfg(windows)]
pub mod native;

#[cfg(windows)]
pub use native::*;

#[cfg(not(windows))]
pub mod fallback;

#[cfg(not(windows))]
pub use fallback::*;
