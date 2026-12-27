# =====================================================================
# PerfMan - copot tugas auto-start "PerfMan Watch" dari Task Scheduler.
# Cara pakai:
#   powershell -ExecutionPolicy Bypass -File uninstall-task.ps1
# =====================================================================

param(
    [string]$TaskName = "PerfMan Watch"
)

$ErrorActionPreference = "Stop"

$existing = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
if ($existing) {
    Stop-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
    Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false
    Write-Host "Tugas '$TaskName' telah dicopot." -ForegroundColor Green
} else {
    Write-Host "Tugas '$TaskName' tidak ditemukan (mungkin sudah dicopot)." -ForegroundColor Yellow
}
