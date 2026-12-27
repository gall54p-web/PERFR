@echo off
REM PerfMan - copot auto-start (Task Scheduler) lewat double-click.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0uninstall-task.ps1" %*
pause
