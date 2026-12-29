@echo off
REM =================================================================
REM PerfMan v0.5.3 - launcher menu (klik ganda file ini).
REM Peran exe: MONITOR. Optimasi dikerjakan DAEMON latar belakang
REM yang dipasang sekali lewat menu [5] di bawah (butuh Administrator).
REM =================================================================
setlocal
cd /d "%~dp0"
title PerfMan v0.5.3

echo ============================================================
echo   PerfMan v0.5.3 - Manajer Performa Windows
echo   Folder: %~dp0
echo ============================================================
echo.
echo Pemeriksaan cepat perfman.exe ...
echo.
perfman.exe --version
if errorlevel 1 goto gagal
echo.
echo perfman siap dipakai.
echo.

:menu
echo ------------------------------------------------------------
echo  MENU
echo  [1] Monitor live       - CPU/RAM + status daemon (default)
echo  [2] Status sistem      - ringkasan sekali jalan
echo  [3] Optimasi SEKARANG  - satu siklus penuh manual
echo  [4] Dashboard          - Task Manager versi terminal
echo  [5] Pasang daemon      - optimasi otomatis latar belakang
echo                           (klik kanan file INI ^> Run as administrator)
echo  [6] Lepas daemon       - hentikan ^& copot optimasi otomatis
echo  [7] Dashboard WEB       - pantau dari HP, jalan di latar belakang
echo  [8] Berhenti WEB        - hentikan dashboard web
echo  [9] Keluar
echo.
echo  Tip: double-click perfman.exe langsung membuka monitor [1].
echo.
set "pilihan="
set /p "pilihan=Pilih menu [1-9]: "
if "%pilihan%"=="1" goto m_monitor
if "%pilihan%"=="2" goto m_status
if "%pilihan%"=="3" goto m_optimize
if "%pilihan%"=="4" goto m_dashboard
if "%pilihan%"=="5" goto m_install
if "%pilihan%"=="6" goto m_uninstall
if "%pilihan%"=="7" goto m_web
if "%pilihan%"=="8" goto m_webstop
if "%pilihan%"=="9" goto m_keluar
echo.
echo Pilihan tidak dikenal, coba lagi.
echo.
goto menu

:m_monitor
echo.
perfman.exe monitor
echo.
echo (Monitor ditutup. Tekan Q di layar monitor untuk keluar.)
echo.
goto menu

:m_status
echo.
perfman.exe status
echo.
pause
goto menu

:m_optimize
echo.
perfman.exe optimize
echo.
pause
goto menu

:m_dashboard
echo.
perfman.exe dashboard
echo.
echo (Dashboard ditutup.)
echo.
goto menu

:m_install
echo.
echo Memasang daemon latar belakang (butuh hak Administrator)...
echo.
call "%~dp0scripts\install-task.bat"
goto menu

:m_uninstall
echo.
echo Melepas daemon latar belakang...
echo.
call "%~dp0scripts\uninstall-task.bat"
goto menu

:m_web
echo.
echo Menyalakan dashboard web di latar belakang (tunggu alamat muncul)...
echo.
perfman.exe web --internet --background
echo.
pause
goto menu

:m_webstop
echo.
call "%~dp0STOP-WEB.bat"
goto menu

:m_keluar
endlocal
exit /b 0

:gagal
echo.
echo [GAGAL] Windows tidak bisa menjalankan perfman.exe.
echo        (kode keluar: %errorlevel%)
echo.
echo  Coba dulu: klik kanan perfman.exe - Properties - centang
echo  "Unblock" bila ada, lalu jalankan bat ini lagi.
echo         Penyebab paling umum dan solusinya ada di
echo         TROUBLESHOOTING.txt (folder ini). Ringkasan:
echo.
echo  1) Muncul "Windows protected your PC"?
echo     - Klik "More info" lalu "Run anyway".
echo     - Supaya tidak muncul lagi: klik kanan perfman.exe,
echo       Properties, centang "Unblock", OK.
echo.
echo  2) File hilang / tidak ada reaksi saat double-click?
echo     - Antivirus mengkarantina. Buka Windows Security,
echo       Virus ^& threat protection, Protection history,
echo       pilih perfman, klik Allow/Restore.
echo.
echo  3) Muncul "This app can't run on your PC"?
echo     - File rusak saat unduh, atau Windows 32-bit.
echo     - Cocokkan ukuran/SHA-256 dengan SHA256SUMS.txt paket ini.
echo.
pause
exit /b 1
