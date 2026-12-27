# =====================================================================
# PerfMan - pasang auto-start lewat Task Scheduler.
# Tugas "PerfMan Watch" akan menjalankan `perfman watch` otomatis
# setiap Anda login, tanpa batas waktu, dan mencegah instance ganda.
#
# Cara pakai (PowerShell):
#   powershell -ExecutionPolicy Bypass -File install-task.ps1
# Disarankan: jalankan PowerShell sebagai Administrator
# (klik kanan > Run as administrator) agar PerfMan bebas penuh.
# =====================================================================

param(
    [string]$ExePath = "",
    [string]$TaskName = "PerfMan Watch"
)

$ErrorActionPreference = "Stop"

if (-not $ExePath) {
    # default: perfman.exe ada satu folder di atas folder scripts\
    $ExePath = Join-Path (Split-Path -Parent $PSScriptRoot) "perfman.exe"
}

if (-not (Test-Path $ExePath)) {
    Write-Host "perfman.exe tidak ditemukan di: $ExePath" -ForegroundColor Red
    Write-Host ""
    Write-Host "Letakkan perfman.exe satu folder dengan folder 'scripts', atau:"
    Write-Host "  .\install-task.ps1 -ExePath 'C:\path\ke\perfman.exe'"
    exit 1
}

$Action = New-ScheduledTaskAction -Execute $ExePath -Argument "watch"

$Trigger = New-ScheduledTaskTrigger -AtLogOn

# Catatan penting:
# - ExecutionTimeLimit 0 = tanpa batas (default Task Scheduler mematikan
#   tugas setelah 72 jam - justru menghentikan mode watch!)
# - MultipleInstances IgnoreNew = tidak ada dua perfman sekaligus
$Settings = New-ScheduledTaskSettingsSet `
    -AllowStartIfOnBatteries `
    -DontStopIfGoingOnBatteries `
    -MultipleInstances IgnoreNew `
    -ExecutionTimeLimit (New-TimeSpan -Seconds 0)

Register-ScheduledTask -TaskName $TaskName `
    -Action $Action -Trigger $Trigger -Settings $Settings `
    -Description "PerfMan: optimasi performa otomatis (guard RAM, auto-prioritas proses, affinity)" `
    -Force | Out-Null

Start-ScheduledTask -TaskName $TaskName

Write-Host "Tugas '$TaskName' terpasang dan sedang berjalan." -ForegroundColor Green
Write-Host ""
Write-Host "  Cek status tugas : Task Scheduler > 'PerfMan Watch'"
Write-Host "  Ubah pengaturan   : perfman rules  (lalu edit perfman.toml)"
Write-Host "  Copot auto-start  : jalankan uninstall-task.bat"
