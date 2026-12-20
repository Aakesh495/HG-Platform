!include "MUI2.nsh"

Name "HG-Launcher"
OutFile "..\release\HG-Launcher-Setup.exe"
InstallDir "$LOCALAPPDATA\Programs\HG-Launcher"
InstallDirRegKey HKCU "Software\HG-Launcher" "InstallDir"
RequestExecutionLevel user

!define MUI_ICON "..\build\icon.ico"
!define MUI_UNICON "..\build\icon.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "..\build\installer-sidebar.bmp"
!define MUI_UNWELCOMEFINISHPAGE_BITMAP "..\build\installer-sidebar.bmp"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_BITMAP "..\build\installer-header.bmp"
!define MUI_HEADERIMAGE_RIGHT
!define MUI_ABORTWARNING

!define MUI_WELCOMEPAGE_TITLE "Welcome to HG-Launcher — Rust Edition"
!define MUI_WELCOMEPAGE_TEXT "This wizard installs HG-Launcher v1.1.0 (100% Native Rust Edition, Crafted by HATTODI) on your PC.$\r$\n$\r$\n• Electric-Blue Hexagonal HG Brand Identity & Premium UI$\r$\n• Vanilla, Fabric, Quilt, Forge & NeoForge Support$\r$\n• Modrinth & CurseForge Marketplace + 3D Skin Studio$\r$\n• Hardware-Aware Performance Center & Game Doctor$\r$\n$\r$\nYour existing profiles and settings in %APPDATA%\HG-Launcher are preserved."

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\HG-Launcher-Rust.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Launch HG-Launcher"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Section "HG-Launcher (100% Native Rust)" SecMain
  SetOutPath "$INSTDIR"

  ; Remove legacy Electron/Chromium runtime files on upgrade
  Delete "$INSTDIR\HG-Launcher.exe"
  Delete "$INSTDIR\Uninstall HG-Launcher.exe"
  Delete "$INSTDIR\chrome_100_percent.pak"
  Delete "$INSTDIR\chrome_200_percent.pak"
  Delete "$INSTDIR\d3dcompiler_47.dll"
  Delete "$INSTDIR\ffmpeg.dll"
  Delete "$INSTDIR\icudtl.dat"
  Delete "$INSTDIR\libEGL.dll"
  Delete "$INSTDIR\libGLESv2.dll"
  Delete "$INSTDIR\LICENSE.electron.txt"
  Delete "$INSTDIR\LICENSES.chromium.html"
  Delete "$INSTDIR\resources.pak"
  Delete "$INSTDIR\snapshot_blob.bin"
  Delete "$INSTDIR\v8_context_snapshot.bin"
  Delete "$INSTDIR\vk_swiftshader.dll"
  Delete "$INSTDIR\vk_swiftshader_icd.json"
  Delete "$INSTDIR\vulkan-1.dll"
  RMDir /r "$INSTDIR\locales"
  RMDir /r "$INSTDIR\resources"

  File "..\release\HG-Launcher-Rust.exe"
  File "..\build\icon.ico"

  ; Shortcuts
  CreateDirectory "$SMPROGRAMS\HG-Launcher"
  CreateShortcut "$SMPROGRAMS\HG-Launcher\HG-Launcher.lnk" "$INSTDIR\HG-Launcher-Rust.exe" "" "$INSTDIR\icon.ico"
  CreateShortcut "$DESKTOP\HG-Launcher.lnk" "$INSTDIR\HG-Launcher-Rust.exe" "" "$INSTDIR\icon.ico"

  ; Uninstaller & Add/Remove Programs entry (preserves %APPDATA%\HG-Launcher user data)
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\HG-Launcher" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\HG-Launcher" "DisplayName" "HG-Launcher (Rust)"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\HG-Launcher" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\HG-Launcher" "DisplayIcon" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\HG-Launcher" "Publisher" "HATTODI"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\HG-Launcher" "DisplayVersion" "1.1.0"
SectionEnd

Section "Uninstall"
  Delete "$DESKTOP\HG-Launcher.lnk"
  Delete "$SMPROGRAMS\HG-Launcher\HG-Launcher.lnk"
  RMDir "$SMPROGRAMS\HG-Launcher"
  Delete "$INSTDIR\HG-Launcher-Rust.exe"
  Delete "$INSTDIR\icon.ico"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\HG-Launcher"
  DeleteRegKey HKCU "Software\HG-Launcher"
SectionEnd
