@echo off
rem SPDX-License-Identifier: GPL-3.0-only
rem Pyrovision: build moonlight-qt's x64 Release with scripts\build-arch.bat on a VS 2022 *Build Tools* machine.
rem See build-arm64.cmd for why (vswhere without -products *). Run from the moonlight-qt source root.
setlocal
set VS_ROOT=C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools
set QT_X64=C:\build\Qt\6.11.1\msvc2022_64
set TOOLS=C:\build\tools
call "%VS_ROOT%\VC\Auxiliary\Build\vcvarsall.bat" x64 || exit /b 1
for /d %%d in ("%VS_ROOT%\VC\Redist\MSVC\14.*") do if exist "%%d\x64\Microsoft.VC143.CRT" set VC_REDIST_DLL_PATH=%%d\x64\Microsoft.VC143.CRT
set PATH=%QT_X64%\bin;%TOOLS%;%PATH%
if not defined CI_VERSION set CI_VERSION=6.2.0-daily.196
echo Qt %QT_X64%, redist %VC_REDIST_DLL_PATH%, CI_VERSION %CI_VERSION%
call scripts\build-arch.bat Release
