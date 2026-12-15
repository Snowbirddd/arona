param(
    [string]$RepoRoot = (Split-Path -Parent $PSScriptRoot),
    [switch]$IncludeWebGpu,
    [string]$CertThumbprint = $env:ARONA_SIGN_THUMBPRINT,
    [string]$TimestampServer = 'http://timestamp.digicert.com'
)

$ErrorActionPreference = 'Stop'

$ReleaseDir = Join-Path $RepoRoot 'target\release'
$ReleaseExe = Join-Path $ReleaseDir 'arona.exe'
$CefSdkDir = if ($env:CEF_PATH -and (Test-Path $env:CEF_PATH)) { $env:CEF_PATH } else { Join-Path $RepoRoot '.cef' }
$IcoFile = Join-Path $RepoRoot 'crates\arona_app\assets\arona.ico'
$RcFile = Join-Path $RepoRoot 'crates\arona_app\assets\arona.rc'
$AssetsDir = Join-Path $RepoRoot 'crates\arona_app\assets'
$InstallPs1 = Join-Path $RepoRoot 'installer\install.ps1'
$UninstallPs1 = Join-Path $RepoRoot 'installer\uninstall.ps1'
$StubRs = Join-Path $RepoRoot 'installer\setup_stub.rs'
$RuntimeManifest = Join-Path $RepoRoot 'installer\cef-runtime-files.txt'
$WebGpuManifest = Join-Path $RepoRoot 'installer\cef-webgpu-files.txt'
$LocalesManifest = Join-Path $RepoRoot 'installer\cef-locales.txt'
$DistDir = Join-Path $RepoRoot 'dist'
$OutExe = Join-Path $DistDir 'AronaSetup.exe'

function Read-ManifestList([string]$Path) {
    @(Get-Content -LiteralPath $Path | ForEach-Object { $_.Trim() } | Where-Object { $_ -and -not $_.StartsWith('#') })
}

foreach ($f in @($ReleaseExe, $IcoFile, $RcFile, $InstallPs1, $UninstallPs1, $StubRs, $RuntimeManifest, $WebGpuManifest, $LocalesManifest)) {
    if (-not (Test-Path $f)) {
        throw "Required installer input missing: $f"
    }
}

$CefRuntimeFiles = @(Read-ManifestList $RuntimeManifest)
if ($IncludeWebGpu) {
    $CefRuntimeFiles += @(Read-ManifestList $WebGpuManifest)
}
$CefLocales = @(Read-ManifestList $LocalesManifest)

# Refuse to ship a binary that still names this machine's user folder (build paths in panic
# messages and debug info). scripts\build-release.ps1 builds with those paths remapped.
function Assert-NoUserPath([string]$Path) {
    $text = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($Path))
    if ($text.IndexOf($env:USERPROFILE, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
        throw "$Path contains the path $env:USERPROFILE. Build it with scripts\build-release.ps1."
    }
}
Assert-NoUserPath $ReleaseExe

New-Item -ItemType Directory -Path $DistDir -Force | Out-Null

$StageDir = Join-Path $env:TEMP ("arona-setup-build-" + [guid]::NewGuid().ToString('N'))
$PayloadDir = Join-Path $StageDir 'payload'
$ZipPath = Join-Path $StageDir 'payload.zip'
$ResPath = Join-Path $StageDir 'arona.res'
New-Item -ItemType Directory -Path $PayloadDir -Force | Out-Null

try {
    $StagedExe = Join-Path $PayloadDir 'arona.exe'
    Copy-Item $ReleaseExe $StagedExe -Force
    if ($CertThumbprint) {
        $signtool = Get-Command signtool.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source
        if (-not $signtool) {
            $signtool = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
                Sort-Object FullName -Descending |
                Select-Object -First 1 -ExpandProperty Source
        }
        if (-not $signtool) {
            throw "signtool.exe not found, cannot sign with CertThumbprint=$CertThumbprint"
        }
        & $signtool sign /sha1 $CertThumbprint /fd SHA256 /tr $TimestampServer /td SHA256 $StagedExe
        if ($LASTEXITCODE -ne 0) {
            throw "signtool.exe failed on $StagedExe (exit $LASTEXITCODE)"
        }
    }
    Copy-Item $IcoFile (Join-Path $PayloadDir 'arona.ico') -Force
    Copy-Item $InstallPs1 (Join-Path $PayloadDir 'install.ps1') -Force
    Copy-Item $UninstallPs1 (Join-Path $PayloadDir 'uninstall.ps1') -Force
    Copy-Item $RuntimeManifest (Join-Path $PayloadDir 'cef-runtime-files.txt') -Force
    Copy-Item $WebGpuManifest (Join-Path $PayloadDir 'cef-webgpu-files.txt') -Force
    Copy-Item $LocalesManifest (Join-Path $PayloadDir 'cef-locales.txt') -Force
    # First-time setup page + background video
    $SetupSrc = Join-Path $AssetsDir 'setup'
    if (-not (Test-Path (Join-Path $SetupSrc 'index.html'))) {
        throw "Required installer input missing: $SetupSrc\index.html"
    }
    Copy-Item $SetupSrc (Join-Path $PayloadDir 'setup') -Recurse -Force

    foreach ($name in $CefRuntimeFiles) {
        $src = Join-Path $ReleaseDir $name
        if (-not (Test-Path $src)) {
            $src = Join-Path $CefSdkDir $name
        }
        if (-not (Test-Path $src)) {
            throw "Required CEF runtime file missing: $name"
        }
        Copy-Item $src (Join-Path $PayloadDir $name) -Force
    }

    if ($CefLocales.Count -gt 0) {
        $PayloadLocalesDir = Join-Path $PayloadDir 'locales'
        New-Item -ItemType Directory -Path $PayloadLocalesDir -Force | Out-Null
        foreach ($locale in $CefLocales) {
            $localeSrc = Join-Path (Join-Path $ReleaseDir 'locales') $locale
            if (-not (Test-Path -LiteralPath $localeSrc) -or ((Get-Item -LiteralPath $localeSrc).Length -le 0)) {
                $localeSrc = Join-Path (Join-Path $CefSdkDir 'locales') $locale
            }
            if (-not (Test-Path -LiteralPath $localeSrc)) {
                throw "Required CEF locale file missing: locales\$locale"
            }
            if ((Get-Item -LiteralPath $localeSrc).Length -le 0) {
                throw "Required CEF locale file is empty (0 bytes): locales\$locale"
            }
            Copy-Item -LiteralPath $localeSrc -Destination (Join-Path $PayloadLocalesDir $locale) -Force
        }
    }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::CreateFromDirectory(
        $PayloadDir,
        $ZipPath,
        [System.IO.Compression.CompressionLevel]::Optimal,
        $false
    )

    $rcExe = Get-Command rc.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source
    if (-not $rcExe) {
        $rcExe = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin\*\x64\rc.exe" -ErrorAction SilentlyContinue |
            Sort-Object FullName -Descending |
            Select-Object -First 1 -ExpandProperty FullName
    }

    # Keep build-machine paths (user name) out of the stub: remap the repo path, drop the .pdb path.
    $rustcArgs = @('--edition=2021', '-O', '-C', 'strip=symbols', '-C', 'link-arg=/PDBALTPATH:%_PDB%',
        "--remap-path-prefix=$RepoRoot=arona", '-o', $OutExe)
    if ($rcExe) {
        Push-Location $AssetsDir
        try {
            & $rcExe /nologo /fo $ResPath 'arona.rc'
            if ($LASTEXITCODE -eq 0 -and (Test-Path $ResPath)) {
                $rustcArgs += @('-C', "link-arg=$ResPath")
            }
        } finally {
            Pop-Location
        }
    }
    $rustcArgs += $StubRs

    & rustc @rustcArgs
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $OutExe)) {
        throw "rustc failed to build AronaSetup.exe (exit $LASTEXITCODE)"
    }
    Assert-NoUserPath $OutExe

    # Append payload.zip + [sha256 32 bytes] + [u64 LE length] + "ARONASF2" footer to AronaSetup.exe
    $zipLen = [uint64](Get-Item $ZipPath).Length
    $hashHex = (Get-FileHash -Algorithm SHA256 -LiteralPath $ZipPath).Hash
    $hashBytes = [byte[]]::new(32)
    for ($i = 0; $i -lt 32; $i++) { $hashBytes[$i] = [Convert]::ToByte($hashHex.Substring($i * 2, 2), 16) }
    $outStream = [System.IO.File]::Open($OutExe, [System.IO.FileMode]::Append, [System.IO.FileAccess]::Write)
    try {
        $zipStream = [System.IO.File]::OpenRead($ZipPath)
        try {
            $zipStream.CopyTo($outStream)
        } finally {
            $zipStream.Dispose()
        }
        $lenBytes = [System.BitConverter]::GetBytes($zipLen)
        $magicBytes = [System.Text.Encoding]::ASCII.GetBytes('ARONASF2')
        $outStream.Write($hashBytes, 0, $hashBytes.Length)
        $outStream.Write($lenBytes, 0, $lenBytes.Length)
        $outStream.Write($magicBytes, 0, $magicBytes.Length)
        $outStream.Flush()
    } finally {
        $outStream.Dispose()
    }

    $sizeMb = [Math]::Round((Get-Item $OutExe).Length / 1MB, 2)
    Write-Output "BUILT_INSTALLER=$OutExe (${sizeMb} MB)"
} finally {
    Remove-Item $StageDir -Recurse -Force -ErrorAction SilentlyContinue
}
