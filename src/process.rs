//! process - model data proses + sampler (CPU% dihitung lewat delta dua sampel).

use std::collections::HashMap;

use anyhow::Result;

use crate::util::Priority;
use crate::win::{self, MemStatus};

/// Satu proses hasil sampling (data siap pakai, bukan mentah Win32).
/// (ppid/threads/commit disimpan sebagai data cadangan tampilan.)
#[allow(dead_code)]
#[derive(Clone)]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: u32,
    pub threads: u32,
    pub name: String,
    pub priority: Option<Priority>,
    pub affinity_mask: Option<u64>,
    pub working_set: u64,
    pub commit: u64,
    pub cpu_pct: f32,
}

/// Snapshot sistem lengkap pada satu titik waktu.
#[derive(Clone)]
pub struct Snapshot {
    pub mem: MemStatus,
    pub cpu_pct: f32,
    /// CPU% per core (delta dua sampel), urut core 0..n.
    pub per_core: Vec<f32>,
    pub processes: Vec<ProcessInfo>,
    pub foreground_pid: Option<u32>,
    pub core_mask: u64,
}

impl Snapshot {
    pub fn get(&self, pid: u32) -> Option<&ProcessInfo> {
        self.processes.iter().find(|p| p.pid == pid)
    }

    /// Cari proses berdasar nama: cocok persis dulu (abaikan besar/kecil huruf),
    /// lalu cocok sebagian (substring). Untuk perintah `boost` / `calm`.
    pub fn find_by_name(&self, target: &str) -> Vec<&ProcessInfo> {
        let t = target.to_ascii_lowercase();
        let exact: Vec<&ProcessInfo> = self
            .processes
            .iter()
            .filter(|p| p.name.to_ascii_lowercase() == t)
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        self.processes
            .iter()
            .filter(|p| p.name.to_ascii_lowercase().contains(t.as_str()))
            .collect()
    }

    /// Persentase RAM yang masih bebas.
    pub fn free_pct(&self) -> f32 {
        if self.mem.total == 0 {
            return 100.0;
        }
        (self.mem.avail as f32 / self.mem.total as f32) * 100.0
    }

    /// Persentase RAM yang terpakai.
    pub fn used_pct(&self) -> f32 {
        100.0 - self.free_pct()
    }
}

/// Sampler menyimpan sampel sebelumnya untuk menghitung CPU% (delta).
/// CPU% per proses = (delta waktu CPU proses) / (delta total waktu sistem) * 100.
pub struct Sampler {
    prev_sys: Option<(u64, u64, u64)>, // (idle, kernel, user), satuan 100ns
    prev_per_core: Option<Vec<(u64, u64)>>, // (idle, total) per core, 100ns
    prev_proc: HashMap<u32, u64>,      // pid -> total (kernel+user), satuan 100ns
}

impl Sampler {
    pub fn new() -> Self {
        Self {
            prev_sys: None,
            prev_per_core: None,
            prev_proc: HashMap::new(),
        }
    }

    /// Ambil satu snapshot sistem. Pemanggilan pertama menghasilkan cpu_pct = 0
    /// karena belum ada pembanding; panggil `refresh` sekali lagi setelah jeda
    /// singkat untuk mendapatkan CPU% valid.
    pub fn refresh(&mut self) -> Result<Snapshot> {
        let mem = win::memory_status()?;
        let (idle, kernel, user) = win::system_times()?;

        // Total waktu sistem = delta kernel + delta user.
        // CPU% sistem = bagian non-idle dari total tersebut.
        let (d_sys_total, cpu_pct) = match self.prev_sys {
            Some((pi, pk, pu)) => {
                let dt = kernel.saturating_sub(pk) + user.saturating_sub(pu);
                let di = idle.saturating_sub(pi);
                let cpu = if dt > 0 {
                    ((dt - di) as f32 / dt as f32) * 100.0
                } else {
                    0.0
                };
                (dt, cpu)
            }
            None => (0, 0.0),
        };
        self.prev_sys = Some((idle, kernel, user));

        let raw = win::snapshot_processes()?;
        let foreground_pid = win::foreground_pid().unwrap_or(None);

        let mut new_times: HashMap<u32, u64> = HashMap::with_capacity(raw.len());
        let mut processes: Vec<ProcessInfo> = Vec::with_capacity(raw.len());

        for r in raw {
            if r.pid == 0 {
                continue;
            }
            let (priority, working_set, commit, affinity_mask, proc_cpu_pct, total100) =
                match win::query_process(r.pid) {
                    Ok(q) => {
                        let total100 = q.kernel_100ns + q.user_100ns;
                        let d_proc = match self.prev_proc.get(&r.pid) {
                            Some(prev) => total100.saturating_sub(*prev),
                            None => 0,
                        };
                        let pct = if d_sys_total > 0 {
                            (d_proc as f32 / d_sys_total as f32) * 100.0
                        } else {
                            0.0
                        };
                        (
                            Priority::from_raw(q.priority_raw),
                            q.working_set,
                            q.commit,
                            q.affinity_mask,
                            pct.min(100.0),
                            total100,
                        )
                    }
                    // proses terproteksi (akses ditolak): tetap tampil, datanya kosong
                    Err(_) => (None, 0, 0, None, 0.0, 0),
                };

            if total100 > 0 {
                new_times.insert(r.pid, total100);
            }
            processes.push(ProcessInfo {
                pid: r.pid,
                ppid: r.ppid,
                threads: r.threads,
                name: r.name,
                priority,
                affinity_mask,
                working_set,
                commit,
                cpu_pct: proc_cpu_pct,
            });
        }
        self.prev_proc = new_times;

        let core_mask = win::system_core_mask().unwrap_or(0);

        // CPU% per core (delta dua sampel; sampel pertama -> 0%)
        let cur_per_core = win::per_core_times().unwrap_or_default();
        let per_core: Vec<f32> = match &self.prev_per_core {
            Some(prev) if cur_per_core.len() == prev.len() => cur_per_core
                .iter()
                .zip(prev.iter())
                .map(|(cur, old)| {
                    let d_total = cur.1.saturating_sub(old.1);
                    let d_idle = cur.0.saturating_sub(old.0);
                    if d_total > 0 {
                        (((d_total - d_idle) as f32 / d_total as f32) * 100.0).clamp(0.0, 100.0)
                    } else {
                        0.0
                    }
                })
                .collect(),
            _ => vec![0.0; cur_per_core.len()],
        };
        self.prev_per_core = Some(cur_per_core);

        Ok(Snapshot {
            mem,
            cpu_pct,
            per_core,
            processes,
            foreground_pid,
            core_mask,
        })
    }
}
