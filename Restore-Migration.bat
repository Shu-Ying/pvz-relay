@echo off
setlocal
set "script=%~dp0Migrate-Workspace.py"
if not exist "%script%" set "script=%~dp0scripts\Migrate-Workspace.py"
where py.exe >nul 2>&1
if errorlevel 1 (
    python "%script%" restore --archive-dir "%~dp0." %*
) else (
    py -3 "%script%" restore --archive-dir "%~dp0." %*
)
set "result=%errorlevel%"
pause
exit /b %result%
