//! native - semua pemanggilan Win32 asli lewat crate `windows`.
//!
//! Prinsip: SEMUA fungsi di sini aman dipanggil untuk proses apa pun;
//! keputusan "proses mana yang boleh disentuh" bukan tanggung jawab
//! modul ini (lihat `guard` dan `engine`).
//!
//! Hak akses yang diminta per handle:
//! - PROCESS_QUERY_LIMITED_INFORMATION : baca prioritas/affinity/memori
//! - PROCESS_SET_LIMITED_INFORMATION    : ubah prioritas / affinity
//! - PROCESS_SET_QUOTA                  : EmptyWorkingSet (trim RAM)

use std::mem::size_of;

use anyhow::{anyhow, Result};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{
    EmptyWorkingSet, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetPriorityClass, GetProcessAffinityMask, GetProcessTimes, GetSystemTimes,
    OpenProcess, SetProcessAffinityMask, SetPriorityClass, PROCESS_CREATION_FLAGS,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use super::{DiskInfo, MemStatus, ProcQuery, RawProcess};

// ------------------------------------------------------------------
// pembantu internal
// ------------------------------------------------------------------

/// Pembungkus HANDLE yang otomatis menutup handle saat drop.
struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Buka handle proses dengan hak baca + ubah terbatas.
/// Gagal (misal akses ditolak untuk proses terproteksi) -> Err.
fn open_limited(pid: u32) -> Result<HandleGuard> {
    unsafe {
        let h = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION
                | PROCESS_SET_LIMITED_INFORMATION
                | PROCESS_SET_QUOTA,
            false,
            pid,
        )
        .map_err(|e| anyhow!("akses pid {pid} ditolak: {e}"))?;
        Ok(HandleGuard(h))
    }
}

/// FILETIME (dwHighDateTime << 32 | dwLowDateTime) -> u64 (satuan 100ns).
fn filetime_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

// ------------------------------------------------------------------
// enumerasi proses
// ------------------------------------------------------------------

/// Daftar semua proses lewat CreateToolhelp32Snapshot.
pub fn snapshot_processes() -> Result<Vec<RawProcess>> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
            .map_err(|e| anyhow!("snapshot daftar proses gagal: {e}"))?;
        let _guard = HandleGuard(snap);

        let mut entry: PROCESSENTRY32W = Default::default();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;

        let mut out = Vec::new();
        match Process32FirstW(snap, &mut entry) {
            Ok(()) => loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                out.push(RawProcess {
                    pid: entry.th32ProcessID,
                    ppid: entry.th32ParentProcessID,
                    threads: entry.cntThreads,
                    name,
                });
                // Err di sini = daftar habis (ERROR_NO_MORE_FILES), bukan kegagalan fatal
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            },
            Err(_) => {} // daftar kosong / snapshot tidak terbaca
        }
        Ok(out)
    }
}

// ------------------------------------------------------------------
// query per-proses
// ------------------------------------------------------------------

/// Ambil prioritas, working set, commit, waktu CPU, dan affinity sebuah proses
/// lewat SATU handle (hemat syscall, penting saat mode `watch` berjalan tiap detik).
pub fn query_process(pid: u32) -> Result<ProcQuery> {
    unsafe {
        let g = open_limited(pid)?;
        let h = g.0;

        let priority_raw = GetPriorityClass(h);

        let mut mc = PROCESS_MEMORY_COUNTERS::default();
        mc.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        GetProcessMemoryInfo(h, &mut mc, mc.cb)
            .map_err(|e| anyhow!("query memori pid {pid} gagal: {e}"))?;

        let (mut c, mut x, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u)
            .map_err(|e| anyhow!("query waktu CPU pid {pid} gagal: {e}"))?;

        let mut pm: usize = 0;
        let mut sm: usize = 0;
        let affinity_mask = if GetProcessAffinityMask(h, &mut pm, &mut sm).is_ok() {
            Some(pm as u64)
        } else {
            None
        };

        Ok(ProcQuery {
            priority_raw,
            working_set: mc.WorkingSetSize as u64,
            commit: mc.PagefileUsage as u64,
            kernel_100ns: filetime_u64(k),
            user_100ns: filetime_u64(u),
            affinity_mask,
        })
    }
}

// ------------------------------------------------------------------
// aksi
// ------------------------------------------------------------------

/// Ubah kelas prioritas proses (SetPriorityClass).
pub fn set_priority(pid: u32, priority_raw: u32) -> Result<()> {
    unsafe {
        let g = open_limited(pid)?;
        SetPriorityClass(g.0, PROCESS_CREATION_FLAGS(priority_raw))
            .map_err(|e| anyhow!("ubah prioritas pid {pid} gagal: {e}"))
    }
}

/// Trim working set proses (EmptyWorkingSet / psapi).
/// Halaman RAM yang jarang dipakai dilepas ke standby;
/// OS otomatis memuat ulang saat proses membutuhkannya.
pub fn trim_working_set(pid: u32) -> Result<()> {
    unsafe {
        let g = open_limited(pid)?;
        EmptyWorkingSet(g.0).map_err(|e| anyhow!("trim working set pid {pid} gagal: {e}"))
    }
}

/// Ubah affinity proses (SetProcessAffinityMask).
pub fn set_affinity_mask(pid: u32, mask: u64) -> Result<()> {
    unsafe {
        let g = open_limited(pid)?;
        SetProcessAffinityMask(g.0, mask as usize)
            .map_err(|e| anyhow!("ubah affinity pid {pid} gagal: {e}"))
    }
}

// ------------------------------------------------------------------
// info sistem
// ------------------------------------------------------------------

/// Memori fisik sistem (GlobalMemoryStatusEx).
pub fn memory_status() -> Result<MemStatus> {
    unsafe {
        let mut m = MEMORYSTATUSEX::default();
        m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        GlobalMemoryStatusEx(&mut m).map_err(|e| anyhow!("query RAM gagal: {e}"))?;
        Ok(MemStatus {
            load_pct: m.dwMemoryLoad,
            total: m.ullTotalPhys,
            avail: m.ullAvailPhys,
        })
    }
}

/// Total waktu (idle, kernel, user) sistem, satuan 100ns.
/// Dipakai untuk menghitung CPU% lewat selisih dua sampel.
pub fn system_times() -> Result<(u64, u64, u64)> {
    unsafe {
        let (mut i, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u))
            .map_err(|e| anyhow!("query waktu sistem gagal: {e}"))?;
        Ok((filetime_u64(i), filetime_u64(k), filetime_u64(u)))
    }
}

/// PID dari jendela yang sedang aktif di depan (foreground), jika ada.
pub fn foreground_pid() -> Result<Option<u32>> {
    unsafe {
        let hwnd: HWND = GetForegroundWindow();
        if hwnd.0.is_null() {
            return Ok(None);
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid as *mut u32));
        Ok(if pid == 0 { None } else { Some(pid) })
    }
}

/// Cek apakah berjalan dengan hak Administrator.
/// Probe: pid 4 ("System") hanya bisa dibuka oleh proses elevated.
pub fn is_elevated() -> bool {
    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, 4).is_ok() }
}

/// Mask core yang tersedia di sistem (dari affinity proses sendiri).
pub fn system_core_mask() -> Result<u64> {
    unsafe {
        let h = GetCurrentProcess();
        let mut pm: usize = 0;
        let mut sm: usize = 0;
        GetProcessAffinityMask(h, &mut pm, &mut sm)
            .map_err(|e| anyhow!("query mask core gagal: {e}"))?;
        Ok(sm as u64)
    }
}

// ------------------------------------------------------------------
// info tambahan untuk dashboard web (v0.4.0)
// ------------------------------------------------------------------

/// Waktu (idle, total) PER CORE, satuan 100ns - grafik per-core.
/// NtQuerySystemInformation(SystemProcessorPerformanceInformation=8).
pub fn per_core_times() -> Result<Vec<(u64, u64)>> {
    use windows::Wdk::System::SystemInformation::NtQuerySystemInformation;
    use windows::Win32::System::WindowsProgramming::SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION;

    const SYS_PROC_PERF: i32 = 8; // SystemProcessorPerformanceInformation

    let count = system_core_mask()
        .map(|m| m.count_ones().max(1))
        .unwrap_or(1) as usize;
    let len = count * size_of::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>();
    let mut buf = vec![0u8; len];
    let mut ret_len: u32 = 0;
    unsafe {
        let st = NtQuerySystemInformation(
            windows::Wdk::System::SystemInformation::SYSTEM_INFORMATION_CLASS(SYS_PROC_PERF),
            buf.as_mut_ptr() as *mut core::ffi::c_void,
            len as u32,
            &mut ret_len,
        );
        if st.is_err() {
            return Err(anyhow!("query waktu per-core gagal: {st:?}"));
        }
    }
    let infos = unsafe {
        std::slice::from_raw_parts(
            buf.as_ptr() as *const SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION,
            count,
        )
    };
    Ok(infos
        .iter()
        .map(|i| {
            let idle = i.IdleTime as u64;
            // KernelTime di sini SUDAH termasuk idle; total = kernel + user
            let total = (i.KernelTime + i.UserTime) as u64;
            (idle, total)
        })
        .collect())
}

/// Daftar partisi (GetLogicalDrives + GetDiskFreeSpaceExW).
pub fn disks() -> Result<Vec<DiskInfo>> {
    use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetLogicalDrives};
    use windows::core::PCWSTR;

    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = char::from(b'A' + i as u8);
        let root: Vec<u16> = format!("{letter}:\\")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let (mut avail, mut total, mut free2) = (0u64, 0u64, 0u64);
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(root.as_ptr()),
                Some(&mut avail),
                Some(&mut total),
                Some(&mut free2),
            )
            .is_ok()
        };
        if ok && total > 0 {
            out.push(DiskInfo {
                device: format!("{letter}:"),
                mount: format!("{letter}:\\"),
                total,
                free: avail,
            });
        }
    }
    Ok(out)
}

/// Total byte rx/tx semua antarmuka (GetIfTable2), untuk kecepatan jaringan.
pub fn net_counters() -> Result<(u64, u64)> {
    use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};

    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    let rc = unsafe { GetIfTable2(&mut table) };
    if rc.0 != 0 || table.is_null() {
        return Err(anyhow!("GetIfTable2 gagal: {}", rc.0));
    }
    let (mut rx, mut tx) = (0u64, 0u64);
    unsafe {
        let n = (*table).NumEntries as usize;
        for i in 0..n {
            let row = &(*table).Table[i];
            rx += row.InOctets;
            tx += row.OutOctets;
        }
        FreeMibTable(table as *const core::ffi::c_void);
    }
    Ok((rx, tx))
}

/// Nama PC (variabel lingkungan COMPUTERNAME, tanpa API tambahan).
pub fn hostname() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into())
}
