<#
Reproducible custom slim Chromium/CEF 150.x build + verification script for Arona.

Consumes:
  - installer/cef-slim.gn          (GN args for stripped Chromium/CEF build)
  - installer/cef-runtime-files.txt
  - installer/cef-webgpu-files.txt
  - installer/cef-locales.txt

Outputs:
  - Staged slim CEF SDK/runtime directory (default: .cef-slim)
  - cef-slim-manifest.json with lowercase `runtime_sha256` matching arona_core::updater's
    `latest.json` contract (`Manifest::runtime_sha256`, compared verbatim against
    `sha256_file_hex("libcef.dll")`).

Examples:
  .\scripts\build-cef-slim.ps1 -DryRun
  .\scripts\build-cef-slim.ps1 -CefSourceRoot D:\cef-build
  .\scripts\build-cef-slim.ps1 -VerifyOnly -OutputDir .cef
#>
param(
    [string]$RepoRoot = (Split-Path -Parent $PSScriptRoot),
    [string]$CefSourceRoot = $(if ($env:CEF_BUILD_ROOT) { $env:CEF_BUILD_ROOT } else { Join-Path (Split-Path -Parent $PSScriptRoot) '.cef-src' }),
    [string]$CefBranch = '7871',
    [string]$CefCheckout = 'abc1ece',
    [string]$GnConfigPath = (Join-Path (Split-Path -Parent $PSScriptRoot) 'installer\cef-slim.gn'),
    [string]$OutputDir = (Join-Path (Split-Path -Parent $PSScriptRoot) '.cef-slim'),
    [switch]$IncludeWebGpu,
    [switch]$StageIntoDotCef,
    [switch]$VerifyOnly,
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'

$RuntimeManifest = Join-Path $RepoRoot 'installer\cef-runtime-files.txt'
$WebGpuManifest = Join-Path $RepoRoot 'installer\cef-webgpu-files.txt'
$LocalesManifest = Join-Path $RepoRoot 'installer\cef-locales.txt'

foreach ($required in @($GnConfigPath, $RuntimeManifest, $WebGpuManifest, $LocalesManifest)) {
    if (-not (Test-Path -LiteralPath $required)) {
        throw "Required file missing: $required"
    }
}

function Read-ManifestList([string]$Path) {
    @(Get-Content -LiteralPath $Path | ForEach-Object { $_.Trim() } | Where-Object { $_ -and -not $_.StartsWith('#') })
}

function Read-GnArgs([string]$Path) {
    @(Get-Content -LiteralPath $Path | ForEach-Object {
        $line = $_ -replace '#.*$', ''
        $line.Trim()
    } | Where-Object { $_ })
}

function Get-LowerSha256([string]$Path) {
    (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
}

function Assert-SlimCefRuntime {
    param(
        [Parameter(Mandatory)][string]$StageDir,
        [Parameter(Mandatory)][string[]]$CoreFiles,
        [Parameter(Mandatory)][string[]]$WebGpuFiles,
        [Parameter(Mandatory)][string[]]$AllowedLocales,
        [switch]$ExpectWebGpu
    )

    if (-not (Test-Path -LiteralPath $StageDir)) {
        throw "Staged CEF directory does not exist: $StageDir"
    }

    $totalBytes = [int64]0
    foreach ($file in $CoreFiles) {
        $p = Join-Path $StageDir $file
        if (-not (Test-Path -LiteralPath $p)) {
            throw "Missing required core CEF runtime file: $p"
        }
        $len = (Get-Item -LiteralPath $p).Length
        if ($len -le 0) {
            throw "Core CEF runtime file is empty: $p"
        }
        $totalBytes += $len
    }

    foreach ($file in $WebGpuFiles) {
        $p = Join-Path $StageDir $file
        if ($ExpectWebGpu) {
            if (-not (Test-Path -LiteralPath $p)) {
                throw "Expected WebGPU file missing (-IncludeWebGpu): $p"
            }
            $totalBytes += (Get-Item -LiteralPath $p).Length
        } elseif (Test-Path -LiteralPath $p) {
            throw "Unexpected WebGPU file present in slim runtime (exclude unless -IncludeWebGpu): $p"
        }
    }

    $localesDir = Join-Path $StageDir 'locales'
    if ($AllowedLocales.Count -gt 0) {
        if (-not (Test-Path -LiteralPath $localesDir)) {
            throw "Missing locales directory: $localesDir"
        }
        foreach ($loc in $AllowedLocales) {
            $lp = Join-Path $localesDir $loc
            if (-not (Test-Path -LiteralPath $lp)) {
                throw "Missing required locale pack: $lp"
            }
            $len = (Get-Item -LiteralPath $lp).Length
            if ($len -le 0) {
                throw "Locale pack is zero-byte: $lp"
            }
            $totalBytes += $len
        }
        Get-ChildItem -LiteralPath $localesDir -File | ForEach-Object {
            if ($AllowedLocales -notcontains $_.Name) {
                throw "Unlisted extra locale pack found in slim runtime: $($_.FullName)"
            }
        }
    }

    $libcefPath = Join-Path $StageDir 'libcef.dll'
    $runtimeSha256 = Get-LowerSha256 $libcefPath
    if ($runtimeSha256 -notmatch '^[0-9a-f]{64}$') {
        throw "Invalid runtime_sha256 format: $runtimeSha256"
    }

    return [pscustomobject]@{
        StageDir       = $StageDir
        RuntimeSha256  = $runtimeSha256
        TotalBytes     = $totalBytes
        TotalMb        = [Math]::Round($totalBytes / 1MB, 2)
    }
}

$CoreFiles = Read-ManifestList $RuntimeManifest
$WebGpuFiles = Read-ManifestList $WebGpuManifest
$AllowedLocales = Read-ManifestList $LocalesManifest
$GnArgs = Read-GnArgs $GnConfigPath
$GnDefinesString = ($GnArgs | ForEach-Object { $_ -replace '\s*=\s*', '=' }) -join ' '

if ($DryRun) {
    Write-Output "DRY_RUN=1"
    Write-Output "GN_CONFIG=$GnConfigPath"
    Write-Output "CEF_SOURCE_ROOT=$CefSourceRoot"
    Write-Output "CEF_BRANCH=$CefBranch"
    Write-Output "CEF_CHECKOUT=$CefCheckout"
    Write-Output "OUTPUT_DIR=$OutputDir"
    Write-Output "GN_DEFINES=$GnDefinesString"
    Write-Output "CORE_FILES=$($CoreFiles -join ',')"
    Write-Output "LOCALES=$($AllowedLocales -join ',')"
    Write-Output "INCLUDE_WEBGPU=$([bool]$IncludeWebGpu)"
    Write-Output "BUILD_STEPS:"
    Write-Output "  1. python3 automate-git.py --download-dir=`"$CefSourceRoot`" --branch=$CefBranch --checkout=$CefCheckout --x64-build --no-debug-build --minimal-distrib --no-distrib-archive --force-config"
    Write-Output "     (with GN_DEFINES=`"$GnDefinesString`" and GYP_MSVS_VERSION=2022)"
    Write-Output "  2. Stage Release + Resources + selected manifests ($($CoreFiles.Count) core, $($AllowedLocales.Count) locale(s)) into `"$OutputDir`""
    Write-Output "  3. Verify runtime and emit runtime_sha256 (lowercase hex matching arona_core::updater::Manifest.runtime_sha256)"
    return
}

if (-not $VerifyOnly) {
    $pythonCmd = Get-Command python3 -ErrorAction SilentlyContinue
    if (-not $pythonCmd) {
        $pythonCmd = Get-Command python -ErrorAction SilentlyContinue
    }
    if (-not $pythonCmd) {
        throw "python3/python not found in PATH; install depot_tools and Python 3 to build CEF."
    }

    $automateScript = Join-Path $CefSourceRoot 'automate-git.py'
    if (-not (Test-Path -LiteralPath $automateScript)) {
        throw "automate-git.py not found at $automateScript. Pass -CefSourceRoot <dir> containing CEF automate-git.py (or run -VerifyOnly on an already-staged directory)."
    }

    $prevGnDefines = $env:GN_DEFINES
    $prevCefUseGn = $env:CEF_USE_GN
    $env:GN_DEFINES = $GnDefinesString
    $env:CEF_USE_GN = '1'
    try {
        & $pythonCmd.Source $automateScript `
            "--download-dir=$CefSourceRoot" `
            "--branch=$CefBranch" `
            "--checkout=$CefCheckout" `
            '--x64-build' `
            '--no-debug-build' `
            '--minimal-distrib' `
            '--no-distrib-archive' `
            '--force-config'
        if ($LASTEXITCODE -ne 0) {
            throw "CEF automate-git.py build failed with exit code $LASTEXITCODE"
        }
    } finally {
        $env:GN_DEFINES = $prevGnDefines
        $env:CEF_USE_GN = $prevCefUseGn
    }

    $distribBase = Join-Path $CefSourceRoot 'chromium\src\cef\binary_distrib'
    $distribDir = Get-ChildItem -LiteralPath $distribBase -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -like '*_windows64_minimal' } |
        Sort-Object LastWriteTime -Descending |
        Select-Object -First 1
    if (-not $distribDir) {
        throw "Could not locate *_windows64_minimal under $distribBase"
    }

    if (Test-Path -LiteralPath $OutputDir) {
        Remove-Item -LiteralPath $OutputDir -Recurse -Force
    }
    New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null

    # Copy SDK headers/wrappers/CMake files required by cef-dll-sys
    foreach ($sdkDir in @('include', 'libcef_dll', 'cmake')) {
        $srcSdkDir = Join-Path $distribDir.FullName $sdkDir
        if (Test-Path -LiteralPath $srcSdkDir) {
            Copy-Item -LiteralPath $srcSdkDir -Destination (Join-Path $OutputDir $sdkDir) -Recurse -Force
        }
    }
    foreach ($sdkFile in @('CMakeLists.txt', 'archive.json')) {
        $srcSdkFile = Join-Path $distribDir.FullName $sdkFile
        if (Test-Path -LiteralPath $srcSdkFile) {
            Copy-Item -LiteralPath $srcSdkFile -Destination (Join-Path $OutputDir $sdkFile) -Force
        }
    }

    $releaseSrc = Join-Path $distribDir.FullName 'Release'
    $resourcesSrc = Join-Path $distribDir.FullName 'Resources'
    $libSrc = Join-Path $releaseSrc 'libcef.lib'
    if (Test-Path -LiteralPath $libSrc) {
        Copy-Item -LiteralPath $libSrc -Destination (Join-Path $OutputDir 'libcef.lib') -Force
    }

    $filesToStage = @($CoreFiles)
    if ($IncludeWebGpu) {
        $filesToStage += @($WebGpuFiles)
    }
    foreach ($file in $filesToStage) {
        $candidate = Join-Path $releaseSrc $file
        if (-not (Test-Path -LiteralPath $candidate)) {
            $candidate = Join-Path $resourcesSrc $file
        }
        if (-not (Test-Path -LiteralPath $candidate)) {
            throw "Built CEF distribution is missing $file (checked Release/ and Resources/)"
        }
        Copy-Item -LiteralPath $candidate -Destination (Join-Path $OutputDir $file) -Force
    }

    $localesOut = Join-Path $OutputDir 'locales'
    New-Item -ItemType Directory -Path $localesOut -Force | Out-Null
    $localesSrc = Join-Path $resourcesSrc 'locales'
    foreach ($locale in $AllowedLocales) {
        $srcLoc = Join-Path $localesSrc $locale
        if (-not (Test-Path -LiteralPath $srcLoc)) {
            throw "Built CEF distribution is missing locale $locale in $localesSrc"
        }
        if ((Get-Item -LiteralPath $srcLoc).Length -le 0) {
            throw "Built CEF locale is zero-byte: $srcLoc"
        }
        Copy-Item -LiteralPath $srcLoc -Destination (Join-Path $localesOut $locale) -Force
    }
}

$verified = Assert-SlimCefRuntime `
    -StageDir $OutputDir `
    -CoreFiles $CoreFiles `
    -WebGpuFiles $WebGpuFiles `
    -AllowedLocales $AllowedLocales `
    -ExpectWebGpu:$IncludeWebGpu

$manifestObj = [ordered]@{
    cef_branch     = $CefBranch
    cef_checkout   = $CefCheckout
    runtime_sha256 = $verified.RuntimeSha256
    webgpu         = [bool]$IncludeWebGpu
    core_files     = @($CoreFiles)
    locales        = @($AllowedLocales)
    runtime_bytes  = $verified.TotalBytes
    runtime_mb     = $verified.TotalMb
    gn_config      = (Resolve-Path -LiteralPath $GnConfigPath).Path
}
$manifestOutPath = Join-Path $OutputDir 'cef-slim-manifest.json'
$manifestObj | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $manifestOutPath -Encoding UTF8

# If dist/update/latest.json exists, report whether its runtime_sha256 matches this runtime
$latestJsonPath = Join-Path $RepoRoot 'dist\update\latest.json'
if (Test-Path -LiteralPath $latestJsonPath) {
    try {
        $latest = Get-Content -LiteralPath $latestJsonPath -Raw | ConvertFrom-Json
        $matchesLatest = ($latest.runtime_sha256 -eq $verified.RuntimeSha256)
        Write-Output "LATEST_JSON_MATCH=$matchesLatest"
        if (-not $matchesLatest) {
            Write-Warning "dist\update\latest.json runtime_sha256 ($($latest.runtime_sha256)) differs from staged libcef.dll ($($verified.RuntimeSha256)); regenerate latest.json with scripts\release-update.ps1 before publishing."
        }
    } catch {
        Write-Warning "Could not parse $latestJsonPath for runtime_sha256 comparison: $_"
    }
}

if ($StageIntoDotCef) {
    $dotCef = Join-Path $RepoRoot '.cef'
    $dotCefBak = Join-Path $RepoRoot '.cef.pre-slim.bak'
    if (Test-Path -LiteralPath $dotCef) {
        if (Test-Path -LiteralPath $dotCefBak) {
            Remove-Item -LiteralPath $dotCefBak -Recurse -Force
        }
        Move-Item -LiteralPath $dotCef -Destination $dotCefBak -Force
    }
    Copy-Item -LiteralPath $OutputDir -Destination $dotCef -Recurse -Force
    Write-Output "STAGED_DOT_CEF=$dotCef"
}

Write-Output "CEF_SLIM_DIR=$($verified.StageDir)"
Write-Output "CEF_RUNTIME_SHA256=$($verified.RuntimeSha256)"
Write-Output "CEF_RUNTIME_BYTES=$($verified.TotalBytes)"
Write-Output "CEF_RUNTIME_MB=$($verified.TotalMb)"
Write-Output "CEF_SLIM_MANIFEST=$manifestOutPath"
