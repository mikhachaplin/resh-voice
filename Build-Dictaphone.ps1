# Сборка dictaphone.exe (GNU-тулчейн: на машине нет MSVC link.exe).
# Требования: rustup toolchain stable-x86_64-pc-windows-gnu + binutils в vendor/binutils (уже настроено).
$ErrorActionPreference = "Stop"
$sc = "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained"
$env:PATH = "$sc;D:\AI\Qwen4\vendor\binutils\mingw64\bin;$env:PATH"
Set-Location $PSScriptRoot
rustup run stable-x86_64-pc-windows-gnu cargo build --release
Copy-Item ffmpeg.exe target\release\ -Force -ErrorAction SilentlyContinue
Write-Host "Готово: target\release\dictaphone.exe"
