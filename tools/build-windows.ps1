# The core for the Windows app: balloon_core.dll and its C# bindings, into windows\build.
#
#   tools\build-windows.ps1            optimised, as for a release
#   tools\build-windows.ps1 -Debug     quicker, for working on the app
#
# Needs Rust (https://rustup.rs), the Visual Studio build tools (C++ and the Windows SDK) and
# uniffi-bindgen-cs, the C# binding generator, in the version that fits the core's UniFFI:
#   cargo install uniffi-bindgen-cs --git https://github.com/NordSecurity/uniffi-bindgen-cs --tag v0.12.1+v0.32.2
param([switch]$Debug)
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$out = Join-Path $root "windows\build"
foreach ($tool in "cargo", "uniffi-bindgen-cs") {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
        throw "$tool is missing: see the top of this script"
    }
}

Push-Location (Join-Path $root "core")
try {
    $profile = if ($Debug) { "debug" } else { "release" }
    $flags = if ($Debug) { @() } else { @("--release") }
    Write-Host "== core ($profile)"
    # rustc's incremental mode has hit internal compiler errors on Windows
    $env:CARGO_INCREMENTAL = "0"
    cargo build --lib @flags
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path (Get-Location) "target" }
    $dll = Join-Path $target "$profile\balloon_core.dll"

    New-Item -ItemType Directory -Force $out | Out-Null
    Copy-Item $dll $out -Force
    Write-Host "== C# bindings"
    # the bindings come from the metadata in the library itself
    uniffi-bindgen-cs --library $dll --out-dir $out
    if ($LASTEXITCODE -ne 0) { throw "uniffi-bindgen-cs failed" }
} finally {
    Pop-Location
}
Write-Host "== done: $out"
