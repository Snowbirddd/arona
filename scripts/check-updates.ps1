[CmdletBinding()]
param(
    [string]$RepoRoot = $(if ($PSScriptRoot) { Split-Path -Parent $PSScriptRoot } else { '' })
)

if ([string]::IsNullOrWhiteSpace($RepoRoot)) {
    $RepoRoot = Split-Path -Parent $PSScriptRoot
}

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$UserAgent = 'dependency-check'

function Test-GhAuthenticated {
    $ghCmd = Get-Command gh -ErrorAction SilentlyContinue
    if (-not $ghCmd) {
        return $false
    }
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $null = & $ghCmd.Source auth status 2>&1
        return ($LASTEXITCODE -eq 0)
    } catch {
        return $false
    } finally {
        $ErrorActionPreference = $prevEap
    }
}

function Invoke-GitHubJson {
    param(
        [Parameter(Mandatory = $true)][string]$ApiPath,
        [Parameter(Mandatory = $true)][bool]$UseGh
    )
    if ($UseGh) {
        $prevEap = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        try {
            $raw = & gh api $ApiPath 2>$null
            if ($LASTEXITCODE -eq 0 -and $raw) {
                return (($raw -join "`n") | ConvertFrom-Json)
            }
        } catch {
            # Fall back to Invoke-RestMethod below
        } finally {
            $ErrorActionPreference = $prevEap
        }
    }

    $uri = "https://api.github.com/$($ApiPath.TrimStart('/'))"
    $headers = @{
        'User-Agent' = $UserAgent
        'Accept'     = 'application/vnd.github+json'
    }
    return Invoke-RestMethod -Uri $uri -Headers $headers -TimeoutSec 20
}

function Get-GitHubLatestRelease {
    param(
        [Parameter(Mandatory = $true)][string]$OwnerRepo,
        [Parameter(Mandatory = $true)][bool]$UseGh
    )
    if ($UseGh) {
        $prevEap = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        try {
            $raw = & gh release view --repo $OwnerRepo --json tagName,publishedAt 2>$null
            if ($LASTEXITCODE -eq 0 -and $raw) {
                $obj = ($raw -join "`n") | ConvertFrom-Json
                if ($obj -and $obj.tagName) {
                    return [PSCustomObject]@{
                        Tag         = [string]$obj.tagName
                        PublishedAt = [string]$obj.publishedAt
                    }
                }
            }
        } catch {
            # Fall back to REST endpoint
        } finally {
            $ErrorActionPreference = $prevEap
        }
    }

    $rel = Invoke-GitHubJson -ApiPath "repos/$OwnerRepo/releases/latest" -UseGh $UseGh
    return [PSCustomObject]@{
        Tag         = [string]$rel.tag_name
        PublishedAt = [string]$rel.published_at
    }
}

function Get-CrateLatestVersion {
    param(
        [Parameter(Mandatory = $true)][string]$CrateName
    )
    $uri = "https://crates.io/api/v1/crates/$CrateName"
    $resp = Invoke-RestMethod -Uri $uri -Headers @{ 'User-Agent' = $UserAgent } -TimeoutSec 20
    $ver = [string]$resp.crate.max_stable_version
    if ([string]::IsNullOrWhiteSpace($ver)) {
        $ver = [string]$resp.crate.max_version
    }
    return [PSCustomObject]@{
        Version    = $ver
        MaxVersion = [string]$resp.crate.max_version
    }
}

function Find-MatchingSpotifyMinimal {
    param(
        [Parameter(Mandatory = $true)]$SpotifyIndex,
        [Parameter(Mandatory = $true)][string]$CefRefVersion
    )
    $clean = $CefRefVersion -replace '^(cef-v|v)', ''
    $sdkPrefix = $null
    if ($clean -match '\+([0-9]+\.[0-9]+\.[0-9]+)') {
        $sdkPrefix = $Matches[1]
    }
    $majorPrefix = $null
    if ($clean -match '^([0-9]+)\.') {
        $majorPrefix = $Matches[1]
    }

    $stableVersions = @($SpotifyIndex.windows64.versions | Where-Object { $_.channel -eq 'stable' })
    $matchedEntry = $null

    if ($sdkPrefix) {
        $matchedEntry = $stableVersions | Where-Object {
            $_.cef_version -like "$sdkPrefix+*" -or $_.cef_version -eq $sdkPrefix
        } | Select-Object -First 1
    }
    if (-not $matchedEntry -and $majorPrefix) {
        $matchedEntry = $stableVersions | Where-Object {
            $_.cef_version -like "$majorPrefix.*"
        } | Select-Object -First 1
    }
    if (-not $matchedEntry) {
        $matchedEntry = $stableVersions | Select-Object -First 1
    }
    if (-not $matchedEntry) {
        return $null
    }

    $minimal = $matchedEntry.files | Where-Object { $_.type -eq 'minimal' } | Select-Object -First 1
    if (-not $minimal) {
        return $null
    }

    return [PSCustomObject]@{
        CefVersion      = [string]$matchedEntry.cef_version
        ChromiumVersion = [string]$matchedEntry.chromium_version
        FileName        = [string]$minimal.name
        Sha1            = [string]$minimal.sha1
        Url             = "https://cef-builds.spotifycdn.com/$(([string]$minimal.name).Replace('+', '%2B'))"
    }
}

# --- 1. Parse local repository versions ---
$cargoTomlPath = Join-Path $RepoRoot 'Cargo.toml'
$toolchainPath = Join-Path $RepoRoot 'rust-toolchain.toml'
$cefLockPath   = Join-Path $RepoRoot 'cef.lock.json'

if (-not (Test-Path -LiteralPath $cargoTomlPath)) {
    throw "Cargo.toml not found at $cargoTomlPath"
}
$cargoText = [System.IO.File]::ReadAllText($cargoTomlPath)

$workspaceVersion = 'unknown'
if ($cargoText -match '(?ms)^\[workspace\.package\].*?^\s*version\s*=\s*"([^"]+)"') {
    $workspaceVersion = $Matches[1]
}

function Get-CargoDepValue {
    param([string]$Text, [string]$DepName, [string]$Field)
    $pattern = "(?m)^\s*$([regex]::Escape($DepName))\s*=\s*(?:\{[^\r\n]*?\b$([regex]::Escape($Field))\s*=\s*`"([^`"]+)`"|`"([^`"]+)`")"
    if ($Text -match $pattern) {
        if ($Matches[1]) { return $Matches[1] }
        if ($Matches[2]) { return $Matches[2] }
    }
    return 'unknown'
}

$curCefCrate = Get-CargoDepValue -Text $cargoText -DepName 'cef'      -Field 'version'
$curGpuiRev  = Get-CargoDepValue -Text $cargoText -DepName 'gpui'     -Field 'rev'
$curAdblock  = Get-CargoDepValue -Text $cargoText -DepName 'adblock'  -Field 'version'
$curRusqlite = Get-CargoDepValue -Text $cargoText -DepName 'rusqlite' -Field 'version'
$curWindows  = Get-CargoDepValue -Text $cargoText -DepName 'windows'  -Field 'version'

$curRustChannel = 'unpinned'
if (Test-Path -LiteralPath $toolchainPath) {
    $tcText = [System.IO.File]::ReadAllText($toolchainPath)
    if ($tcText -match '(?m)^\s*channel\s*=\s*"([^"]+)"') {
        $curRustChannel = $Matches[1]
    }
}

$curCefChromium = 'unknown'
$curCefSdk = 'unknown'
if (Test-Path -LiteralPath $cefLockPath) {
    $cefLock = ([System.IO.File]::ReadAllText($cefLockPath)) | ConvertFrom-Json
    if ($cefLock.chromium_version) { $curCefChromium = [string]$cefLock.chromium_version }
    if ($cefLock.cef_sdk_version)  { $curCefSdk      = [string]$cefLock.cef_sdk_version }
}

# --- 2. Check GitHub CLI auth status ---
$useGh = Test-GhAuthenticated
if (-not $useGh) {
    Write-Host "Tip: run 'gh auth login' to use authenticated GitHub CLI rate limits" -ForegroundColor Yellow
}

Write-Host "Arona Dependency & SDK Update Check (workspace v$workspaceVersion)" -ForegroundColor Cyan
Write-Host "Local CEF SDK: $curCefSdk (Chromium $curCefChromium)"
Write-Host ""

# --- 3. Query upstream versions ---
$rows = New-Object System.Collections.Generic.List[object]

# 3a. CEF (tauri-apps/cef-rs + spotifycdn)
$latestCefDisplay = 'error'
$cefNotes = ''
$cefStatus = 'unknown'
try {
    $cefRel = Get-GitHubLatestRelease -OwnerRepo 'tauri-apps/cef-rs' -UseGh $useGh
    $cefCrateInfo = Get-CrateLatestVersion -CrateName 'cef'
    $refForSpotify = $cefRel.Tag
    if ($cefCrateInfo.Version -match '\+') {
        $refForSpotify = $cefCrateInfo.Version
    }
    $cleanCefVer = ($cefRel.Tag -replace '^(cef-v|v)', '')
    if ([string]::IsNullOrWhiteSpace($cleanCefVer)) {
        $cleanCefVer = $cefCrateInfo.Version
    }

    $spotifyIndex = Invoke-RestMethod -Uri 'https://cef-builds.spotifycdn.com/index.json' -Headers @{ 'User-Agent' = $UserAgent } -TimeoutSec 25
    $matchedTarball = Find-MatchingSpotifyMinimal -SpotifyIndex $spotifyIndex -CefRefVersion $refForSpotify

    $latestCefBase = ($cleanCefVer -split '\+')[0]
    $latestCefDisplay = $cleanCefVer
    if ($matchedTarball) {
        $cefNotes = "Chromium $($matchedTarball.ChromiumVersion) ($($matchedTarball.FileName))"
    }
    if ($curCefCrate -eq $latestCefBase -or $curCefCrate -eq $cleanCefVer) {
        $cefStatus = 'up-to-date'
    } else {
        $cefStatus = 'update-available'
    }
} catch {
    $cefNotes = "Query failed: $($_.Exception.Message)"
}
$rows.Add([PSCustomObject]@{
    Dependency = 'cef'
    Current    = "$curCefCrate (Chr $curCefChromium)"
    Latest     = $latestCefDisplay
    Status     = $cefStatus
    Source     = "tauri-apps/cef-rs + spotifycdn; $cefNotes"
})

# 3b. Rust (rust-lang/rust)
$latestRust = 'error'
$rustStatus = 'unknown'
$rustNotes  = 'rust-lang/rust'
try {
    $rustRel = Get-GitHubLatestRelease -OwnerRepo 'rust-lang/rust' -UseGh $useGh
    $latestRust = ($rustRel.Tag -replace '^v', '')
    if ($curRustChannel -eq $latestRust) {
        $rustStatus = 'up-to-date'
    } else {
        $rustStatus = 'update-available'
    }
} catch {
    $rustNotes = "Query failed: $($_.Exception.Message)"
}
$rows.Add([PSCustomObject]@{
    Dependency = 'rust'
    Current    = $curRustChannel
    Latest     = $latestRust
    Status     = $rustStatus
    Source     = $rustNotes
})

# 3c. GPUI (zed-industries/zed)
$curGpuiShort = $curGpuiRev
if ($curGpuiRev.Length -ge 12) {
    $curGpuiShort = $curGpuiRev.Substring(0, 12)
}
$latestGpui = 'error'
$gpuiStatus = 'unknown'
$gpuiNotes  = 'zed-industries/zed'
try {
    $zedCommit = Invoke-GitHubJson -ApiPath 'repos/zed-industries/zed/commits/main' -UseGh $useGh
    $zedRel    = Get-GitHubLatestRelease -OwnerRepo 'zed-industries/zed' -UseGh $useGh
    $latestSha = [string]$zedCommit.sha
    $latestShort = $latestSha
    if ($latestSha.Length -ge 12) {
        $latestShort = $latestSha.Substring(0, 12)
    }
    $latestGpui = "$latestShort ($($zedRel.Tag))"
    if ($curGpuiRev -eq $latestSha) {
        $gpuiStatus = 'up-to-date'
    } else {
        $gpuiStatus = 'pinned-rev'
    }
} catch {
    $gpuiNotes = "Query failed: $($_.Exception.Message)"
}
$rows.Add([PSCustomObject]@{
    Dependency = 'gpui'
    Current    = $curGpuiShort
    Latest     = $latestGpui
    Status     = $gpuiStatus
    Source     = $gpuiNotes
})

# 3d. Crates.io dependencies (adblock, rusqlite, windows)
$crateSpecs = @(
    @{ Name = 'adblock';  Current = $curAdblock },
    @{ Name = 'rusqlite'; Current = $curRusqlite },
    @{ Name = 'windows';  Current = $curWindows }
)

foreach ($spec in $crateSpecs) {
    $cName = $spec.Name
    $cCur  = $spec.Current
    $cLat  = 'error'
    $cStat = 'unknown'
    $cSrc  = "crates.io/$cName"
    try {
        $info = Get-CrateLatestVersion -CrateName $cName
        $cLat = $info.Version
        if ($cCur -eq $cLat -or $cLat.StartsWith("$cCur.")) {
            if ($cCur -eq $cLat) {
                $cStat = 'up-to-date'
            } else {
                $cStat = 'compatible'
            }
        } else {
            $cStat = 'update-available'
        }
    } catch {
        $cSrc = "Query failed: $($_.Exception.Message)"
    }
    $rows.Add([PSCustomObject]@{
        Dependency = $cName
        Current    = $cCur
        Latest     = $cLat
        Status     = $cStat
        Source     = $cSrc
    })
}

$rows | Format-Table -Property Dependency, Current, Latest, Status, Source -AutoSize | Out-String -Width 220 | Write-Host
