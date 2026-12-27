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

set "bushSrc=%root%assets\widescreen_bush"
if not exist "%bushSrc%\." set "bushSrc=%root%client\assets\widescreen_bush"
set "bushDst=%buildDir%\assets\widescreen_bush"
if not exist "%bushDst%\." mkdir "%bushDst%"
if not exist "%bushDst%\." (
    echo Could not create the widescreen bush asset directory "%bushDst%".
    goto failure
)
for %%F in (
    bush_cover.png bush_cover_night.png
    bush_base.png b3_1.png b3_2.png b3_3.png b3_4.png b3_5.png b3_6.png b3_7.png
    b4_1.png b4_2.png b4_3.png leaf.png
    nbush_base.png nb3_1.png nb3_2.png nb3_3.png nb3_4.png nb3_5.png nb3_6.png nb3_7.png
    nb4_1.png nb4_2.png nb4_3.png nleaf.png
) do (
    if exist "%bushSrc%\%%F" (
        if /I not "%bushSrc%"=="%bushDst%" (
            copy /Y "%bushSrc%\%%F" "%bushDst%\%%F" >nul
            if errorlevel 1 (
                echo Could not copy widescreen bush asset "%%F" to "%bushDst%".
                goto failure
            )
        )
    )
    if not exist "%bushDst%\%%F" (
        echo Missing widescreen bush asset: "%bushDst%\%%F"
        goto failure
    )
)

set "uiSrc=%root%assets\ui"
if not exist "%uiSrc%\." set "uiSrc=%root%client\assets\ui"
set "uiDst=%buildDir%\assets\ui"
if not exist "%uiDst%\." mkdir "%uiDst%"
if not exist "%uiDst%\." (
    echo Could not create the UI asset directory "%uiDst%".
    goto failure
)
for %%F in (
    main_menu_relay_grave.png
    draft_panel_frame.png
    plant_card_bg.png
    hex_card_silver.png
    hex_card_gold.png
    hex_card_prismatic.png
    hex_card_amplified.png
    hex_card_pact.png
    hex_pollution_tray.png
    btn_refresh_normal.png
    btn_refresh_amplified.png
    btn_refresh_pact.png
    fx_star_sparkle.png
    plant_detail_panel.png
    plant_info_badge.png
) do (
    if exist "%uiSrc%\%%F" (
        if /I not "%uiSrc%"=="%uiDst%" (
            copy /Y "%uiSrc%\%%F" "%uiDst%\%%F" >nul
            if errorlevel 1 (
                echo Could not copy UI asset "%%F" to "%uiDst%".
                goto failure
            )
        )
    )
    if not exist "%uiDst%\%%F" (
        echo Missing UI asset: "%uiDst%\%%F"
        goto failure
    )
)

set "modSrc=%root%assets\mod_assets\images"
if not exist "%modSrc%\." set "modSrc=%root%client\assets\mod_assets\images"
set "modDst=%buildDir%\mod_assets\images"
if not exist "%modDst%\." mkdir "%modDst%"
if not exist "%modDst%\." (
    echo Could not create the mod image directory "%modDst%".
    goto failure
)
for %%F in (driftwood.png driftwood_splinters.png) do (
    if exist "%modSrc%\%%F" (
        if /I not "%modSrc%"=="%modDst%" (
            copy /Y "%modSrc%\%%F" "%modDst%\%%F" >nul
            if errorlevel 1 (
                echo Could not copy mod image "%%F" to "%modDst%".
                goto failure
            )
        )
    )
    if not exist "%modDst%\%%F" (
        echo Missing mod image: "%modDst%\%%F"
        goto failure
    )
)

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
