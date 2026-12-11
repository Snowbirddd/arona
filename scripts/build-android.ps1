# Builds libarona.so for Android and assembles the debug APK.
# Usage: scripts\build-android.ps1 [-Release] [-Install]
param([switch]$Release, [switch]$Install)
$ErrorActionPreference = 'Continue'
$root = Split-Path $PSScriptRoot
$sdk = "$env:LOCALAPPDATA\Android\Sdk"
$env:ANDROID_NDK_HOME = (Get-ChildItem "$sdk\ndk" | Sort-Object Name | Select-Object -Last 1).FullName
$env:JAVA_HOME = Join-Path $env:USERPROFILE '.jdks\temurin-17'
$env:ANDROID_HOME = $sdk
$profile = if ($Release) { '--release' } else { '' }
Push-Location $root
cargo ndk -t arm64-v8a -t x86_64 -o android/app/src/main/jniLibs build -p arona_android $profile
if ($LASTEXITCODE) { throw 'cargo ndk failed' }
Pop-Location
$gradle = (Get-ChildItem "$env:USERPROFILE\.gradle\wrapper\dists\gradle-8.14-bin\*\gradle-8.14\bin\gradle.bat").FullName
$task = if ($Release) { 'assembleRelease' } else { 'assembleDebug' }
Push-Location "$root\android"
& $gradle $task
if ($LASTEXITCODE) { throw 'gradle failed' }
Pop-Location
if ($Install) { & "$sdk\platform-tools\adb.exe" install -r "$root\android\app\build\outputs\apk\$(if ($Release) {'release'} else {'debug'})\app-$(if ($Release) {'release'} else {'debug'}).apk" }
