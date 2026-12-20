<#
Offload fast local builds to the Linux cross-compile server (cargo-xwin, --profile fast).

  .\scripts\build-remote.ps1              # sync, build on server, copy arona.exe to target\fast\
  .\scripts\build-remote.ps1 -Install     # also stop Arona, install locally, and restart
  .\scripts\build-remote.ps1 -Clean       # wipe remote target/ first for a full scratch build
#>
param(
    [string]$RemoteHost = 'root@10.0.0.20',
    [string]$RemoteDir = '/root/arona-build',
    [int]$Jobs = 6,
    [switch]$Clean,
    [switch]$Install,
    [switch]$IncludeWebGpu
)

$ErrorActionPreference = 'Stop'
$sw = [System.Diagnostics.Stopwatch]::StartNew()
$root = Split-Path $PSScriptRoot -Parent

Push-Location $root
try {
    $tmpTar = Join-Path $env:TEMP 'arona-remote-sync.tar.gz'
    $tmpList = Join-Path $env:TEMP 'arona-remote-files.txt'
    if (Test-Path $tmpTar) { Remove-Item $tmpTar -Force }

    git ls-files -co --exclude-standard | Where-Object { Test-Path $_ } | Set-Content -Encoding ascii $tmpList
    tar -czf $tmpTar -T $tmpList
    if ($LASTEXITCODE -ne 0) { throw "tar failed ($LASTEXITCODE)" }

    scp -q $tmpTar "${RemoteHost}:/tmp/arona-remote-sync.tar.gz"
    if ($LASTEXITCODE -ne 0) { throw "scp upload failed ($LASTEXITCODE)" }
    Remove-Item $tmpTar, $tmpList -Force -ErrorAction SilentlyContinue

    $cleanCmd = if ($Clean) { "rm -rf `"$RemoteDir/target`"" } else { ':' }
    $remoteScript = @"
set -e
mkdir -p "$RemoteDir"
rm -rf "$RemoteDir/crates"
$cleanCmd
tar -xzf /tmp/arona-remote-sync.tar.gz -C "$RemoteDir"
rm -f /tmp/arona-remote-sync.tar.gz
export PATH="/usr/local/bin:/root/.cargo/bin:`$PATH"
export GPUI_SHADERS_DIR="$RemoteDir/.gpui-shaders"
export ARONA_BUILD_VERSION="dev"
cd "$RemoteDir"
if command -v rtk >/dev/null 2>&1; then
    rtk err cargo xwin build --profile fast --target x86_64-pc-windows-msvc --bin arona -j $Jobs
    echo
else
    cargo xwin build --profile fast --target x86_64-pc-windows-msvc --bin arona -j $Jobs
fi
"@
    $remoteScript | ssh $RemoteHost "tr -d '\r' | bash -s"
    if ($LASTEXITCODE -ne 0) { throw "remote cargo xwin build failed ($LASTEXITCODE)" }

    $outDir = Join-Path $root 'target\fast'
    New-Item -ItemType Directory -Force $outDir | Out-Null
    $localExe = Join-Path $outDir 'arona.exe'
    scp -q "${RemoteHost}:$RemoteDir/target/x86_64-pc-windows-msvc/fast/arona.exe" $localExe
    if ($LASTEXITCODE -ne 0) { throw "scp download failed ($LASTEXITCODE)" }

    if ($Install) {
        if (Get-Process -Name arona -ErrorAction SilentlyContinue) {
            cmd /c "taskkill /F /IM arona.exe /T >nul 2>&1"
        }
        for ($i = 0; $i -lt 20; $i++) {
            if (-not (Get-Process -Name arona -ErrorAction SilentlyContinue)) { break }
            Start-Sleep -Milliseconds 250
        }
        $destDir = Join-Path $env:LOCALAPPDATA 'Programs\Arona'
        New-Item -ItemType Directory -Force $destDir | Out-Null
        $dest = Join-Path $destDir 'arona.exe'
        Copy-Item -Force $localExe $dest

        # Keep local install slimmed in sync with installer manifests.
        $webgpuList = Join-Path $root 'installer\cef-webgpu-files.txt'
        if (-not $IncludeWebGpu -and (Test-Path -LiteralPath $webgpuList)) {
            Get-Content -LiteralPath $webgpuList | ForEach-Object { $_.Trim() } | Where-Object { $_ -and -not $_.StartsWith('#') } | ForEach-Object {
                $p = Join-Path $destDir $_
                if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Force -ErrorAction SilentlyContinue }
            }
        }
        $localesList = Join-Path $root 'installer\cef-locales.txt'
        $localesDir = Join-Path $destDir 'locales'
        if ((Test-Path -LiteralPath $localesList) -and (Test-Path -LiteralPath $localesDir)) {
            $allowedLocales = @(Get-Content -LiteralPath $localesList | ForEach-Object { $_.Trim() } | Where-Object { $_ -and -not $_.StartsWith('#') })
            Get-ChildItem -LiteralPath $localesDir -File | Where-Object { $allowedLocales -notcontains $_.Name } | Remove-Item -Force -ErrorAction SilentlyContinue
        }

        Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{ CommandLine = "`"$dest`"" } | Out-Null
        Start-Sleep -Milliseconds 600
        Write-Host "Installed and restarted: $dest"
    }

    $sw.Stop()
    $sizeMB = [math]::Round((Get-Item $localExe).Length / 1MB, 2)
    Write-Host ("REMOTE_BUILD_OK={0} ({1} MB) in {2:n1}s" -f $localExe, $sizeMB, $sw.Elapsed.TotalSeconds)
} finally {
    Pop-Location
}
