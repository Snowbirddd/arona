<#
Builds the small-update assets (arona.exe.gz + signed latest.json) from target\release\arona.exe
and uploads them to a GitHub release. The updater reads latest.json from the newest release, so
publish this on the same release as AronaSetup.exe (or alone for an exe-only update).

  .\scripts\release-update.ps1 -Version 0.1.1 -Tag update-0.1.1            # build only
  .\scripts\release-update.ps1 -Version 0.1.1 -Tag update-0.1.1 -Publish    # build + gh release create

Bump `version` in the root Cargo.toml to the same number first: the app compares it with the
manifest. The private key lives outside the repo (see update_tool keygen).
#>
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Tag,
    [string]$Key = (Join-Path $env:USERPROFILE '.arona\update.key'),
    [string]$Repo = 'Snowbirddd/arona',
    [switch]$Publish
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$out = Join-Path $root 'dist\update'
$env:PATH = 'C:\Program Files\Microsoft Visual Studio\2022\Community\Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja;' + $env:PATH

Push-Location $root
try {
    cargo run -q --release -p arona_core --example update_tool -- build `
        --exe target\release\arona.exe --libcef .cef\libcef.dll --version $Version --key $Key `
        --asset-url "https://github.com/$Repo/releases/download/$Tag/arona.exe.gz" --out $out
    if ($LASTEXITCODE -ne 0) { throw 'update_tool failed' }
    if ($Publish) {
        & 'C:\Program Files\GitHub CLI\gh.exe' release create $Tag "$out\arona.exe.gz" "$out\latest.json" `
            --repo $Repo --title "Arona $Version (small update)" --notes "Exe-only update for Arona $Version." --latest
    } else {
        Write-Output "Built $out. Add -Publish to upload."
    }
} finally { Pop-Location }
