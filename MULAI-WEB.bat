@echo off
REM =================================================================
REM PerfMan v0.4.0 - MULAI dashboard web dari HP (klik ganda ini).
REM Menjalankan: optimasi + dashboard web di latar belakang TANPA
REM jendela. Alamat tampil di layar + alamat_ip.txt + Telegram.
REM =================================================================
setlocal
cd /d "%~dp0"
title PerfMan - dashboard web dari HP

if not exist perfman.exe goto gagal

echo ==============================================================
echo   PerfMan web - dashboard PC dari HP/iPhone
echo ==============================================================
echo.
perfman.exe web --internet --background
echo.
echo ==============================================================
echo  Program TETAP BERJALAN di latar belakang (tanpa jendela):
echo  - optimasi PC (guard RAM, prioritas aplikasi di depan, dsb.)
echo  - dashboard web untuk dibuka dari HP
echo  Alamat ada di atas / alamat_ip.txt / pesan Telegram.
echo  Jendela ini boleh ditutup sekarang.
echo  Hentikan: klik dua kali STOP-WEB.bat
echo ==============================================================
echo.
pause
exit /b 0

:gagal
echo.
echo [GAGAL] perfman.exe tidak ada di folder ini.
echo        Ekstrak seluruh isi paket ke satu folder tetap.
echo.
pause
exit /b 1
