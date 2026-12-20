# Windows x64 release. Run from the repository using PowerShell 7, Rust MSVC, CMake and NASM.
$ErrorActionPreference = 'Stop'
$target = Join-Path $PSScriptRoot 'target\viewer-msvc'
$overrides = @{
    CARGO_TARGET_DIR = $target
    CMAKE_TOOLCHAIN_FILE = (Join-Path $PSScriptRoot '.cargo\jpeg-speed.cmake')
    CMAKE_POLICY_VERSION_MINIMUM = '3.5'
    CARGO_PROFILE_RELEASE_LTO = 'thin'
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '4'
}
$original = @{}
Push-Location -LiteralPath $PSScriptRoot
try {
    foreach ($key in $overrides.Keys) {
        $original[$key] = [Environment]::GetEnvironmentVariable($key, 'Process')
        [Environment]::SetEnvironmentVariable($key, $overrides[$key], 'Process')
    }
    cargo build --locked --release --bin oculante
    if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
    Get-Item -LiteralPath (Join-Path $target 'release\oculante.exe')
} finally {
    foreach ($key in $original.Keys) {
        [Environment]::SetEnvironmentVariable($key, $original[$key], 'Process')
    }
    Pop-Location
}