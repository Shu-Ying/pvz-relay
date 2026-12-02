@echo off
setlocal
set "testArg="
if /I "%~1"=="test" set "testArg=-AugmentTest"
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0Scripts\Run-Windows.ps1" -ResourceDir "%~dp0..\local\zh-CN" -FullUnlockProfile %testArg%
if errorlevel 1 (
    echo.
    echo Could not start PvZ. See the error above.
    pause
    exit /b 1
)
