#requires -Version 5.1
# Weekly dependency check, run by Windows Task Scheduler.
# Writes UPDATE-REPORT.md in the repository root and shows a notification when something is outdated.
# It only reads versions: nothing is downloaded into the project or changed.
[CmdletBinding()]
param(
    [string]$RepoRoot,
    [switch]$NoNotify
)

$ErrorActionPreference = 'Continue'
# $PSScriptRoot is empty in a param default under Windows PowerShell, so resolve it here.
if (-not $RepoRoot) { $RepoRoot = Split-Path -Parent $PSScriptRoot }
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$report = Join-Path $RepoRoot 'UPDATE-REPORT.md'
$needs = New-Object System.Collections.Generic.List[string]
$failed = New-Object System.Collections.Generic.List[string]

# 1. CEF, Rust, GPUI and the main crates (existing script; prints a table).
$main = (& (Join-Path $PSScriptRoot 'check-updates.ps1') -RepoRoot $RepoRoot *>&1 | Out-String -Width 220).Trim()
foreach ($line in $main -split "`r?`n") {
    if ($line -match '^(\S+)\s+(.+?)\s+(\S+)\s+update-available\b') {
        $needs.Add("- **$($Matches[1])**: $($Matches[2].Trim()) -> $($Matches[3])")
    } elseif ($line -match '^(\S+)\s.*\bunknown\b') {
        $failed.Add($Matches[1])
    }
}

# CEF is held on 150 (owner decision, 2026-12-07): official newer builds lack the H.264/AAC codecs.
# Stay until a codec-enabled 158 or newer exists. OBS publishes such builds from "<branch>_obsproject".
$obsBase = 7871  # Chromium 150
$held = "- **cef**: stay on 150 until a build with video codecs exists for 158 or newer."
$needs.RemoveAll({ param($n) $n.StartsWith('- **cef**') }) | Out-Null
$refs = & git ls-remote --heads https://github.com/obsproject/cef '*_obsproject' 2>$null
if ($LASTEXITCODE -eq 0 -and $refs) {
    $newest = ($refs | ForEach-Object { if ($_ -match 'refs/heads/(\d+)_obsproject$') { [int]$Matches[1] } } | Measure-Object -Maximum).Maximum
    if ($newest -gt $obsBase) {
        $needs.Insert(0, "- **cef**: OBS now has branch $newest (newer than 150). Check that its build plays H.264/AAC before updating.")
    }
} else {
    $failed.Add('OBS CEF branches')
}

# 2. The other direct crates: report only versions Cargo.toml would not pick up by itself.
$cargoToml = Get-Content -LiteralPath (Join-Path $RepoRoot 'Cargo.toml') -Raw
$section = [regex]::Match($cargoToml, '(?ms)^\[workspace\.dependencies\](.*?)(^\[(?!workspace\.dependencies)|\z)').Groups[1].Value
$covered = 'cef', 'adblock', 'rusqlite', 'windows'
foreach ($m in [regex]::Matches($section, '(?m)^([A-Za-z0-9_-]+)\s*=\s*(?:"([^"]+)"|\{[^\r\n]*?\bversion\s*=\s*"([^"]+)")')) {
    $name = $m.Groups[1].Value
    if ($covered -contains $name) { continue }
    $current = $m.Groups[2].Value + $m.Groups[3].Value
    try {
        $info = Invoke-RestMethod -Uri "https://crates.io/api/v1/crates/$name" -Headers @{ 'User-Agent' = 'dependency-check' } -TimeoutSec 20
        $latest = [string]$info.crate.max_stable_version
        $want = $current.Split('.')
        $have = $latest.Split('.')
        # Same compatibility rule as Cargo: the first non-zero number must match.
        $compatible = $want[0] -eq $have[0] -and ($want[0] -ne '0' -or $want.Count -lt 2 -or $want[1] -eq $have[1])
        if (-not $compatible) { $needs.Add("- **$name**: $current -> $latest") }
    } catch {
        $failed.Add($name)
    }
    Start-Sleep -Milliseconds 300  # crates.io asks automated clients to go slowly
}

# 3. Updates that fit the current Cargo.toml (a plain `cargo update` would apply them).
Push-Location $RepoRoot
$dry = & cargo update --dry-run 2>&1 | ForEach-Object { "$_" }
$cargoOk = $LASTEXITCODE -eq 0
Pop-Location
$compatibleUpdates = @($dry | Where-Object { $_ -match '^\s*Updating \S+ v\S+ -> v\S+' } | ForEach-Object { $_.Trim() -replace '^Updating ', '- ' })
if (-not $cargoOk) { $failed.Add('cargo update --dry-run') }

# Other updates held back on purpose (decided 2026-12-07): listed under "On hold" with the CEF
# line above, and they do not raise a notification. CEF itself is handled by the OBS check above.
$why = @{
    'windows'      = 'large code change, and it has to match the GPUI and CEF versions'
    'windows-core' = 'moves together with windows'
}
foreach ($crypto in 'aes-gcm', 'aes', 'cbc', 'des', 'pbkdf2', 'hmac', 'sha1', 'sha2') {
    $why[$crypto] = 'protects saved passwords and sync; update the set together, with care'
}
$onHold = New-Object System.Collections.Generic.List[string]
$onHold.Add($held)
foreach ($entry in @($needs)) {
    if ($entry -match '^- \*\*([^*]+)\*\*' -and $why.ContainsKey($Matches[1])) {
        $onHold.Add("$entry (held: $($why[$Matches[1]]))")
        $null = $needs.Remove($entry)
    }
}

$lines = New-Object System.Collections.Generic.List[string]
$lines.Add('# Dependency update report')
$lines.Add('')
$lines.Add("Checked $(Get-Date -Format 'yyyy-MM-dd HH:mm'). Nothing was changed.")
$lines.Add('')
$lines.Add('## On hold')
$lines.Add('')
$onHold | ForEach-Object { $lines.Add($_) }
$lines.Add('')
$lines.Add('## Needs updating')
$lines.Add('')
if ($needs.Count) { $needs | ForEach-Object { $lines.Add($_) } } else { $lines.Add('Nothing.') }
$lines.Add('')
if ($failed.Count) {
    $lines.Add("**Could not check:** $($failed -join ', ')")
    $lines.Add('')
}
$lines.Add("## Small updates within the current versions ($($compatibleUpdates.Count))")
$lines.Add('')
$lines.Add('`cargo update` would apply these.')
$lines.Add('')
$compatibleUpdates | ForEach-Object { $lines.Add($_) }
$lines.Add('')
$lines.Add('## Full table (CEF, Rust, GPUI, main crates)')
$lines.Add('')
$lines.Add('```')
$lines.Add($main)
$lines.Add('```')
[IO.File]::WriteAllLines($report, $lines)

if (-not $NoNotify -and ($needs.Count -or $failed.Count)) {
    try {
        $null = [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime]
        $xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02)
        $text = $xml.GetElementsByTagName('text')
        $title = if ($needs.Count) { "$($needs.Count) dependencies can be updated" } else { 'Dependency check had problems' }
        $null = $text.Item(0).AppendChild($xml.CreateTextNode($title))
        $null = $text.Item(1).AppendChild($xml.CreateTextNode('See UPDATE-REPORT.md in the project folder.'))
        $appId = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe'
        [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($appId).Show([Windows.UI.Notifications.ToastNotification]::new($xml))
    } catch {
        Write-Warning "Could not show a notification: $($_.Exception.Message)"
    }
}
