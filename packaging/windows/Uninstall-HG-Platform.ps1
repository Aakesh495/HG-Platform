param(
    [Parameter(Mandatory = $false)]
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "Programs\HG-Platform")
)

$ErrorActionPreference = "Stop"

# Remove strictly the installed program directory; NEVER removes %APPDATA%\HG-Launcher or Minecraft data.
if (-not (Test-Path $InstallDir)) {
    Write-Output "Nothing to uninstall at $InstallDir"
    exit 0
}
$ManifestPath = Join-Path $InstallDir "release-manifest.json"
if (-not (Test-Path $ManifestPath)) {
    throw "Refusing to remove ${InstallDir}: missing release-manifest.json safety marker"
}
Remove-Item -Recurse -Force -Path $InstallDir
Write-Output "Uninstalled HG Platform from $InstallDir (user data, Minecraft installs, and launcher databases preserved)."
