@echo off
setlocal
set "pythonCommand=py -3"
%pythonCommand% -c "import sys; sys.exit(sys.version_info < (3, 10))" >nul 2>&1
if errorlevel 1 (
    set "pythonCommand=python"
    python -c "import sys; sys.exit(sys.version_info < (3, 10))" >nul 2>&1
    if errorlevel 1 (
        echo Python 3.10 or newer is required.
        pause
        exit /b 1
    )
)
%pythonCommand% "%~dp0scripts\Migrate-Workspace.py" pack %*
set "result=%errorlevel%"
pause
exit /b %result%
