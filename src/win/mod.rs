//! Lapisan API Windows: tipe data bersama + fungsi per-platform.
//! Implementasi asli (Win32, `windows` crate) ada di modul `native`.
//! Di Linux, modul `fallback` TIDAK lagi sekadar stub: semua fungsi
//! PEMBACAAN diimplementasikan sungguhan lewat /proc & /sys, sehingga
//! program (khususnya dashboard web) bisa benar-benar dijalankan dan
//! diuji di Linux. Fungsi AKSI (prioritas/affinity/trim) tetap error
//! di platform non-Windows.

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

/// Ringkasan memori fisik (GlobalMemoryStatusEx / /proc/meminfo).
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

/// Satu partisi disk untuk dashboard web.
#[derive(Clone)]
pub struct DiskInfo {
    pub device: String,
    pub mount: String,
    pub total: u64,
    pub free: u64,
}

impl DiskInfo {
    pub fn used_pct(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        ((self.total - self.free) as f32 / self.total as f32) * 100.0
    }
}

/// Jam sejak PC dinyalakan (Windows: GetTickCount64; Linux: /proc/uptime).
pub fn uptime_secs() -> u64 {
    cfg_uptime_secs()
}

#[cfg(windows)]
fn cfg_uptime_secs() -> u64 {
    unsafe {
        windows::Win32::System::SystemInformation::GetTickCount64() / 1000
    }
}

#[cfg(not(windows))]
fn cfg_uptime_secs() -> u64 {
    fallback::uptime_from_proc()
}

#[cfg(windows)]
pub mod native;

#[cfg(windows)]
pub use native::*;

#[cfg(not(windows))]
pub mod fallback;

#[cfg(not(windows))]
pub use fallback::*;
