param(
    [Parameter(Mandatory = $false)]
    [string]$Version = "1.1.0",
    [Parameter(Mandatory = $false)]
    [string]$TargetDir = "target\release",
    [Parameter(Mandatory = $false)]
    [string]$OutputRoot = "dist"
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$ReleaseName = "HG-Platform-v$Version"
$StageDir = Join-Path (Join-Path $RepoRoot $OutputRoot) $ReleaseName

$LauncherExe = Join-Path (Join-Path $RepoRoot $TargetDir) "HG-Launcher-Rust.exe"
$NativeExe = Join-Path (Join-Path $RepoRoot $TargetDir) "hg-native.exe"
if (-not (Test-Path $LauncherExe)) { throw "Missing launcher binary: $LauncherExe" }
if (-not (Test-Path $NativeExe)) { throw "Missing native runtime binary: $NativeExe" }

# Preserve existing staged directory only after verifying new build completes cleanly
$TempStage = "$StageDir.staging"
if (Test-Path $TempStage) { Remove-Item -Recurse -Force $TempStage }
New-Item -ItemType Directory -Force -Path $TempStage | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $TempStage "config") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $TempStage "LICENSES") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $TempStage "docs\licensing") | Out-Null

# Copy executables (no .pdb, .d, temp files, or dev tools)
Copy-Item -Path $LauncherExe -Destination (Join-Path $TempStage "HG-Launcher-Rust.exe")
Copy-Item -Path $NativeExe -Destination (Join-Path $TempStage "hg-native.exe")

# Copy default config template and installer scripts
Copy-Item -Path (Join-Path $PSScriptRoot "config\default-runtime.json") -Destination (Join-Path $TempStage "config\default-runtime.json")
Copy-Item -Path (Join-Path $PSScriptRoot "Install-HG-Platform.ps1") -Destination (Join-Path $TempStage "Install-HG-Platform.ps1")
Copy-Item -Path (Join-Path $PSScriptRoot "Uninstall-HG-Platform.ps1") -Destination (Join-Path $TempStage "Uninstall-HG-Platform.ps1")

# Copy required licenses and third-party notices
Copy-Item -Path (Join-Path $RepoRoot "LICENSES\*") -Destination (Join-Path $TempStage "LICENSES") -Recurse
Copy-Item -Path (Join-Path $RepoRoot "docs\licensing\*") -Destination (Join-Path $TempStage "docs\licensing") -Recurse

# Compute SHA-256 manifest of every packaged file (excluding the manifest itself)
$Files = Get-ChildItem -Path $TempStage -Recurse -File | Sort-Object FullName
$Entries = foreach ($f in $Files) {
    $Rel = $f.FullName.Substring($TempStage.Length + 1).Replace('\', '/')
    $Hash = (Get-FileHash -Path $f.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    [ordered]@{
        path = $Rel
        bytes = $f.Length
        sha256 = $Hash
    }
}

$Manifest = [ordered]@{
    product = "HG Platform"
    version = $Version
    architecture = "x86_64-pc-windows-gnu"
    createdUtc = (Get-Date).ToUniversalTime().ToString("o")
    binaries = [ordered]@{
        launcher = "HG-Launcher-Rust.exe"
        nativeRuntime = "hg-native.exe"
    }
    signingStatus = "unsigned-local-build (requires Authenticode/EV cert before public release)"
    legalStatus = "human legal review required prior to public binary redistribution"
    files = $Entries
}
$ManifestJson = $Manifest | ConvertTo-Json -Depth 6
[System.IO.File]::WriteAllText((Join-Path $TempStage "release-manifest.json"), $ManifestJson, [System.Text.UTF8Encoding]::new($false))

# Atomic swap into final release directory (never destroys previous release before staging finishes)
$BackupDir = "$StageDir.prev"
if (Test-Path $BackupDir) { Remove-Item -Recurse -Force $BackupDir }
if (Test-Path $StageDir) { Rename-Item -Path $StageDir -NewName (Split-Path $BackupDir -Leaf) }
Rename-Item -Path $TempStage -NewName $ReleaseName
if (Test-Path $BackupDir) { Remove-Item -Recurse -Force $BackupDir }

$ZipPath = Join-Path (Join-Path $RepoRoot $OutputRoot) "$ReleaseName-windows-x64.zip"
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
Compress-Archive -Path "$StageDir\*" -DestinationPath $ZipPath -CompressionLevel Optimal

Write-Output "Packaged: $StageDir"
Write-Output "Archive:  $ZipPath ($((Get-Item $ZipPath).Length) bytes)"
