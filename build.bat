@echo off
setlocal
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
set "CARGO_TARGET_I686_PC_WINDOWS_GNU_LINKER=%~dp0zig-i686-cc.cmd"
pushd "%~dp0"
set "RUSTFLAGS=--remap-path-prefix=%USERPROFILE%\.cargo=/cargo --remap-path-prefix=%USERPROFILE%=~ --remap-path-prefix=%CD%=."
cargo build --release --target i686-pc-windows-gnu
if errorlevel 1 (
    popd
    exit /b 1
)
if not exist "dist" mkdir "dist"
copy /y "target\i686-pc-windows-gnu\release\chuni_picker.dll" "dist\ChuniPicker.dll" >nul
if errorlevel 1 (
    popd
    exit /b 1
)
if not "%~1"=="" (
    copy /y "dist\ChuniPicker.dll" "%~1" >nul
    if errorlevel 1 (
        popd
        exit /b 1
    )
    echo Built dist\ChuniPicker.dll and deployed to %~1
) else (
    echo Built dist\ChuniPicker.dll
)
popd
