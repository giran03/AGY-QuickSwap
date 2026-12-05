@echo off
setlocal EnableExtensions
cd /d "%~dp0.."
title AGY-QuickSwap - Check

rem Usage: .scripts\AGY-QuickSwap Check.bat [quiet]
set "QUIET=0"
if /i "%~1"=="quiet" set "QUIET=1"

echo.
echo ==== AGY-QuickSwap Checks ====
echo.

where cargo >nul 2>&1
if errorlevel 1 (
  echo [error] Rust ^(cargo^) was not found in PATH.
  goto :fail
)

if exist "package.json" (
  echo [1/2] TypeScript check...
  where bun >nul 2>&1
  if not errorlevel 1 (
    call bun run check
  ) else (
    call npm run check
  )
  if errorlevel 1 goto :fail
)

echo [2/2] Rust unit tests...
call cargo test --manifest-path src-tauri/Cargo.toml
if errorlevel 1 goto :fail

echo.
echo All checks passed.
if "%QUIET%"=="0" pause
exit /b 0

:fail
echo.
echo [error] Checks failed.
if "%QUIET%"=="0" pause
exit /b 1
