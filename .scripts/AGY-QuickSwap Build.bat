@echo off
setlocal EnableExtensions
cd /d "%~dp0.."
title AGY-QuickSwap - Build Installer

rem Usage: .scripts\AGY-QuickSwap Build.bat [noclean] [quiet]
set "DO_CLEAN=1"
set "QUIET=0"
for %%A in (%*) do (
  if /i "%%~A"=="noclean" set "DO_CLEAN=0"
  if /i "%%~A"=="quiet" set "QUIET=1"
)

echo.
echo ==== Building AGY-QuickSwap NSIS Installer ====
echo.

where cargo >nul 2>&1
if errorlevel 1 (
  echo [error] Rust ^(cargo^) was not found. Install it from https://rustup.rs and try again.
  goto :fail
)

if exist "package.json" (
  if not exist "node_modules\" (
    echo Installing front-end packages...
    where bun >nul 2>&1 && (call bun install || goto :fail) || (call npm install || goto :fail)
  )
)

if not defined TAURI_SIGNING_PRIVATE_KEY (
  if exist "%USERPROFILE%\.tauri\agy-quickswap.key" (
    set "TAURI_SIGNING_PRIVATE_KEY=%USERPROFILE%\.tauri\agy-quickswap.key"
  )
)

echo Building the app and compressed NSIS installer...
where bun >nul 2>&1
if not errorlevel 1 (
  call bun run tauri build
) else (
  call npm run tauri build
)
if errorlevel 1 goto :fail

set "BUNDLE=src-tauri\target\release\bundle\nsis"
set "SETUP="
for /f "delims=" %%F in ('dir /b /o-d "%BUNDLE%\*-setup.exe" "%BUNDLE%\*.exe" 2^>nul') do (
  if not defined SETUP set "SETUP=%%F"
)
if not defined SETUP (
  echo [error] Build finished but no NSIS .exe installer was found in %BUNDLE%.
  goto :fail
)

if not exist "release\" mkdir "release"
copy /y "%BUNDLE%\%SETUP%" "release\%SETUP%" >nul
if errorlevel 1 (
  echo [error] Could not copy the installer to release\.
  goto :fail
)
if exist "%BUNDLE%\%SETUP%.sig" (
  copy /y "%BUNDLE%\%SETUP%.sig" "release\%SETUP%.sig" >nul
)

powershell -NoProfile -Command "$f = 'release\%SETUP%'; $h = (Get-FileHash -Algorithm SHA256 $f).Hash.ToLower(); Set-Content -Path 'release\SHA256SUMS.txt' -Value \"$h  %SETUP%\" -Encoding ASCII; if (Test-Path \"$f.sig\") { $sig = (Get-Content -Raw \"$f.sig\").Trim(); $ver = (Get-Content -Raw 'package.json' | ConvertFrom-Json).version; $tag = \"v$ver\"; $url = \"https://github.com/giran03/AGY-QuickSwap/releases/download/$tag/%SETUP%\"; $obj = [ordered]@{ version = $ver; notes = \"AGY-QuickSwap $tag\"; pub_date = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ'); platforms = @{ 'windows-x86_64' = @{ signature = $sig; url = $url } } }; $obj | ConvertTo-Json -Depth 4 | Set-Content -Path 'release\latest.json' -Encoding UTF8 }"

for %%A in ("release\%SETUP%") do set "SIZE=%%~zA"
set /a SIZE_MB=%SIZE% / 1048576
echo.
echo Installer ready: release\%SETUP%  ^(about %SIZE_MB% MB^)

if "%DO_CLEAN%"=="1" (
  echo.
  echo Cleaning temporary build files...
  call "%~dp0AGY-QuickSwap Clean.bat" quiet
)

echo.
echo Done.
if "%QUIET%"=="0" pause
exit /b 0

:fail
echo.
echo Build FAILED. Nothing was cleaned up, so you can inspect the output above.
if "%QUIET%"=="0" pause
exit /b 1
