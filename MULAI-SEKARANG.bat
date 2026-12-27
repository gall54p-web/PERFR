@echo off
REM =================================================================
REM PerfMan v0.1.1 - launcher menu (klik ganda file ini).
REM PerfMan adalah program baris perintah; file ini membuatnya
REM nyaman dipakai tanpa perlu membuka Command Prompt.
REM Tip: klik kanan > "Run as administrator" agar proses sistem
REM (mis. SearchIndexer) juga bisa diatur.
REM =================================================================
setlocal
cd /d "%~dp0"
title PerfMan v0.1.1

echo ============================================================
echo   PerfMan v0.1.1 - Manajer Performa Windows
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
echo  [1] Status sistem      - lihat CPU, RAM, proses teratas
echo  [2] Optimasi SEKARANG  - satu siklus penuh
echo  [3] Mode pemantau      - jalan terus (Ctrl+C untuk berhenti)
echo  [4] Dashboard          - Task Manager versi terminal
echo  [5] Keluar
echo.
set "pilihan="
set /p "pilihan=Pilih menu [1-5]: "
if "%pilihan%"=="1" goto m_status
if "%pilihan%"=="2" goto m_optimize
if "%pilihan%"=="3" goto m_watch
if "%pilihan%"=="4" goto m_dashboard
if "%pilihan%"=="5" goto m_keluar
echo.
echo Pilihan tidak dikenal, coba lagi.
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

:m_watch
echo.
perfman.exe watch
echo.
echo (Mode pemantau sudah berhenti.)
echo.
goto menu

:m_dashboard
echo.
perfman.exe dashboard
echo.
echo (Dashboard ditutup.)
echo.
goto menu

:m_keluar
endlocal
exit /b 0

:gagal
echo.
echo [GAGAL] Windows tidak bisa menjalankan perfman.exe.
echo.
echo         Penyebab paling umum dan solusinya ada di
echo         TROUBLESHOOTING.txt (folder ini). Ringkasan:
echo.
echo  1) Muncul "Windows protected your PC"?
echo     - Klik "More info" lalu "Run anyway".
echo     - Supaya tidak muncul lagi: klik kanan perfman.exe,
echo       Properties, centang "Unblock", OK.
echo.
echo  2) File hilang / tidak ada reaksi saat double-click?
echo     - Antivirus mengarantina. Buka Windows Security,
echo       Virus ^& threat protection, Protection history,
echo       pilih perfman, klik Allow/Restore.
echo.
echo  3) Muncul "This app can't run on your PC"?
echo     - File rusak saat unduh, atau Windows 32-bit.
echo     - Ukuran benar: 1.094.656 bytes (lihat SHA256SUMS.txt).
echo.
pause
exit /b 1
