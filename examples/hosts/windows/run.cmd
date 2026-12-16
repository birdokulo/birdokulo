@echo off
rem SPDX-License-Identifier: AGPL-3.0-or-later
rem Builds the Windows hosts with MSVC against the engine's DLL (cargo build --release -p birdokulo-map-ffi first) and
rem runs them: host.exe draws into an HWND (kind 5), composition.exe into an IDCompositionVisual (kind 10),
rem swapchainpanel.exe into a XAML SwapChainPanel in a XAML island (kind 9; C++/WinRT headers made by the Windows
rem SDK's cppwinrt.exe). Exit code 77 means DirectComposition or XAML is not available in this session and counts as
rem skipped. Without a GPU, wgpu takes the software adapter of Direct3D 12 (WARP).
rem   examples\hosts\windows\run.cmd <archive.bmap> <out dir> [hosts]
rem hosts: any of hwnd, composition, swapchainpanel, separated by spaces, in one argument (default: all three).
setlocal
set "ARCHIVE=%~f1"
set "OUT=%~f2"
set "HOSTS=%~3"
if not defined HOSTS set "HOSTS=hwnd composition swapchainpanel"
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
set STATUS=0
echo %HOSTS% | findstr /i /c:"hwnd" >nul && call :hwnd
echo %HOSTS% | findstr /i /c:"composition" >nul && call :composition
echo %HOSTS% | findstr /i /c:"swapchainpanel" >nul && call :swapchainpanel
exit /b %STATUS%

:hwnd
cl /nologo /std:c11 /W3 /O2 /D_CRT_SECURE_NO_WARNINGS %INC% /Fo"%OUT%\\" /Fe"%OUT%\host.exe" ^
  "%ROOT%\examples\hosts\windows\host.c" "%OUT%\common.obj" "%LIB_FFI%" user32.lib gdi32.lib || (set STATUS=1& exit /b)
echo == Windows, hwnd
"%OUT%\host.exe" --out "%OUT%\hwnd.ppm" "%ARCHIVE%"
if errorlevel 1 set STATUS=1
exit /b

:composition
cl /nologo /std:c++17 /EHsc /W3 /O2 /D_CRT_SECURE_NO_WARNINGS %INC% /Fo"%OUT%\\" /Fe"%OUT%\composition.exe" ^
  "%ROOT%\examples\hosts\windows\composition.cpp" "%OUT%\common.obj" "%LIB_FFI%" user32.lib dcomp.lib || (set STATUS=1& exit /b)
echo == Windows, composition visual
"%OUT%\composition.exe" --out "%OUT%\composition.ppm" "%ARCHIVE%"
call :skipped IDCompositionVisual DirectComposition
exit /b

:swapchainpanel
rem C++/WinRT projection headers from the installed SDK's metadata (cppwinrt.exe ships with the SDK). Not from
rem `-in sdk`: that reads only the UAP platform's contracts, and the XAML island's classes (WindowsXamlManager,
rem DesktopWindowXamlSource) are in Windows.UI.Xaml.Hosting.HostingContract, a desktop extension contract - the
rem first CI run failed with "'WindowsXamlManager': is not a member of 'winrt::Windows::UI::Xaml::Hosting'". The
rem SDK's UnionMetadata Windows.winmd holds every contract; where it is missing, `sdk+` (the SDK with its extension
rem SDKs). The marker file says which headers are there, so headers made by `-in sdk` are not reused.
set "UNION=%WindowsSdkDir%UnionMetadata\%WindowsSDKVersion%Windows.winmd"
if not exist "%OUT%\winrt\union.txt" (
  if exist "%UNION%" (
    cppwinrt -in "%UNION%" -out "%OUT%\winrt" || (set STATUS=1& exit /b)
  ) else (
    cppwinrt -in sdk+ -out "%OUT%\winrt" || (set STATUS=1& exit /b)
  )
  echo union>"%OUT%\winrt\union.txt"
)
cl /nologo /std:c++20 /permissive- /EHsc /W3 /O2 /D_CRT_SECURE_NO_WARNINGS %INC% /I "%OUT%\winrt" ^
  /Fo"%OUT%\\" /Fe"%OUT%\swapchainpanel.exe" "%ROOT%\examples\hosts\windows\swapchainpanel.cpp" "%OUT%\common.obj" ^
  "%LIB_FFI%" user32.lib windowsapp.lib ^
  /link /MANIFEST:EMBED /MANIFESTINPUT:"%ROOT%\examples\hosts\windows\swapchainpanel.manifest" || (set STATUS=1& exit /b)
echo == Windows, SwapChainPanel
"%OUT%\swapchainpanel.exe" --out "%OUT%\swapchainpanel.ppm" "%ARCHIVE%"
call :skipped SwapChainPanel XAML
exit /b

rem Exit code 77: skipped with a warning; 1 to 76 and above 77: failed.
:skipped
if errorlevel 78 (
  set STATUS=1
) else if errorlevel 77 (
  echo ::warning::%1 not run: %2 is not available in this session
) else if errorlevel 1 (
  set STATUS=1
)
exit /b
