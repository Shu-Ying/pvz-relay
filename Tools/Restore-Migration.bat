@echo off
setlocal
set "script=%~dp0Migrate-Workspace.py"
if not exist "%script%" set "script=%~dp0Scripts\Migrate-Workspace.py"
if not exist "%script%" (
    echo Migrate-Workspace.py could not be found beside this launcher or in Scripts.
    pause
    exit /b 1
)
python -c "import sys; sys.exit(sys.version_info < (3, 10))" >nul 2>&1
if not errorlevel 1 (
    python "%script%" restore --archive-dir "%~dp0." %*
) else (
    py -3 -c "import sys; sys.exit(sys.version_info < (3, 10))" >nul 2>&1
    if errorlevel 1 (
        echo Install Python 3.10 or later to restore the workspace.
        pause
        exit /b 1
    )
    py -3 "%script%" restore --archive-dir "%~dp0." %*
)
set "result=%errorlevel%"
pause
exit /b %result%
