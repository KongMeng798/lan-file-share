@echo off
setlocal
for %%I in ("%~dp0..") do set "PROJECT_ROOT=%%~fI"
cd /d "%PROJECT_ROOT%" || exit /b 1
set "WIX_BIN=%PROJECT_ROOT%\.local\extract\wix3141"
set "WORK=%PROJECT_ROOT%\.local\installer"
set "OUTPUT=%PROJECT_ROOT%\out"
if not exist "%WIX_BIN%\candle.exe" (
    >&2 echo WiX 3.14.1 binaries are required in .local\extract\wix3141.
    exit /b 1
)
if not exist "%WORK%\." mkdir "%WORK%" || exit /b 1
if not exist "%OUTPUT%\." mkdir "%OUTPUT%" || exit /b 1
set "CARGO_TARGET_DIR=%PROJECT_ROOT%\windows\target"

cargo build --locked --release --manifest-path windows\Cargo.toml || exit /b 1
"%WIX_BIN%\candle.exe" -nologo -arch x64 -wx "-dAppExecutable=%CARGO_TARGET_DIR%\release\lan-file-share.exe" "-dMcpExecutable=%CARGO_TARGET_DIR%\release\lan-file-share-mcp.exe" -out "%WORK%\LanFileShare.wixobj" windows\installer\LanFileShare.wxs || exit /b 1
rem ICE91 warns about a per-machine install. This package explicitly installs for the current user.
"%WIX_BIN%\light.exe" -nologo -wx -sice:ICE91 -pdbout "%WORK%\LanFileShare.wixpdb" -out "%OUTPUT%\LanFileShare-Windows-x64.msi" "%WORK%\LanFileShare.wixobj" || exit /b 1
exit /b 0
