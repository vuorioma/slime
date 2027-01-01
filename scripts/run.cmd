@echo off
setlocal
cd /d "%~dp0.."
if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
where cargo.exe >nul 2>nul
if errorlevel 1 (
    echo Rust is missing. Install the stable Windows MSVC toolchain from https://rustup.rs/
    echo Then launch this file again.
    pause
    exit /b 1
)
rem Visual Studio 2026 Build Tools may be installed even if vswhere finds nothing.
set "VCVARS=%ProgramFiles(x86)%\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
if exist "%VCVARS%" call "%VCVARS%"
if errorlevel 1 goto failed
cargo test || goto failed
cargo run -- %*
if errorlevel 1 goto failed
exit /b 0

:failed
echo Slime could not start. See the error above.
pause
exit /b 1
