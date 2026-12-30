#Requires -Version 5.1
<#
.SYNOPSIS
  Builds 100% native standalone Rust WinFlow.exe (x64, PerMonitorV2 DPI, Windows 11 Mica + Wry WebView2,
  lazy-loaded onnxruntime.dll) and WinFlow-Setup.exe (native C# x64 installer licensed by Piyush Maurya).
#>

$ErrorActionPreference = "Stop"
$ProjectRoot = Split-Path -Parent $PSScriptRoot
Set-Location $ProjectRoot

$ExtraBins = @(
  "$env:USERPROFILE\.cargo\bin",
  "$env:USERPROFILE\.w64devkit\w64devkit\bin"
) | Where-Object { Test-Path $_ }
if ($ExtraBins.Count -gt 0) {
  $env:PATH = ($ExtraBins -join ";") + ";" + $env:PATH
}

$CscExe = "C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
if (-not (Test-Path $CscExe)) {
  throw "64-bit C# compiler not found at $CscExe"
}

$BuildDir   = Join-Path $ProjectRoot "build"
$DistDir    = Join-Path $ProjectRoot "dist"
$ReleaseDir = Join-Path $ProjectRoot "release_artifacts"
foreach ($d in @($BuildDir, $DistDir, $ReleaseDir)) {
  if (Test-Path $d) { Remove-Item $d -Recurse -Force }
  New-Item -ItemType Directory -Path $d | Out-Null
}

Write-Host "[1/5] Building native Rust WinFlow.exe (cargo build --release)..."
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }

$BuiltExe = Join-Path $ProjectRoot "target\release\WinFlow.exe"
if (-not (Test-Path $BuiltExe)) { throw "WinFlow.exe missing at $BuiltExe" }

$Wv2Dll = Get-ChildItem (Join-Path $ProjectRoot "target\release\build") -Recurse -Filter "WebView2Loader.dll" |
  Where-Object { $_.Directory.Name -eq "x64" } |
  Sort-Object LastWriteTime -Descending |
  Select-Object -First 1
if (-not $Wv2Dll) { throw "WebView2Loader.dll (x64) not found in target\release\build" }

$OrtDll = $null
if ($env:ORT_DYLIB_PATH -and (Test-Path $env:ORT_DYLIB_PATH)) {
  $OrtDll = $env:ORT_DYLIB_PATH
} elseif (Test-Path (Join-Path $ProjectRoot "assets\onnxruntime\onnxruntime.dll")) {
  $OrtDll = Join-Path $ProjectRoot "assets\onnxruntime\onnxruntime.dll"
} elseif (Test-Path (Join-Path $ProjectRoot ".venv\Lib\site-packages\onnxruntime\capi\onnxruntime.dll")) {
  $OrtDll = Join-Path $ProjectRoot ".venv\Lib\site-packages\onnxruntime\capi\onnxruntime.dll"
} else {
  Write-Host "      Downloading official Microsoft onnxruntime-win-x64 DLL..."
  $OrtCacheDir = Join-Path $ProjectRoot "assets\onnxruntime"
  New-Item -ItemType Directory -Path $OrtCacheDir -Force | Out-Null
  $OrtZip = Join-Path $OrtCacheDir "ort.zip"
  [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
  Invoke-WebRequest -Uri "https://github.com/microsoft/onnxruntime/releases/download/v1.22.0/onnxruntime-win-x64-1.22.0.zip" -OutFile $OrtZip -UseBasicParsing
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $zip = [System.IO.Compression.ZipFile]::OpenRead($OrtZip)
  try {
    $entry = $zip.Entries | Where-Object { $_.FullName -like "*/lib/onnxruntime.dll" } | Select-Object -First 1
    $destDll = Join-Path $OrtCacheDir "onnxruntime.dll"
    [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $destDll, $true)
    $OrtDll = $destDll
  } finally {
    $zip.Dispose()
    Remove-Item $OrtZip -Force -ErrorAction SilentlyContinue
  }
}

$AppDist = Join-Path $DistDir "WinFlow"
$TopAssets = Join-Path $AppDist "assets"
New-Item -ItemType Directory -Path $TopAssets -Force | Out-Null
$IcoPath = Join-Path $ProjectRoot "assets\winflow.ico"

Copy-Item $BuiltExe (Join-Path $AppDist "WinFlow.exe") -Force
Copy-Item $Wv2Dll.FullName (Join-Path $AppDist "WebView2Loader.dll") -Force
Copy-Item $OrtDll (Join-Path $AppDist "onnxruntime.dll") -Force
Copy-Item $IcoPath (Join-Path $TopAssets "winflow.ico") -Force
Copy-Item (Join-Path $ProjectRoot "LICENSE") (Join-Path $AppDist "LICENSE.txt") -Force

Get-ChildItem $AppDist -Recurse -File | ForEach-Object { $_.LastWriteTime = Get-Date }

Write-Host ("[2/5] Compiling native 64-bit Uninstall-WinFlow.exe...")
$UninstallExe = Join-Path $AppDist "Uninstall-WinFlow.exe"
& $CscExe /nologo /optimize+ /target:winexe /platform:x64 "/win32icon:$IcoPath" "/out:$UninstallExe" /r:System.dll /r:System.Drawing.dll /r:System.Windows.Forms.dll (Join-Path $ProjectRoot "installer\WinFlowUninstall.cs")
if ($LASTEXITCODE -ne 0) { throw "Failed compiling Uninstall-WinFlow.exe" }

Write-Host "[3/5] Compressing embedded installer payload..."
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$PayloadZip = Join-Path $BuildDir "payload.zip"
$AllFiles = Get-ChildItem $AppDist -Recurse -File | Sort-Object FullName

$fsPayload = [System.IO.File]::Create($PayloadZip)
$zaPayload = New-Object System.IO.Compression.ZipArchive($fsPayload, [System.IO.Compression.ZipArchiveMode]::Create)
try {
  foreach ($f in $AllFiles) {
    $rel = $f.FullName.Substring($AppDist.Length + 1).Replace('\', '/')
    [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zaPayload, $f.FullName, $rel, [System.IO.Compression.CompressionLevel]::Optimal) | Out-Null
  }
} finally {
  $zaPayload.Dispose()
  $fsPayload.Dispose()
}

Write-Host "[4/5] Compiling standalone WinFlow-Setup.exe (Licensed by Piyush Maurya)..."
$SetupExe = Join-Path $ReleaseDir "WinFlow-Setup.exe"
& $CscExe /nologo /optimize+ /target:winexe /platform:x64 "/win32icon:$IcoPath" "/out:$SetupExe" /r:System.dll /r:System.Drawing.dll /r:System.Windows.Forms.dll /r:System.IO.Compression.dll /r:System.IO.Compression.FileSystem.dll "/resource:$PayloadZip,WinFlowPayload.zip" (Join-Path $ProjectRoot "installer\WinFlowSetup.cs")
if ($LASTEXITCODE -ne 0) { throw "Failed compiling WinFlow-Setup.exe" }

Write-Host "[5/5] Creating WinFlow-Portable-x64.zip..."
$PortableZip = Join-Path $ReleaseDir "WinFlow-Portable-x64.zip"
$fsPort = [System.IO.File]::Create($PortableZip)
$zaPort = New-Object System.IO.Compression.ZipArchive($fsPort, [System.IO.Compression.ZipArchiveMode]::Create)
try {
  foreach ($f in $AllFiles) {
    $rel = "WinFlow/" + $f.FullName.Substring($AppDist.Length + 1).Replace('\', '/')
    [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zaPort, $f.FullName, $rel, [System.IO.Compression.CompressionLevel]::Optimal) | Out-Null
  }
} finally {
  $zaPort.Dispose()
  $fsPort.Dispose()
}

Write-Host ("BUILD COMPLETE! WinFlow-Setup.exe: {0:N2} MB | Portable ZIP: {1:N2} MB" -f ((Get-Item $SetupExe).Length / 1MB), ((Get-Item $PortableZip).Length / 1MB))
