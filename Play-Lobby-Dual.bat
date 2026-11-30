@echo off
setlocal EnableExtensions DisableDelayedExpansion

set "root=%~dp0"
set "buildDir=%root%build\windows\Release"
set "client=%buildDir%\pvz-portable.exe"
if not "%~1"=="" (
    set "client=%~f1"
    set "buildDir=%~dp1."
)
set "resources=%root%local\zh-CN"
set "profiles=%root%local\relay-test"

if not exist "%client%" (
    echo Windows client is missing. Build it with scripts\Build-Windows.ps1 first.
    goto failure
)
if not exist "%buildDir%\pvz-relay-prototype.exe" (
    echo The matching relay server executable is missing. Build it with scripts\Build-Windows.ps1.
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

call :launch 1 A
if errorlevel 1 goto failure
call :launch 2 B
if errorlevel 1 goto failure
echo Open Adventure in both clients. In the host's Create Room dialog, choose LAN Room.
exit /b 0

:launch
set "profile=%profiles%\seat-%~1"
if not exist "%profile%\." mkdir "%profile%"
if not exist "%profile%\." (
    echo Could not create the profile directory "%profile%".
    exit /b 1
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
