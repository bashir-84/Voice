@echo off
powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "%~dp0Install-VoiceClip.ps1"
exit /b %errorlevel%
