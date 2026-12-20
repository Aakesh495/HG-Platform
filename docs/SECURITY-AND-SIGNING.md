# Windows Security, Publisher Verification & Authenticode Signing

## Root Cause Diagnosis

1. **Notification 1 (`HG-Launcher-Setup.exe`):**
   - `HG-Launcher-Setup.exe` (NSIS installer) and its embedded `Uninstall HG-Launcher.exe` are **unsigned** (`Status: NotSigned`).
   - Furthermore, the portable `HG-Launcher.exe` (NSIS self-extractor) extracts an unsigned runtime copy + `elevate.exe` into `%TEMP%` at launch.
   - Windows 11 Smart App Control / Application Control (`HKLM\SYSTEM\CurrentControlSet\Control\CI\Policy`) blocks or warns when an unsigned executable or temp-extracted helper has no verified publisher signature.

2. **Notification 2 (`horizon-offline-launcher.exe`):**
   - Refers to a separate existing executable in `%LOCALAPPDATA%\Programs\HorizonOfflineLauncher`, blocked by the exact same Windows publisher-verification check for unsigned setup/uninstaller binaries.

3. **Current Host Environment Check:**
   - `Get-AuthenticodeSignature` confirmed `release/HG-Launcher.exe`, `release/HG-Launcher-Setup.exe`, and `release/win-unpacked/HG-Launcher.exe` are `NotSigned`.
   - `Cert:\CurrentUser\My` and `Cert:\LocalMachine\My` contain **no code-signing certificates**, and `signtool.exe` (Windows 10/11 SDK) is not currently installed on this PC.
   - Therefore, digital signing is **BLOCKED** until a trusted Code Signing Certificate and `signtool.exe` are supplied.

## Required Certificate & Legitimate Signing Setup

- **Do NOT use self-signed certificates or fake publisher metadata** — Windows Smart App Control and SmartScreen reject self-signed certificates.
- **Required Certificate:** An OV or EV Code Signing Certificate issued by a Microsoft-trusted Root CA (e.g., DigiCert, Sectigo, GlobalSign, SSL.com, or **Microsoft Azure Trusted Signing**).
- **Required Tool:** Windows 10/11 SDK (`signtool.exe`).

### Exact Commands to Sign & Verify on Windows 11

```powershell
# 1. Supply credentials securely via environment variables (never hardcode into source)
$env:HG_SIGN_PFX = "C:\path\to\trusted-codesign.pfx"
$env:HG_SIGN_PASSWORD = "your-certificate-password"
$env:HG_SIGN_TIMESTAMP = "http://timestamp.digicert.com"

# Or using a certificate thumbprint in Windows Certificate Store:
# $env:HG_SIGN_THUMBPRINT = "YOUR_CERT_SHA1_THUMBPRINT"

# 2. Build & sign HG-Launcher.exe and HG-Launcher-Setup.exe (SHA-256 + RFC 3161 timestamp)
npm run package:win

# 3. Verify signatures via PowerShell
Get-AuthenticodeSignature release\win-unpacked\HG-Launcher.exe, release\HG-Launcher.exe, release\HG-Launcher-Setup.exe | Format-List Path, Status, SignerCertificate
```

> **SmartScreen Reputation Caveat:** Even after signing with a valid trusted OV certificate, Windows SmartScreen may still show an initial reputation warning on brand-new releases until enough users trust the binary or an EV / Azure Trusted Signing reputation profile builds.
