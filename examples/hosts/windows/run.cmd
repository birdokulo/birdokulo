@echo off
rem SPDX-License-Identifier: AGPL-3.0-or-later
rem Builds the Windows hosts with MSVC against the engine's DLL (cargo build --release -p birdokulo-map-ffi first) and
rem runs them: host.exe draws into an HWND (kind 5), composition.exe into an IDCompositionVisual (kind 10; exit code
rem 77 means DirectComposition is not available in this session and counts as skipped). Without a GPU, wgpu takes
rem the software adapter of Direct3D 12 (WARP).
rem   examples\hosts\windows\run.cmd <archive.bmap> <out dir>
setlocal
set "ARCHIVE=%~f1"
set "OUT=%~f2"
set "ROOT=%~dp0..\..\.."
if not exist "%OUT%" mkdir "%OUT%"

for /f "usebackq tokens=*" %%i in (`"%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VS=%%i"
if not defined VS (
  echo no Visual Studio with the C++ tools
  exit /b 1
)
call "%VS%\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1

set "INC=/I "%ROOT%\crates\birdokulo-map-ffi\include" /I "%ROOT%\examples\hosts\common""
set "LIB_FFI=%ROOT%\target\release\birdokulo_map_ffi.dll.lib"
copy /y "%ROOT%\target\release\birdokulo_map_ffi.dll" "%OUT%\" >nul || exit /b 1

rem The shared part once (both host.c files would make host.obj).
cl /nologo /std:c11 /W3 /O2 /D_CRT_SECURE_NO_WARNINGS %INC% /c /Fo"%OUT%\common.obj" "%ROOT%\examples\hosts\common\host.c" || exit /b 1
cl /nologo /std:c11 /W3 /O2 /D_CRT_SECURE_NO_WARNINGS %INC% /Fo"%OUT%\\" /Fe"%OUT%\host.exe" ^
  "%ROOT%\examples\hosts\windows\host.c" "%OUT%\common.obj" "%LIB_FFI%" user32.lib gdi32.lib || exit /b 1
cl /nologo /std:c++17 /EHsc /W3 /O2 /D_CRT_SECURE_NO_WARNINGS %INC% /Fo"%OUT%\\" /Fe"%OUT%\composition.exe" ^
  "%ROOT%\examples\hosts\windows\composition.cpp" "%OUT%\common.obj" "%LIB_FFI%" user32.lib dcomp.lib || exit /b 1

set STATUS=0
echo == Windows, hwnd
"%OUT%\host.exe" --out "%OUT%\hwnd.ppm" "%ARCHIVE%"
if errorlevel 1 set STATUS=1
echo == Windows, composition visual
"%OUT%\composition.exe" --out "%OUT%\composition.ppm" "%ARCHIVE%"
if errorlevel 78 (
  set STATUS=1
) else if errorlevel 77 (
  echo ::warning::IDCompositionVisual not run: DirectComposition is not available in this session
) else if errorlevel 1 (
  set STATUS=1
)
exit /b %STATUS%
