$ErrorActionPreference = "Stop"

$SdkRoot = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { Join-Path $env:LOCALAPPDATA "Android\Sdk" }
$NdkDir = Get-ChildItem (Join-Path $SdkRoot "ndk") | Sort-Object Name -Descending | Select-Object -First 1
if (-not $NdkDir) {
    throw "Android NDK not found under $SdkRoot\ndk"
}

$ClangExe = Join-Path $NdkDir.FullName "toolchains\llvm\prebuilt\windows-x86_64\bin\clang.exe"
if (-not (Test-Path $ClangExe)) {
    throw "NDK clang.exe not found at $ClangExe"
}

Write-Host "Using NDK: $($NdkDir.FullName)" -ForegroundColor Cyan
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = $ClangExe
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS = "-C link-arg=--target=aarch64-linux-android26"

Push-Location (Join-Path $PSScriptRoot "..\rust")
try {
    cargo build --target aarch64-linux-android --release
    if ($LASTEXITCODE -ne 0) { throw "Cargo build failed" }
} finally {
    Pop-Location
}

$OutDir = Join-Path $PSScriptRoot "..\android\app\src\main\jniLibs\arm64-v8a"
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
Copy-Item (Join-Path $PSScriptRoot "..\rust\target\aarch64-linux-android\release\libautoframe_core.so") `
          (Join-Path $OutDir "libautoframe_core.so") -Force

Write-Host "Built and copied libautoframe_core.so -> $OutDir" -ForegroundColor Green
