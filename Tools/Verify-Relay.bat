@echo off
setlocal
set "testOnly="
if /i "%~1"=="--test-only" set "testOnly=1"
pushd "%~dp0.." || exit /b 1
for /f "tokens=2 delims=:" %%P in ('chcp') do for /f "tokens=*" %%C in ("%%P") do set "oldCodePage=%%C"
chcp 65001 >nul

set "cargo=cargo.exe"
where cargo.exe >nul 2>&1
if errorlevel 1 set "cargo=%USERPROFILE%\.cargo\bin\cargo.exe"
if /i not "%cargo%"=="cargo.exe" if not exist "%cargo%" (
    echo Cargo was not found. Install Rust or run this script from a shell with Cargo in PATH.
    goto failure
)

echo [1/2] Running Rust tests...
"%cargo%" test --offline --manifest-path "server\Cargo.toml"
if errorlevel 1 goto failure

echo.
echo [2/2] Running the offline two-seat demo...
"%cargo%" run --offline --manifest-path "server\Cargo.toml"
if errorlevel 1 goto failure

echo.
echo Rust tests and offline demo passed.
if defined testOnly goto success
choice /c YN /n /m "Start the relay server and two connected game windows on this PC? [Y/N] "
if errorlevel 3 goto failure
if errorlevel 2 goto success
if not errorlevel 1 goto failure

"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0Scripts\Run-Relay.ps1"
if errorlevel 1 goto failure
echo Menu or F7 pauses. Press F8 to send 100 sun to the other window, which receives 80.
echo You can also click the teammate portrait to send.
echo F11 reports a test breach. Try seat 1 first. A breach on seat 2 ends the match.

:success
set "result=0"
goto finish

:failure
echo.
echo Verification stopped. See the error above.
set "result=1"

:finish
if not defined testOnly pause
if defined oldCodePage chcp %oldCodePage% >nul
popd
exit /b %result%
