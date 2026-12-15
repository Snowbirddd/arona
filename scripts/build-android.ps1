# Builds libarona.so for Android and assembles the APK.
# Usage: scripts\build-android.ps1 [-Release] [-Install] [-Abi arm64-v8a] [-CheckOnly]
param(
    [switch]$Release,
    [switch]$Install,
    [string[]]$Abi = @('arm64-v8a', 'x86_64'),
    [switch]$CheckOnly
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$sdk = "$env:LOCALAPPDATA\Android\Sdk"
$ndkDir = Get-ChildItem "$sdk\ndk" -ErrorAction Stop | Sort-Object Name | Select-Object -Last 1
$env:ANDROID_NDK_HOME = $ndkDir.FullName
$env:ANDROID_HOME = $sdk
$temurin = Join-Path $env:USERPROFILE '.jdks\temurin-17'
$jbr = 'C:\Program Files\Android\Android Studio\jbr'
if (Test-Path $temurin) {
    $env:JAVA_HOME = $temurin
} elseif (Test-Path $jbr) {
    $env:JAVA_HOME = $jbr
}

$targetFlags = @()
foreach ($a in $Abi) {
    $targetFlags += '-t'
    $targetFlags += $a
}

Push-Location $root
try {
    if ($CheckOnly) {
        cargo ndk @targetFlags check -p arona_android
        if ($LASTEXITCODE) { throw 'cargo ndk check failed' }
        return
    }
    $ndkArgs = @($targetFlags + @('-o', 'android/app/src/main/jniLibs', 'build', '-p', 'arona_android'))
    if ($Release) { $ndkArgs += '--release' }
    cargo ndk @ndkArgs
    if ($LASTEXITCODE) { throw 'cargo ndk build failed' }
} finally {
    Pop-Location
}

$gradle = (Get-ChildItem "$env:USERPROFILE\.gradle\wrapper\dists\gradle-8.14-bin\*\gradle-8.14\bin\gradle.bat" -ErrorAction Stop | Select-Object -First 1).FullName
$task = if ($Release) { 'assembleRelease' } else { 'assembleDebug' }
Push-Location "$root\android"
try {
    & $gradle $task
    if ($LASTEXITCODE) { throw 'gradle failed' }
} finally {
    Pop-Location
}

if ($Install) {
    $variant = if ($Release) { 'release' } else { 'debug' }
    $apk = "$root\android\app\build\outputs\apk\$variant\app-$variant.apk"
    & "$sdk\platform-tools\adb.exe" install -r $apk
    if ($LASTEXITCODE) { throw 'adb install failed' }
}
