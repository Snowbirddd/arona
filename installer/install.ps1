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
$AppVersion = '0.4.5'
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
    'resources.pak',
    'v8_context_snapshot.bin'
)
$DefaultCefWebGpuFiles = @(
    'dxcompiler.dll',
    'vk_swiftshader.dll',
    'vk_swiftshader_icd.json',
    'vulkan-1.dll'
)
$ObsoleteCefFiles = @(
    'libEGL.dll',
    'libGLESv2.dll',
    'dxil.dll'
)
$DefaultCefLocales = @('en-US.pak')

# Copy bundled CEF Chromium runtime files and locales beside arona.exe
$CefRuntimeFiles = Read-ManifestList (Join-Path $SourceDir 'cef-runtime-files.txt') $DefaultCefRuntimeFiles
$CefWebGpuFiles = Read-ManifestList (Join-Path $SourceDir 'cef-webgpu-files.txt') $DefaultCefWebGpuFiles
$CefLocales = Read-ManifestList (Join-Path $SourceDir 'cef-locales.txt') $DefaultCefLocales

# Remove obsolete CEF runtime DLLs from prior Chromium versions (e.g. CEF 150 separate ANGLE DLLs
# that break Chromium 158 renderer/autofill startup if left beside libcef.dll).
foreach ($obsoleteFile in $ObsoleteCefFiles) {
    $obsoletePath = Join-Path $InstallDir $obsoleteFile
    if (Test-Path -LiteralPath $obsoletePath) {
        Remove-Item -LiteralPath $obsoletePath -Force -ErrorAction SilentlyContinue
    }
}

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

$DesktopLnk = $null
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

# Stamp System.AppUserModel.ID onto Start Menu / Desktop / any pinned Taskbar shortcuts
# and register the AUMID key so Windows 11 taskbar pins always resolve Arona's icon.
$AumidReg = 'HKCU:\Software\Classes\AppUserModelId\dev.arona.browser'
New-Item -Path $AumidReg -Force | Out-Null
Set-ItemProperty -Path $AumidReg -Name 'DisplayName' -Value $AppName
if (Test-Path $IcoDest) {
    Set-ItemProperty -Path $AumidReg -Name 'IconUri' -Value $IcoDest
}
try {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
public static class AronaLnkHelper {
    [StructLayout(LayoutKind.Sequential, Pack = 4)]
    public struct PROPERTYKEY {
        public Guid fmtid;
        public uint pid;
    }
    [StructLayout(LayoutKind.Explicit)]
    public struct PROPVARIANT {
        [FieldOffset(0)] public ushort vt;
        [FieldOffset(8)] public IntPtr ptr;
    }
    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPropertyStore {
        int GetCount(out uint cProps);
        int GetAt(uint iProp, out PROPERTYKEY pkey);
        int GetValue(ref PROPERTYKEY key, out PROPVARIANT pv);
        int SetValue(ref PROPERTYKEY key, ref PROPVARIANT pv);
        int Commit();
    }
    [ComImport, Guid("00021401-0000-0000-C000-000000000046")]
    class ShellLink {}
    public static void SetAumid(string lnkPath, string aumid) {
        var link = new ShellLink();
        var persist = (IPersistFile)link;
        persist.Load(lnkPath, 2); // STGM_READWRITE
        var store = (IPropertyStore)link;
        var key = new PROPERTYKEY { fmtid = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), pid = 5 };
        var pv = new PROPVARIANT { vt = 31, ptr = Marshal.StringToCoTaskMemUni(aumid) };
        try {
            store.SetValue(ref key, ref pv);
            store.Commit();
            persist.Save(lnkPath, true);
        } finally {
            Marshal.FreeCoTaskMem(pv.ptr);
        }
    }
}
"@ -ErrorAction Stop
    foreach ($lnk in @($StartMenuLnk, $DesktopLnk)) {
        if ($lnk -and (Test-Path $lnk)) { [AronaLnkHelper]::SetAumid($lnk, 'dev.arona.browser') }
    }
    $TaskbarDir = Join-Path $env:APPDATA 'Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar'
    if (Test-Path $TaskbarDir) {
        Get-ChildItem -LiteralPath $TaskbarDir -Filter '*.lnk' -ErrorAction SilentlyContinue | ForEach-Object {
            $tsc = $WshShell.CreateShortcut($_.FullName)
            if ($tsc.TargetPath -eq $ExeDest) {
                $tsc.IconLocation = $IconLocation
                $tsc.Save()
                [AronaLnkHelper]::SetAumid($_.FullName, 'dev.arona.browser')
            }
        }
    }
} catch {}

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
