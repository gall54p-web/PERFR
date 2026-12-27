# =====================================================================
# PerfMan - copot daemon latar belakang dari Task Scheduler.
# Menghapus tugas "PerfMan Daemon" (dan tugas lama "PerfMan Watch"
# bila masih ada), menghentikan daemon yang sedang jalan, lalu
# membersihkan file kunci.
# Cara pakai:
#   powershell -ExecutionPolicy Bypass -File uninstall-task.ps1
#   (atau klik ganda scripts\uninstall-task.bat)
# =====================================================================

$ErrorActionPreference = "Stop"

# ---- 1) hapus tugas Task Scheduler -----------------------------------
foreach ($name in @("PerfMan Daemon", "PerfMan Watch")) {
    if (Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue) {
        Stop-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
        Unregister-ScheduledTask -TaskName $name -Confirm:$false
        Write-Host "Tugas '$name' telah dicopot." -ForegroundColor Green
    } else {
        Write-Host "Tugas '$name' tidak ditemukan (mungkin sudah dicopot)." -ForegroundColor Yellow
    }
}

# ---- 2) hentikan daemon yang masih hidup (baca PID dari kunci) -------
$lock = Join-Path $env:APPDATA "perfman-rs\daemon.lock"
if (Test-Path $lock) {
    $pidRaw = (Get-Content $lock -ErrorAction SilentlyContinue)
    $daemonPid = 0
    if ($pidRaw) { [int]::TryParse("$pidRaw".Trim(), [ref]$daemonPid) | Out-Null }
    if ($daemonPid -gt 0) {
        $p = Get-Process -Id $daemonPid -ErrorAction SilentlyContinue
        # pastikan yang dihentikan benar-benar perfman, bukan PID daur ulang
        if ($p -and $p.ProcessName -like "perfman*") {
            Stop-Process -Id $daemonPid -Force
            Write-Host "Daemon (pid $daemonPid) dihentikan." -ForegroundColor Green
        }
    }
    Remove-Item $lock -Force -ErrorAction SilentlyContinue
}

Write-Host ""
Write-Host "Selesai. Optimasi latar belakang tidak lagi berjalan."
Write-Host "perfman.exe tetap bisa dipakai manual (monitor/optimize/dll)."
