@echo off
setlocal

"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0scripts\Build-Windows.ps1" -Configuration Release
set "buildResult=%errorlevel%"

pause
exit /b %buildResult%
