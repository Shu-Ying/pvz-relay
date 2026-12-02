@echo off
setlocal
python -c "import sys; sys.exit(sys.version_info < (3, 10))" >nul 2>&1
if not errorlevel 1 (
    python "%~dp0Scripts\Migrate-Workspace.py" pack %*
) else (
    py -3 -c "import sys; sys.exit(sys.version_info < (3, 10))" >nul 2>&1
    if errorlevel 1 (
        echo Install Python 3.10 or later to pack the workspace.
        pause
        exit /b 1
    )
    py -3 "%~dp0Scripts\Migrate-Workspace.py" pack %*
)
set "result=%errorlevel%"
pause
exit /b %result%
