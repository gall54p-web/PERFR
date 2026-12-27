//! fallback - stub untuk platform selain Windows.
//! Tujuannya hanya satu: proyek tetap bisa `cargo check` / `cargo test`
//! (logika murni) di Linux/macOS; semua fungsi Windows mengembalikan error.

use anyhow::{anyhow, Result};

use super::{MemStatus, ProcQuery, RawProcess};

fn only_windows<T>() -> Result<T> {
    Err(anyhow!(
        "PerfMan hanya berjalan di Windows 10/11 (64-bit). Binary ini dibangun untuk platform lain."
    ))
}

pub fn snapshot_processes() -> Result<Vec<RawProcess>> {
    only_windows()
}

pub fn query_process(_pid: u32) -> Result<ProcQuery> {
    only_windows()
}

pub fn set_priority(_pid: u32, _priority_raw: u32) -> Result<()> {
    only_windows()
}

pub fn trim_working_set(_pid: u32) -> Result<()> {
    only_windows()
}

pub fn set_affinity_mask(_pid: u32, _mask: u64) -> Result<()> {
    only_windows()
}

pub fn memory_status() -> Result<MemStatus> {
    only_windows()
}

pub fn system_times() -> Result<(u64, u64, u64)> {
    only_windows()
}

pub fn foreground_pid() -> Result<Option<u32>> {
    only_windows()
}

pub fn is_elevated() -> bool {
    false
}

pub fn system_core_mask() -> Result<u64> {
    only_windows()
}
