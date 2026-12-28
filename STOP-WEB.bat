@echo off
REM PerfMan v0.4.1 - hentikan dashboard web + optimasi sesi web.
setlocal
cd /d "%~dp0"
title PerfMan - hentikan dashboard web

if not exist perfman.exe goto gagal

perfman.exe web --stop
echo.
pause
exit /b 0

:gagal
echo.
echo [GAGAL] perfman.exe tidak ada di folder ini.
echo.
pause
exit /b 1
