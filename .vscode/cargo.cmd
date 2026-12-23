@echo off
rem Runs cargo with the MSVC linker available, for the editor's tasks.
rem vcvars64.bat takes about a second, so the few values cargo needs from it
rem are cached in msvc-env.cmd beside this file. Delete it after changing the
rem Visual Studio installation.
setlocal
cd /d "%~dp0.."
if exist "%USERPROFILE%\.cargo\bin\cargo.exe" set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
if not exist "%~dp0msvc-env.cmd" call :capture
if exist "%~dp0msvc-env.cmd" call "%~dp0msvc-env.cmd"
cargo %*
exit /b %errorlevel%

:capture
setlocal
set "VCVARS=%ProgramFiles(x86)%\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
if not exist "%VCVARS%" exit /b 0
call "%VCVARS%" >nul 2>nul
set "MSVC_BIN="
for %%I in (link.exe) do set "MSVC_BIN=%%~dp$PATH:I"
if not defined MSVC_BIN exit /b 0
if not exist target mkdir target
>"%~dp0msvc-env.cmd" echo set "PATH=%MSVC_BIN%;%%PATH%%"
>>"%~dp0msvc-env.cmd" echo set "LIB=%LIB%"
>>"%~dp0msvc-env.cmd" echo set "LIBPATH=%LIBPATH%"
>>"%~dp0msvc-env.cmd" echo set "INCLUDE=%INCLUDE%"
exit /b 0
