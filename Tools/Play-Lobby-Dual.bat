@echo off
setlocal EnableExtensions DisableDelayedExpansion

for %%I in ("%~dp0..") do set "root=%%~fI\"
set "buildDir=%root%build\windows\Release"
set "client=%buildDir%\pvz-portable.exe"
set "testArg="
set "profiles=%root%local\relay-test"
if /I "%~1"=="test" (
    set "testArg=1"
    set "profiles=%root%local\augment-test\lan"
) else if not "%~1"=="" (
    set "client=%~f1"
    set "buildDir=%~dp1."
)
set "resources=%root%local\zh-CN"

if not exist "%client%" (
    echo Windows client is missing. Run Tools\Build-Windows.bat first.
    goto failure
)
if not exist "%buildDir%\pvz-relay-prototype.exe" (
    echo The matching relay server executable is missing. Run Tools\Build-Windows.bat first.
    goto failure
)
if not exist "%resources%\main.pak" (
    echo Chinese game resources are missing. See docs\i18n_plan.md.
    goto failure
)
if not exist "%resources%\properties\." (
    echo Chinese resource properties are missing. See docs\i18n_plan.md.
    goto failure
)

"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0Scripts\Update-ChineseAssets.ps1" -ResourceDir "%resources%"
if errorlevel 1 goto failure

call :launch 1 A
if errorlevel 1 goto failure
call :launch 2 B
if errorlevel 1 goto failure
if defined testArg (
    echo Create a LAN room named Hex Test. Both seats use test mode. Use Ctrl+Shift+F12 to edit presets before joining, or Test during battle.
) else (
    echo Open Adventure in both clients. In the host's Create Room dialog, choose LAN Room.
)
exit /b 0

:launch
set "profile=%profiles%\seat-%~1"
if not exist "%profile%\." mkdir "%profile%"
if not exist "%profile%\." (
    echo Could not create the profile directory "%profile%".
    exit /b 1
)
if defined testArg if not exist "%profile%\userdata\users.dat" (
    if not exist "%profile%\userdata\." mkdir "%profile%\userdata"
    if not exist "%profile%\userdata\user1.dat" copy "%~dp0Scripts\profiles\pvz-full-unlock\user1.dat" "%profile%\userdata\user1.dat" >nul
    if not exist "%profile%\userdata\user1.dat" exit /b 1
    copy "%~dp0Scripts\profiles\pvz-full-unlock\users.dat" "%profile%\userdata\users.dat" >nul
    if errorlevel 1 exit /b 1
)
start "PVZ %~2" /D "%buildDir%" "%client%" -windowed "-resdir=%resources%" "-savedir=%profile%"
if errorlevel 1 (
    echo Could not launch client %~2.
    exit /b 1
)
exit /b 0

:failure
pause
exit /b 1
