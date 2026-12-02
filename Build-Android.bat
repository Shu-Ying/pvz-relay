@echo off
setlocal

"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0scripts\Build-Android.ps1"
set "buildResult=%errorlevel%"

pause
exit /b %buildResult%
