@echo off
setlocal
where py.exe >nul 2>&1
if errorlevel 1 (
    python "%~dp0scripts\Migrate-Workspace.py" pack %*
) else (
    py -3 "%~dp0scripts\Migrate-Workspace.py" pack %*
)
set "result=%errorlevel%"
pause
exit /b %result%
