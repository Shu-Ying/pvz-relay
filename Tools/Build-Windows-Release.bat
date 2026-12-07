@echo off
setlocal

"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0Scripts\Build-Release.ps1" -WindowsOnly
set "buildResult=%errorlevel%"

pause
exit /b %buildResult%
