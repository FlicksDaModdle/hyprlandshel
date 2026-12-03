@echo off
setlocal
rem Fetches WebKit and builds its Windows port. Safe to run again after a failure.
rem Optional: set WEBKIT_DIR (default C:\W\WebKit) or JOBS (default 6) first.

if not defined WEBKIT_DIR set "WEBKIT_DIR=C:\W\WebKit"
rem 6 parallel jobs suits 16 GB of memory. Lower it if the build runs out.
if not defined JOBS set "JOBS=6"

set "PF86=%ProgramFiles(x86)%"
set "PATH=C:\xampp\apache\bin;C:\xampp\perl\bin;%ProgramFiles%\CMake\bin;%ProgramFiles%\LLVM\bin;%ProgramFiles%\Python311;%ProgramFiles%\Python311\Scripts;C:\Ruby32-x64\bin;%PF86%\GnuWin32\bin;%PF86%\Microsoft Visual Studio\Installer;%PATH%"

set "MISSING="
for %%T in (git cmake ninja perl python ruby gperf clang-cl vswhere) do call :need %%T
if defined MISSING goto missing

set "VSPATH="
for /f "usebackq delims=" %%I in (`vswhere -latest -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VSPATH=%%I"
if not defined VSPATH goto novs

reg query "HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock" /v AllowDevelopmentWithoutDevLicense 2>nul | find "0x1" >nul
if errorlevel 1 goto nodev

for %%D in ("%WEBKIT_DIR%") do set "DRIVE=%%~dD"
if exist "%WEBKIT_DIR%\.git" goto cloned
powershell -NoProfile -Command "if ((Get-PSDrive '%DRIVE:~0,1%').Free -lt 100GB) { exit 1 }"
if errorlevel 1 goto nospace
echo Fetching WebKit (latest commit only; still a large download)...
git clone --depth 1 -c core.autocrlf=input -c core.longpaths=true https://github.com/WebKit/WebKit.git "%WEBKIT_DIR%"
if errorlevel 1 goto failed

:cloned
call "%VSPATH%\VC\Auxiliary\Build\vcvars64.bat"
if errorlevel 1 goto failed
set "CC=clang-cl"
set "CXX=clang-cl"
cd /d "%WEBKIT_DIR%"
if errorlevel 1 goto failed

git log -1 --format="Building WebKit commit %%H (%%cs)"
echo Started %DATE% %TIME%
perl Tools/Scripts/build-webkit --release --makeargs="-j%JOBS%" > "%WEBKIT_DIR%\..\build.log" 2>&1
if errorlevel 1 goto buildfailed
echo Finished %DATE% %TIME%
echo.
echo Done. Run: %WEBKIT_DIR%\WebKitBuild\Release\bin64\MiniBrowser.exe
pause
exit /b 0

:need
where %1 >nul 2>&1
if not errorlevel 1 exit /b 0
echo Not found: %1
set "MISSING=1"
exit /b 0

:missing
echo Run setup.cmd first. If a tool is installed but not found, add its folder to PATH.
goto failed
:novs
echo Visual Studio with "Desktop development with C++" was not found.
goto failed
:nodev
echo Turn on Developer Mode in Windows Settings, then run this again.
goto failed
:nospace
echo Less than 100 GB free on %DRIVE%. Free some space or set WEBKIT_DIR to another drive.
goto failed
:buildfailed
echo Build failed. Last lines of the log:
powershell -NoProfile -Command "Get-Content '%WEBKIT_DIR%\..\build.log' -Tail 40"
echo Full log: %WEBKIT_DIR%\..\build.log
:failed
pause
exit /b 1
