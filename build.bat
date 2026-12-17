@echo off
setlocal
cd /d "%~dp0"
set "CARGO=%USERPROFILE%\.cargo\bin\cargo.exe"
where cargo >nul 2>nul && set "CARGO=cargo"
if "%CARGO%"=="cargo" goto build
if exist "%CARGO%" goto build

echo Rust not found, downloading installer...
curl.exe -fL -o "%TEMP%\rustup-init.exe" https://win.rustup.rs/x86_64
if errorlevel 1 goto fail
echo If it asks about Visual Studio Build Tools, agree. Then choose the default install.
"%TEMP%\rustup-init.exe"
if not exist "%CARGO%" goto fail

:build
echo [1/2] Building, first time takes several minutes...
"%CARGO%" build --release > build.log 2>&1
if errorlevel 1 goto fail
copy /y "target\release\sc-client.exe" "sc-client.exe" >nul

echo [2/2] Making installer...
"%CARGO%" build --release -p sc-client-setup >> build.log 2>&1
if errorlevel 1 goto fail
set "PY="
where python >nul 2>nul && set "PY=python"
where py >nul 2>nul && set "PY=py"
if not defined PY goto nopython
%PY% installer\pack.py target\release\sc-client-setup.exe target\release\sc-client.exe SC-Client-Setup.exe >> build.log 2>&1
if errorlevel 1 goto fail
echo.
echo DONE: SC-Client-Setup.exe is in this folder.
pause
exit /b 0

:nopython
echo.
echo sc-client.exe is ready, but no installer: Python is needed to pack it.
pause
exit /b 1

:fail
echo.
echo FAILED. Send build.log (or a screenshot of this window) to Claude.
pause
exit /b 1
