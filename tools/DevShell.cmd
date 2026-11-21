@echo off
setlocal
for %%I in ("%~dp0..") do set "PROJECT_ROOT=%%~fI"
set "TOOLS_DIR=%PROJECT_ROOT%\.local"
set "RUSTUP_HOME=%TOOLS_DIR%\rustup"
set "CARGO_HOME=%TOOLS_DIR%\cargo"
set "JAVA_HOME=%TOOLS_DIR%\jdk"
set "ANDROID_HOME=%TOOLS_DIR%\android-sdk"
if defined ANDROID_SDK_ROOT set "ANDROID_SDK_ROOT=%ANDROID_HOME%"
set "ANDROID_USER_HOME=%TOOLS_DIR%\android-user"
set "GRADLE_USER_HOME=%TOOLS_DIR%\gradle"
set "TEMP=%TOOLS_DIR%\tmp"
set "TMP=%TEMP%"
if not exist "%ANDROID_USER_HOME%\." mkdir "%ANDROID_USER_HOME%" || exit /b 1
if not exist "%TEMP%\." mkdir "%TEMP%" || exit /b 1
set "PATH=%CARGO_HOME%\bin;%JAVA_HOME%\bin;%ANDROID_HOME%\cmdline-tools\latest\bin;%ANDROID_HOME%\platform-tools;%PATH%"
set "LLVM_BIN=%TOOLS_DIR%\extract\llvm-mingw\llvm-mingw-20261117-ucrt-x86_64\bin"
if exist "%LLVM_BIN%\clang.exe" (
    set "PATH=%LLVM_BIN%;%PATH%"
    set "CC_x86_64_pc_windows_gnullvm=%LLVM_BIN%\clang.exe"
    set "AR_x86_64_pc_windows_gnullvm=%LLVM_BIN%\llvm-ar.exe"
)
cd /d "%PROJECT_ROOT%" || exit /b 1
powershell.exe -NoLogo -NoProfile
exit /b %ERRORLEVEL%
