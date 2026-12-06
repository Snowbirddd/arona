param(
    [switch]$Silent,
    [switch]$PurgeData
)

$ErrorActionPreference = 'SilentlyContinue'

$AppName = 'Arona'
$InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\Arona'

# Stop installed Arona processes
Get-Process -Name 'arona' -ErrorAction SilentlyContinue | ForEach-Object {
    if ($_.Path -and ($_.Path -like "$InstallDir*")) {
        Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 300
    }
}

# Remove shortcuts
$StartMenuLnk = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\$AppName.lnk"
if (Test-Path $StartMenuLnk) { Remove-Item -Path $StartMenuLnk -Force }

$DesktopDir = [Environment]::GetFolderPath('Desktop')
if ($DesktopDir) {
    $DesktopLnk = Join-Path $DesktopDir "$AppName.lnk"
    if (Test-Path $DesktopLnk) { Remove-Item -Path $DesktopLnk -Force }
}

# Remove HKCU registry registrations
Remove-Item -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$AppName" -Recurse -Force
Remove-Item -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths\arona.exe' -Recurse -Force
Remove-Item -Path "HKCU:\Software\Clients\StartMenuInternet\$AppName" -Recurse -Force
Remove-Item -Path 'HKCU:\Software\Classes\AronaURL' -Recurse -Force
Remove-Item -Path 'HKCU:\Software\Classes\arona' -Recurse -Force
Remove-ItemProperty -Path 'HKCU:\Software\RegisteredApplications' -Name $AppName -Force

if ($PurgeData) {
    $AronaData = Join-Path $env:LOCALAPPDATA 'arona'
    if (Test-Path $AronaData) { Remove-Item -Path $AronaData -Recurse -Force }
}

# Schedule removal of the install directory itself (since uninstall.ps1 resides inside it)
if (Test-Path $InstallDir) {
    Start-Process -FilePath 'cmd.exe' -ArgumentList "/c ping 127.0.0.1 -n 2 >nul & rmdir /s /q `"$InstallDir`"" -WindowStyle Hidden
}

if (-not $Silent) {
    try {
        Add-Type -AssemblyName System.Windows.Forms
        [System.Windows.Forms.MessageBox]::Show(
            "Arona has been uninstalled. Your browsing data was preserved.",
            "Arona Uninstaller",
            [System.Windows.Forms.MessageBoxButtons]::OK,
            [System.Windows.Forms.MessageBoxIcon]::Information
        ) | Out-Null
    } catch {}
}
