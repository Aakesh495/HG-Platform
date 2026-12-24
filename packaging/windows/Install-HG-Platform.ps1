param(
    [Parameter(Mandatory = $false)]
    [string]$SourceDir = $PSScriptRoot,
    [Parameter(Mandatory = $false)]
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "Programs\HG-Platform")
)

$ErrorActionPreference = "Stop"

$ManifestPath = Join-Path $SourceDir "release-manifest.json"
if (-not (Test-Path $ManifestPath)) {
    throw "Missing release-manifest.json in $SourceDir"
}

$Manifest = Get-Content -Raw -Path $ManifestPath | ConvertFrom-Json
# Verify every file hash BEFORE touching the install directory (fail-closed)
foreach ($entry in $Manifest.files) {
    $srcFile = Join-Path $SourceDir ($entry.path.Replace('/', '\'))
    if (-not (Test-Path $srcFile)) {
        throw "Integrity check failed: missing $($entry.path)"
    }
    $actual = (Get-FileHash -Path $srcFile -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $entry.sha256) {
        throw "Integrity check failed for $($entry.path): expected $($entry.sha256), got $actual"
    }
}

# Install/upgrade strictly inside $InstallDir; NEVER touches %APPDATA%\HG-Launcher or .minecraft
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
foreach ($entry in $Manifest.files) {
    $srcFile = Join-Path $SourceDir ($entry.path.Replace('/', '\'))
    $dstFile = Join-Path $InstallDir ($entry.path.Replace('/', '\'))
    $dstParent = Split-Path -Parent $dstFile
    New-Item -ItemType Directory -Force -Path $dstParent | Out-Null
    Copy-Item -Path $srcFile -Destination $dstFile -Force
}
Copy-Item -Path $ManifestPath -Destination (Join-Path $InstallDir "release-manifest.json") -Force
Write-Output "Installed HG Platform v$($Manifest.version) to $InstallDir (user data preserved)."
