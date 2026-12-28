//! fallback - implementasi platform selain Windows.
//!
//! Fungsi PEMBACAAN (monitor) diimplementasikan SUNGGUHAN lewat /proc
//! dan /sys sehingga program - terutama dashboard web - bisa dijalankan
//! dan diuji di Linux. Fungsi AKSI (ubah prioritas / affinity / trim)
//! tetap mengembalikan error: optimasi proses hanya untuk Windows.

use std::fs;
use std::path::Path;

use anyhow::{anyhow, Result};

use super::{DiskInfo, MemStatus, ProcQuery, RawProcess};

fn only_windows<T>() -> Result<T> {
    Err(anyhow!(
        "Optimasi proses hanya berlaku di Windows 10/11 (64-bit). Binary ini dibangun untuk platform lain."
    ))
}

fn read_trim(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

fn read_trim_str(p: &str) -> Option<String> {
    read_trim(Path::new(p))
}

/// Skala tick /proc -> satuan 100ns (dipakai Sampler, sama seperti FILETIME).
fn tick_100ns() -> u64 {
    let clk = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let clk = if clk > 0 { clk as u64 } else { 100 };
    10_000_000 / clk.max(1)
}

fn page_size() -> u64 {
    let ps = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if ps > 0 {
        ps as u64
    } else {
        4096
    }
}

// ------------------------------------------------------------------
// aksi (Windows saja)
// ------------------------------------------------------------------

pub fn set_priority(_pid: u32, _priority_raw: u32) -> Result<()> {
    only_windows()
}

pub fn trim_working_set(_pid: u32) -> Result<()> {
    only_windows()
}

pub fn set_affinity_mask(_pid: u32, _mask: u64) -> Result<()> {
    only_windows()
}

pub fn foreground_pid() -> Result<Option<u32>> {
    Ok(None) // tidak ada jendela foreground di sesi non-desktop
}

pub fn is_elevated() -> bool {
    unsafe { libc::geteuid() == 0 }
}

// ------------------------------------------------------------------
// pembacaan sistem - /proc & /sys
// ------------------------------------------------------------------

pub fn memory_status() -> Result<MemStatus> {
    let text = fs::read_to_string("/proc/meminfo")
        .map_err(|e| anyhow!("baca /proc/meminfo gagal: {e}"))?;
    let mut total = 0u64;
    let mut avail = 0u64;
    for line in text.lines() {
        let mut it = line.split_whitespace();
        let key = it.next().unwrap_or("");
        let val = it.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) * 1024;
        match key {
            "MemTotal:" => total = val,
            "MemAvailable:" => avail = val,
            _ => {}
        }
    }
    if total == 0 {
        return Err(anyhow!("/proc/meminfo kosong / tidak dikenali"));
    }
    let load_pct = if total == 0 {
        0
    } else {
        ((total.saturating_sub(avail)) as f32 / total as f32 * 100.0) as u32
    };
    Ok(MemStatus { load_pct, total, avail })
}

/// Baris "cpu" / "cpuN" /proc/stat -> (idle, total) dalam tick.
fn parse_cpu_line(line: &str) -> Option<(u64, u64)> {
    let toks: Vec<&str> = line.split_whitespace().collect();
    if toks.len() < 5 {
        return None;
    }
    let v: Vec<u64> = toks[1..]
        .iter()
        .map(|t| t.parse::<u64>().unwrap_or(0))
        .collect();
    let total: u64 = v.iter().take(8).sum(); // user..steal
    let idle = *v.get(3).unwrap_or(&0) + *v.get(4).unwrap_or(&0); // idle + iowait
    Some((idle, total))
}

/// (idle, kernel, user) sistem total, satuan 100ns (untuk CPU% delta).
pub fn system_times() -> Result<(u64, u64, u64)> {
    let text = fs::read_to_string("/proc/stat")
        .map_err(|e| anyhow!("baca /proc/stat gagal: {e}"))?;
    let line = text
        .lines()
        .find(|l| l.starts_with("cpu "))
        .ok_or_else(|| anyhow!("baris cpu tidak ada di /proc/stat"))?;
    let (idle, total) = parse_cpu_line(line).ok_or_else(|| anyhow!("baris cpu rusak"))?;
    // kernel ~ total - idle - user perkiraan; cukup: kernel dianggap total,
    // user 0 - Sampler hanya memakai (kernel+user) sebagai total dan idle.
    let f = tick_100ns();
    Ok((idle * f, total * f, 0))
}

/// Waktu (idle, total) PER CORE, satuan 100ns - untuk grafik per-core.
pub fn per_core_times() -> Result<Vec<(u64, u64)>> {
    let text = fs::read_to_string("/proc/stat")
        .map_err(|e| anyhow!("baca /proc/stat gagal: {e}"))?;
    let f = tick_100ns();
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with("cpu") && !line.starts_with("cpu ") {
            if let Some((idle, total)) = parse_cpu_line(line) {
                out.push((idle * f, total * f));
            }
        }
    }
    if out.is_empty() {
        return Err(anyhow!("tidak ada baris cpuN di /proc/stat"));
    }
    Ok(out)
}

fn core_count() -> usize {
    per_core_times().map(|v| v.len()).unwrap_or(1)
}

pub fn system_core_mask() -> Result<u64> {
    let n = core_count();
    if n >= 64 {
        return Ok(u64::MAX);
    }
    Ok((1u64 << n) - 1)
}

pub fn hostname() -> String {
    read_trim_str("/proc/sys/kernel/hostname").unwrap_or_else(|| "PC".into())
}

pub fn uptime_from_proc() -> u64 {
    read_trim_str("/proc/uptime")
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()))
        .map(|f| f as u64)
        .unwrap_or(0)
}

/// Stat /proc/pid/stat: (ppid, utime, stime, threads) dalam tick.
fn proc_stat_ticks(pid: u32) -> Option<(u32, u64, u64, u32)> {
    let text = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let close = text.rfind(')')?;
    let rest = text[close + 1..].split_whitespace();
    let t: Vec<&str> = rest.collect();
    let get = |i: usize| t.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    Some((
        get(1) as u32, // ppid
        get(11),      // utime
        get(12),      // stime
        get(18) as u32, // num_threads
    ))
}

fn proc_rss_bytes(pid: u32) -> u64 {
    let st = read_trim_str(&format!("/proc/{pid}/statm"));
    st.and_then(|s| {
        s.split_whitespace()
            .nth(1)
            .and_then(|v| v.parse::<u64>().ok())
    })
    .map(|pages| pages * page_size())
    .unwrap_or(0)
}

pub fn snapshot_processes() -> Result<Vec<RawProcess>> {
    let mut out = Vec::new();
    let dir = fs::read_dir("/proc").map_err(|e| anyhow!("baca /proc gagal: {e}"))?;
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        if pid == 0 {
            continue;
        }
        let stat = match proc_stat_ticks(pid) {
            Some(s) => s,
            None => continue, // proses baru mati / tak terbaca
        };
        let comm = read_trim_str(&format!("/proc/{pid}/comm")).unwrap_or_else(|| name.clone());
        out.push(RawProcess {
            pid,
            ppid: stat.0,
            threads: stat.3,
            name: comm,
        });
    }
    Ok(out)
}

pub fn query_process(pid: u32) -> Result<ProcQuery> {
    let stat = proc_stat_ticks(pid).ok_or_else(|| anyhow!("baca /proc/{pid}/stat gagal"))?;
    let f = tick_100ns();
    Ok(ProcQuery {
        priority_raw: 0, // kelas prioritas Windows tidak ada di Linux
        working_set: proc_rss_bytes(pid),
        commit: 0,
        kernel_100ns: stat.2 * f,
        user_100ns: stat.1 * f,
        affinity_mask: None,
    })
}

pub fn disks() -> Result<Vec<DiskInfo>> {
    let text = fs::read_to_string("/proc/self/mounts")
        .map_err(|e| anyhow!("baca /proc/self/mounts gagal: {e}"))?;
    let mut out: Vec<DiskInfo> = Vec::new();
    for line in text.lines() {
        let t: Vec<&str> = line.split_whitespace().collect();
        if t.len() < 3 {
            continue;
        }
        let (dev, mount, fstype) = (t[0], t[1], t[2]);
        let fsys = [
            "ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs", "zfs", "ntfs",
            "vfat", "exfat", "overlay", "overlayfs", "apfs",
        ];
        if !fsys.contains(&fstype) || dev.starts_with("/dev/loop") {
            continue;
        }
        // satu device = satu baris (bind-mount dobel tidak ditampilkan)
        if out.iter().any(|d| d.device == dev) {
            continue;
        }
        let cstr = match std::ffi::CString::new(mount) {
            Ok(c) => c,
            Err(_) => continue,
        };
        let (total, free) = match unsafe { statvfs_of(&cstr) } {
            Some(v) => v,
            None => continue,
        };
        if total == 0 {
            continue;
        }
        // unescape label mount octal (mis. \040 untuk spasi)
        let mount_disp = mount.replace("\\040", " ");
        out.push(DiskInfo {
            device: dev.to_string(),
            mount: mount_disp,
            total,
            free,
        });
    }
    Ok(out)
}

unsafe fn statvfs_of(path: &std::ffi::CStr) -> Option<(u64, u64)> {
    let mut st: libc::statvfs = std::mem::zeroed();
    if libc::statvfs(path.as_ptr(), &mut st) != 0 {
        return None;
    }
    let frsize = st.f_frsize.max(1) as u64;
    Some((st.f_blocks as u64 * frsize, st.f_bavail as u64 * frsize))
}

/// Total byte rx/tx semua antarmuka (tanpa loopback), untuk kecepatan jaringan.
pub fn net_counters() -> Result<(u64, u64)> {
    let text = fs::read_to_string("/proc/net/dev")
        .map_err(|e| anyhow!("baca /proc/net/dev gagal: {e}"))?;
    let (mut rx, mut tx) = (0u64, 0u64);
    for line in text.lines().skip(2) {
        let (ifname, rest) = match line.split_once(':') {
            Some(v) => v,
            None => continue,
        };
        if ifname.trim() == "lo" {
            continue;
        }
        let nums: Vec<u64> = rest
            .split_whitespace()
            .map(|v| v.parse::<u64>().unwrap_or(0))
            .collect();
        if nums.len() >= 9 {
            rx += nums[0];
            tx += nums[8];
        }
    }
    Ok((rx, tx))
}
