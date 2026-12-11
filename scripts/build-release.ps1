<#
Release build without this machine's paths in the binaries, then the installer.

  .\scripts\build-release.ps1

Plain `cargo build --release` embeds full source paths (C:\Users\<name>\.cargo\..., the repo
folder) in panic messages and the .pdb reference. This remaps them and drops the .pdb path.
It uses its own target folder so it does not invalidate the normal build cache.
#>
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE '.rustup' }
$env:PATH = 'C:\Program Files\Microsoft Visual Studio\2022\Community\Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja;' + $env:PATH
# rustc applies the last matching prefix, so the broad home-folder mapping goes first.
$env:RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=home --remap-path-prefix=$cargoHome=cargo " +
    "--remap-path-prefix=$rustupHome=rustup --remap-path-prefix=$root=arona -C link-arg=/PDBALTPATH:%_PDB%"
$target = Join-Path $root 'target\clean'
$env:CARGO_TARGET_DIR = $target

Push-Location $root
try {
    cargo build --release --bin arona
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
    New-Item -ItemType Directory -Force (Join-Path $root 'target\release') | Out-Null
    Copy-Item (Join-Path $target 'release\arona.exe') (Join-Path $root 'target\release\arona.exe') -Force
    & (Join-Path $root 'installer\build-installer.ps1') -RepoRoot $root
    if ($LASTEXITCODE -and $LASTEXITCODE -ne 0) { throw "installer build failed ($LASTEXITCODE)" }
} finally {
    Pop-Location
    Remove-Item Env:RUSTFLAGS, Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
}
