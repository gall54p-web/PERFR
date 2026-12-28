# =====================================================================
# PerfMan v0.4.1 - pasang PENGOPTIMAL LATAR BELAKANG (daemon).
#
# Tugas "PerfMan Daemon" menjalankan `perfman.exe daemon` secara
# TERSEMBUNYI (lewat scripts\daemon-launcher.vbs, tanpa jendela)
# setiap Anda login, dengan HAK TERTINGGI (RunLevel Highest = akses
# penuh ke semua proses, termasuk proses sistem), tanpa batas waktu,
# anti dobel, dan otomatis restart bila gagal.
#
# Cara pakai (WAJIB sebagai Administrator):
#   klik kanan install-task.bat > Run as administrator
#   (atau: powershell -ExecutionPolicy Bypass -File install-task.ps1)
#
# Setelah terpasang: double-click perfman.exe = MONITOR untuk memantau.
# Tugas lama "PerfMan Watch" (v0.1.1) otomatis dicopot bila ada.
# =====================================================================

param(
    [string]$TaskName = "PerfMan Daemon"
)

$ErrorActionPreference = "Stop"

# ---- 1) wajib Administrator (RunLevel Highest butuh hak elevasi) ----
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$isAdmin = (New-Object Security.Principal.WindowsPrincipal($identity)).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    Write-Host "[GAGAL] Installer harus dijalankan sebagai Administrator." -ForegroundColor Red
    Write-Host ""
    Write-Host "Klik kanan scripts\install-task.bat lalu pilih"
    Write-Host "'Run as administrator'. Ini perlu SEKALI saja supaya daemon"
    Write-Host "mendapat akses penuh ke semua proses (hak tertinggi)."
    exit 1
}

# ---- 2) lokasi file --------------------------------------------------
$root = Split-Path -Parent $PSScriptRoot          # <paket>\scripts\ -> <paket>
$exePath = Join-Path $root "perfman.exe"
$vbsPath = Join-Path $PSScriptRoot "daemon-launcher.vbs"

if (-not (Test-Path $exePath)) {
    Write-Host "perfman.exe tidak ditemukan di: $exePath" -ForegroundColor Red
    exit 1
}
if (-not (Test-Path $vbsPath)) {
    Write-Host "daemon-launcher.vbs tidak ditemukan di: $vbsPath" -ForegroundColor Red
    exit 1
}

# ---- 3) copot tugas lama (v0.1.1 "PerfMan Watch") bila ada -----------
foreach ($old in @("PerfMan Watch")) {
    if (Get-ScheduledTask -TaskName $old -ErrorAction SilentlyContinue) {
        Stop-ScheduledTask -TaskName $old -ErrorAction SilentlyContinue
        Unregister-ScheduledTask -TaskName $old -Confirm:$false
        Write-Host "Tugas lama '$old' (v0.1.1) dicopot." -ForegroundColor Yellow
    }
}

# ---- 4) daftarkan tugas daemon ---------------------------------------
# wscript.exe + VBS: satu-satunya cara membersihkan agar program
# konsol tidak menyala jendela hitam sekejap saat login.
$Action = New-ScheduledTaskAction -Execute "wscript.exe" -Argument "`"$vbsPath`""

# hak tertinggi: daemon bisa mengatur proses sistem milik admin juga
$Principal = New-ScheduledTaskPrincipal -UserId $identity.Name `
    -LogonType Interactive -RunLevel Highest

$Trigger = New-ScheduledTaskTrigger -AtLogOn -User $identity.Name

# Catatan penting:
# - ExecutionTimeLimit 0 = tanpa batas (default Task Scheduler mematikan
#   tugas setelah 72 jam - justru menghentikan daemon!)
# - MultipleInstances IgnoreNew = tidak ada dua daemon sekaligus
# - RestartCount 3 tiap 1 menit = daemon hidup lagi bila terhenti gagal
$Settings = New-ScheduledTaskSettingsSet `
    -AllowStartIfOnBatteries `
    -DontStopIfGoingOnBatteries `
    -StartWhenAvailable `
    -MultipleInstances IgnoreNew `
    -RestartCount 3 `
    -RestartInterval (New-TimeSpan -Minutes 1) `
    -ExecutionTimeLimit (New-TimeSpan -Seconds 0)

Register-ScheduledTask -TaskName $TaskName `
    -Action $Action -Trigger $Trigger -Settings $Settings -Principal $Principal `
    -Description "PerfMan daemon: pengoptimal performa latar belakang (guard RAM, auto-prioritas, affinity) - jendela tersembunyi, hak tertinggi. Pantau lewat perfman.exe (monitor)." `
    -Force | Out-Null

# ---- 5) jalankan sekarang (tidak perlu logout/login dulu) ------------
Start-ScheduledTask -TaskName $TaskName

Write-Host ""
Write-Host "Tugas '$TaskName' terpasang dan daemon sedang berjalan." -ForegroundColor Green
Write-Host ""
Write-Host "  Daemon    : jalan TERSEMBUNYI di latar belakang, hak penuh,"
Write-Host "              otomatis tiap login. Tidak ada jendela apa pun."
Write-Host "  Monitor   : klik ganda perfman.exe untuk memantau (Q = keluar)."
Write-Host "  Pengaturan: edit perfman.toml lalu jalankan ulang tugas:"
Write-Host "              Task Scheduler > PerfMan Daemon > klik Run"
Write-Host "  Copot      : klik ganda scripts\uninstall-task.bat (as admin)."
Write-Host ""
Write-Host "Uji cepat: buka perfman.exe - kolom daemon harus tertulis"
Write-Host "STATUS: JALAN (pid ...) dalam beberapa detik."
