@echo off
REM =================================================================
REM PerfMan - pasang auto-start (Task Scheduler) lewat double-click.
REM Disarankan: klik kanan file ini > Run as administrator.
REM =================================================================
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install-task.ps1" %*
pause
