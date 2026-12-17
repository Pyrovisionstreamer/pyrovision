@echo off
rem SPDX-License-Identifier: GPL-3.0-only
rem Pyrovision: build moonlight-qt's ARM64 Release with scripts\build-arch.bat on a VS 2022 *Build Tools* machine.
rem build-arch.bat finds VS with `vswhere -latest` (no `-products *`), which never matches Build Tools, so this sets
rem up the x64->ARM64 cross environment first and presets VC_REDIST_DLL_PATH; build-arch.bat keeps both.
rem Edit the three paths below for your machine. Run from the moonlight-qt source root.
setlocal
set VS_ROOT=C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools
set QT_ARM64=C:\build\Qt\6.11.1\msvc2022_arm64
set TOOLS=C:\build\tools
call "%VS_ROOT%\VC\Auxiliary\Build\vcvarsall.bat" x64_arm64 || exit /b 1
for /d %%d in ("%VS_ROOT%\VC\Redist\MSVC\14.*") do if exist "%%d\arm64\Microsoft.VC143.CRT" set VC_REDIST_DLL_PATH=%%d\arm64\Microsoft.VC143.CRT
set PATH=%QT_ARM64%\bin;%TOOLS%;%PATH%
if not defined CI_VERSION set CI_VERSION=6.2.0-daily.196
echo Qt %QT_ARM64%, redist %VC_REDIST_DLL_PATH%, CI_VERSION %CI_VERSION%
call scripts\build-arch.bat Release
