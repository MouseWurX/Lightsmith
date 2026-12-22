@echo off
rem Installs the Lightsmith job queue runner (per-user scheduled task, no admin).
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1"
echo.
pause
