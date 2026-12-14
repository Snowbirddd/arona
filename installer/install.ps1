param(
    [switch]$Silent,
    [switch]$NoDesktopShortcut,
    [string]$SourceDir = $PSScriptRoot,
    # Install somewhere else (e.g. a test folder) instead of %LOCALAPPDATA%\Programs\Arona.
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\Arona'),
    # Side-by-side test install: own data folder, no Start Menu/Desktop shortcuts or registry
    # entries, so it never touches a normal install.
    [switch]$TestInstall,
    [switch]$IncludeWebGpu
)

$ErrorActionPreference = 'Stop'

$AppName = 'Arona'
$AppVersion = '0.3.1'
$Publisher = 'Arona'
$ExeSource = Join-Path $SourceDir 'arona.exe'
$IcoSource = Join-Path $SourceDir 'arona.ico'
$UninstSource = Join-Path $SourceDir 'uninstall.ps1'

if (-not (Test-Path $ExeSource)) {
    throw "Missing arona.exe in $SourceDir"
}

# Stop only an already-installed Arona binary inside $InstallDir so file replacement succeeds.
Get-Process -Name 'arona' -ErrorAction SilentlyContinue | ForEach-Object {
    try {
        if ($_.Path -and ($_.Path -like "$InstallDir*")) {
            Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
            Start-Sleep -Milliseconds 300
        }
    } catch {}
}

New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null

$ExeDest = Join-Path $InstallDir 'arona.exe'
$IcoDest = Join-Path $InstallDir 'arona.ico'
$UninstDest = Join-Path $InstallDir 'uninstall.ps1'

Copy-Item -Path $ExeSource -Destination $ExeDest -Force
if (Test-Path $IcoSource) {
    Copy-Item -Path $IcoSource -Destination $IcoDest -Force
}
if (Test-Path $UninstSource) {
    Copy-Item -Path $UninstSource -Destination $UninstDest -Force
}

function Read-ManifestList([string]$Path, [string[]]$Fallback) {
    if (Test-Path -LiteralPath $Path) {
        return @(Get-Content -LiteralPath $Path | ForEach-Object { $_.Trim() } | Where-Object { $_ -and -not $_.StartsWith('#') })
    }
    return $Fallback
}

$DefaultCefRuntimeFiles = @(
    'chrome_100_percent.pak',
    'chrome_200_percent.pak',
    'chrome_elf.dll',
    'd3dcompiler_47.dll',
    'icudtl.dat',
    'libcef.dll',
    'libEGL.dll',
    'libGLESv2.dll',
    'resources.pak',
    'v8_context_snapshot.bin'
)
$DefaultCefWebGpuFiles = @(
    'dxcompiler.dll',
    'dxil.dll',
    'vk_swiftshader.dll',
    'vk_swiftshader_icd.json',
    'vulkan-1.dll'
)
$DefaultCefLocales = @('en-US.pak')

# Copy bundled CEF Chromium runtime files and locales beside arona.exe
$CefRuntimeFiles = Read-ManifestList (Join-Path $SourceDir 'cef-runtime-files.txt') $DefaultCefRuntimeFiles
$CefWebGpuFiles = Read-ManifestList (Join-Path $SourceDir 'cef-webgpu-files.txt') $DefaultCefWebGpuFiles
$CefLocales = Read-ManifestList (Join-Path $SourceDir 'cef-locales.txt') $DefaultCefLocales

foreach ($cefFile in $CefRuntimeFiles) {
    $srcPath = Join-Path $SourceDir $cefFile
    if (Test-Path -LiteralPath $srcPath) {
        Copy-Item -LiteralPath $srcPath -Destination (Join-Path $InstallDir $cefFile) -Force
    }
}

foreach ($webGpuFile in $CefWebGpuFiles) {
    $destPath = Join-Path $InstallDir $webGpuFile
    if ($IncludeWebGpu) {
        $srcPath = Join-Path $SourceDir $webGpuFile
        if (Test-Path -LiteralPath $srcPath) {
            Copy-Item -LiteralPath $srcPath -Destination $destPath -Force
        }
    } elseif (Test-Path -LiteralPath $destPath) {
        Remove-Item -LiteralPath $destPath -Force -ErrorAction SilentlyContinue
    }
}

$LocalesSource = Join-Path $SourceDir 'locales'
$LocalesDest = Join-Path $InstallDir 'locales'
if (Test-Path -LiteralPath $LocalesSource) {
    if (Test-Path -LiteralPath $LocalesDest) {
        Remove-Item -LiteralPath $LocalesDest -Recurse -Force -ErrorAction SilentlyContinue
    }
    New-Item -ItemType Directory -Path $LocalesDest -Force | Out-Null
    foreach ($locale in $CefLocales) {
        $srcLocale = Join-Path $LocalesSource $locale
        if ((Test-Path -LiteralPath $srcLocale) -and ((Get-Item -LiteralPath $srcLocale).Length -gt 0)) {
            Copy-Item -LiteralPath $srcLocale -Destination (Join-Path $LocalesDest $locale) -Force
        }
    }
} elseif (Test-Path -LiteralPath $LocalesDest) {
    Get-ChildItem -LiteralPath $LocalesDest -File -ErrorAction SilentlyContinue | ForEach-Object {
        if (($CefLocales -notcontains $_.Name) -or ($_.Length -eq 0)) {
            Remove-Item -LiteralPath $_.FullName -Force -ErrorAction SilentlyContinue
        }
    }
}

$SetupSource = Join-Path $SourceDir 'setup'
if (Test-Path $SetupSource) {
    $SetupDest = Join-Path $InstallDir 'setup'
    if (Test-Path $SetupDest) {
        Remove-Item -Path $SetupDest -Recurse -Force -ErrorAction SilentlyContinue
    }
    Copy-Item -Path $SetupSource -Destination $SetupDest -Recurse -Force
}

$IconLocation = if (Test-Path $IcoDest) { "$IcoDest,0" } else { "$ExeDest,0" }

if ($TestInstall) {
    $DataDir = Join-Path $InstallDir 'data'
    New-Item -ItemType Directory -Path $DataDir -Force | Out-Null
    $WshShell = New-Object -ComObject WScript.Shell
    $TestLnk = Join-Path $InstallDir "$AppName (test).lnk"
    $tsc = $WshShell.CreateShortcut($TestLnk)
    $tsc.TargetPath = $ExeDest
    $tsc.Arguments = "--data-dir `"$DataDir`""
    $tsc.WorkingDirectory = $InstallDir
    $tsc.IconLocation = $IconLocation
    $tsc.Description = 'Arona Browser (test install, separate data)'
    $tsc.Save()
    Write-Output "INSTALLED_DIR=$InstallDir"
    Write-Output "INSTALLED_EXE=$ExeDest"
    Write-Output "TEST_SHORTCUT=$TestLnk"
    if (-not $Silent) {
        try {
            Add-Type -AssemblyName System.Windows.Forms
            [System.Windows.Forms.MessageBox]::Show(
                "Arona (test) has been installed to:`n$InstallDir`n`nStart it with `"$AppName (test)`" in that folder.",
                "Arona Installer",
                [System.Windows.Forms.MessageBoxButtons]::OK,
                [System.Windows.Forms.MessageBoxIcon]::Information
            ) | Out-Null
        } catch {}
    }
    return
}

# Create Start Menu & Desktop shortcuts
$WshShell = New-Object -ComObject WScript.Shell

$StartMenuDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
$StartMenuLnk = Join-Path $StartMenuDir "$AppName.lnk"
$sc = $WshShell.CreateShortcut($StartMenuLnk)
$sc.TargetPath = $ExeDest
$sc.WorkingDirectory = $InstallDir
$sc.IconLocation = $IconLocation
$sc.Description = 'Arona Browser'
$sc.Save()

if (-not $NoDesktopShortcut) {
    $DesktopDir = [Environment]::GetFolderPath('Desktop')
    if ($DesktopDir -and (Test-Path $DesktopDir)) {
        $DesktopLnk = Join-Path $DesktopDir "$AppName.lnk"
        $dsc = $WshShell.CreateShortcut($DesktopLnk)
        $dsc.TargetPath = $ExeDest
        $dsc.WorkingDirectory = $InstallDir
        $dsc.IconLocation = $IconLocation
        $dsc.Description = 'Arona Browser'
        $dsc.Save()
    }
}

# Compute installed size in KB
$SizeBytes = (Get-ChildItem -Path $InstallDir -Recurse -File | Measure-Object -Property Length -Sum).Sum
$SizeKB = [int][Math]::Ceiling($SizeBytes / 1024)

# Register in Windows Settings -> Apps -> Installed Apps (HKCU Uninstall)
$UninstallReg = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$AppName"
New-Item -Path $UninstallReg -Force | Out-Null
Set-ItemProperty -Path $UninstallReg -Name 'DisplayName' -Value $AppName
Set-ItemProperty -Path $UninstallReg -Name 'DisplayVersion' -Value $AppVersion
Set-ItemProperty -Path $UninstallReg -Name 'Publisher' -Value $Publisher
Set-ItemProperty -Path $UninstallReg -Name 'InstallLocation' -Value $InstallDir
Set-ItemProperty -Path $UninstallReg -Name 'DisplayIcon' -Value $IconLocation
Set-ItemProperty -Path $UninstallReg -Name 'UninstallString' -Value "powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$UninstDest`""
Set-ItemProperty -Path $UninstallReg -Name 'QuietUninstallString' -Value "powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$UninstDest`" -Silent"
Set-ItemProperty -Path $UninstallReg -Name 'EstimatedSize' -Value $SizeKB -Type DWord
Set-ItemProperty -Path $UninstallReg -Name 'NoModify' -Value 1 -Type DWord
Set-ItemProperty -Path $UninstallReg -Name 'NoRepair' -Value 1 -Type DWord
Set-ItemProperty -Path $UninstallReg -Name 'InstallDate' -Value (Get-Date -Format 'yyyyMMdd')

# Register App Paths so Win+R -> "arona" launches directly
$AppPathsReg = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths\arona.exe'
New-Item -Path $AppPathsReg -Force | Out-Null
Set-ItemProperty -Path $AppPathsReg -Name '(Default)' -Value $ExeDest
Set-ItemProperty -Path $AppPathsReg -Name 'Path' -Value $InstallDir

# Register browser capabilities for Windows Default Apps (does not hijack current default)
$ProgIdReg = 'HKCU:\Software\Classes\AronaURL'
New-Item -Path "$ProgIdReg\DefaultIcon" -Force | Out-Null
New-Item -Path "$ProgIdReg\shell\open\command" -Force | Out-Null
Set-ItemProperty -Path $ProgIdReg -Name '(Default)' -Value 'Arona HTML Document'
Set-ItemProperty -Path "$ProgIdReg\DefaultIcon" -Name '(Default)' -Value $IconLocation
Set-ItemProperty -Path "$ProgIdReg\shell\open\command" -Name '(Default)' -Value "`"$ExeDest`" -- `"%1`""

# Register arona:// custom URI protocol handler (enables arona://sync?... pairing links)
$AronaProtoReg = 'HKCU:\Software\Classes\arona'
New-Item -Path "$AronaProtoReg\DefaultIcon" -Force | Out-Null
New-Item -Path "$AronaProtoReg\shell\open\command" -Force | Out-Null
Set-ItemProperty -Path $AronaProtoReg -Name '(Default)' -Value 'URL:Arona Browser Protocol'
Set-ItemProperty -Path $AronaProtoReg -Name 'URL Protocol' -Value ''
Set-ItemProperty -Path "$AronaProtoReg\DefaultIcon" -Name '(Default)' -Value $IconLocation
Set-ItemProperty -Path "$AronaProtoReg\shell\open\command" -Name '(Default)' -Value "`"$ExeDest`" -- `"%1`""

$ClientReg = "HKCU:\Software\Clients\StartMenuInternet\$AppName"
New-Item -Path "$ClientReg\Capabilities\FileAssociations" -Force | Out-Null
New-Item -Path "$ClientReg\Capabilities\URLAssociations" -Force | Out-Null
New-Item -Path "$ClientReg\Capabilities\Startmenu" -Force | Out-Null
New-Item -Path "$ClientReg\DefaultIcon" -Force | Out-Null
New-Item -Path "$ClientReg\shell\open\command" -Force | Out-Null

Set-ItemProperty -Path $ClientReg -Name '(Default)' -Value $AppName
Set-ItemProperty -Path "$ClientReg\DefaultIcon" -Name '(Default)' -Value $IconLocation
Set-ItemProperty -Path "$ClientReg\shell\open\command" -Name '(Default)' -Value "`"$ExeDest`""
Set-ItemProperty -Path "$ClientReg\Capabilities" -Name 'ApplicationName' -Value $AppName
Set-ItemProperty -Path "$ClientReg\Capabilities" -Name 'ApplicationDescription' -Value 'Arona — fast, zero-AI desktop browser'
Set-ItemProperty -Path "$ClientReg\Capabilities" -Name 'ApplicationIcon' -Value $IconLocation
Set-ItemProperty -Path "$ClientReg\Capabilities\Startmenu" -Name 'StartMenuInternet' -Value $AppName
Set-ItemProperty -Path "$ClientReg\Capabilities\URLAssociations" -Name 'http' -Value 'AronaURL'
Set-ItemProperty -Path "$ClientReg\Capabilities\URLAssociations" -Name 'https' -Value 'AronaURL'
Set-ItemProperty -Path "$ClientReg\Capabilities\FileAssociations" -Name '.htm' -Value 'AronaURL'
Set-ItemProperty -Path "$ClientReg\Capabilities\FileAssociations" -Name '.html' -Value 'AronaURL'

$RegApps = 'HKCU:\Software\RegisteredApplications'
New-Item -Path $RegApps -Force | Out-Null
Set-ItemProperty -Path $RegApps -Name $AppName -Value "Software\Clients\StartMenuInternet\$AppName\Capabilities"

Write-Output "INSTALLED_DIR=$InstallDir"
Write-Output "INSTALLED_EXE=$ExeDest"
Write-Output "START_MENU_LNK=$StartMenuLnk"

if (-not $Silent) {
    try {
        Add-Type -AssemblyName System.Windows.Forms
        [System.Windows.Forms.MessageBox]::Show(
            "Arona has been installed to:`n$InstallDir`n`nYou can launch it from the Start Menu, Desktop, or Win+R (arona).",
            "Arona Installer",
            [System.Windows.Forms.MessageBoxButtons]::OK,
            [System.Windows.Forms.MessageBoxIcon]::Information
        ) | Out-Null
    } catch {}
}
