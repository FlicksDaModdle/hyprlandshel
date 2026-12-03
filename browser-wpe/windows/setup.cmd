@echo off
rem Installs the tools for building WebKit on Windows. Run once, as administrator.
rem Package list from https://docs.webkit.org/Ports/WindowsPort.html

net session >nul 2>&1
if errorlevel 1 goto notadmin

winget install --scope=machine --id Git.Git Kitware.CMake Ninja-build.Ninja Python.Python.3.11 RubyInstallerTeam.Ruby.3.2 ApacheFriends.Xampp.8.2 LLVM.LLVM
winget install --id GnuWin32.Gperf

echo.
echo Check the output above for failed packages. Two steps are manual:
echo   1. Install the latest Visual Studio (Community is free) with the
echo      "Desktop development with C++" workload.
echo   2. Turn on Developer Mode in Windows Settings (search "developer").
echo Then run build.cmd in a normal (not administrator) window.
pause
exit /b 0

:notadmin
echo Right-click this file and choose "Run as administrator".
pause
exit /b 1
