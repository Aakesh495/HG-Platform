; HG-Launcher NSIS Installer Script (Windows 11 x64)
Unicode true

!include "MUI2.nsh"
!include "x64.nsh"

!define APP_NAME "HG-Launcher"
!define APP_VERSION "1.1.0"
!define APP_PUBLISHER "HATTODI"
!define APP_EXE "HG-Launcher.exe"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"

Name "${APP_NAME}"
Caption "${APP_NAME} Setup"
OutFile "..\release\HG-Launcher-Setup.exe"
InstallDir "$LOCALAPPDATA\Programs\${APP_NAME}"
InstallDirRegKey HKCU "Software\${APP_NAME}" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ShowInstDetails show
ShowUnInstDetails show

!define MUI_ICON "..\build\icon.ico"
!define MUI_UNICON "..\build\icon.ico"
!define MUI_ABORTWARNING

!define MUI_WELCOMEPAGE_TITLE "Welcome to HG-Launcher Setup"
!define MUI_WELCOMEPAGE_TEXT "This wizard will install HG-Launcher ${APP_VERSION} (Crafted by HATTODI) on your Windows 11 PC.$\r$\n$\r$\n• Official Microsoft & Local Offline Profiles$\r$\n• HG 3-Tier Performance Engine — Developed by HATTODI$\r$\n• Modrinth, Fabric, Quilt, Forge & NeoForge Management$\r$\n• Live Multiplayer Server Status & Quick Play$\r$\n$\r$\nExisting profiles and settings in %APPDATA%\HG-Launcher are preserved."

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES

!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Launch HG-Launcher"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

VIProductVersion "1.1.0.0"
VIAddVersionKey /LANG=${LANG_ENGLISH} "ProductName" "HG-Launcher"
VIAddVersionKey /LANG=${LANG_ENGLISH} "CompanyName" "HATTODI"
VIAddVersionKey /LANG=${LANG_ENGLISH} "FileDescription" "HG-Launcher Setup Wizard — Developed by HATTODI"
VIAddVersionKey /LANG=${LANG_ENGLISH} "FileVersion" "1.1.0.0"
VIAddVersionKey /LANG=${LANG_ENGLISH} "ProductVersion" "1.1.0.0"
VIAddVersionKey /LANG=${LANG_ENGLISH} "LegalCopyright" "© 2026 HATTODI. All Rights Reserved."

Section "HG-Launcher (Required)" SecMain
  SectionIn RO
  ${If} ${RunningX64}
    SetRegView 64
  ${EndIf}

  SetOutPath "$INSTDIR"
  File /r "..\release\win-unpacked\*.*"

  WriteUninstaller "$INSTDIR\Uninstall HG-Launcher.exe"

  ; Start Menu Shortcuts
  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk" "$INSTDIR\Uninstall HG-Launcher.exe"

  ; Desktop Shortcut
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0

  ; Registry & Add/Remove Programs
  WriteRegStr HKCU "Software\${APP_NAME}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Classes\hglauncher" "" "URL:HG-Launcher Protocol"
  WriteRegStr HKCU "Software\Classes\hglauncher" "URL Protocol" ""

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall HG-Launcher.exe"'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"

  RMDir /r "$INSTDIR\locales"
  RMDir /r "$INSTDIR\resources"
  Delete "$INSTDIR\*.dll"
  Delete "$INSTDIR\*.pak"
  Delete "$INSTDIR\*.dat"
  Delete "$INSTDIR\*.bin"
  Delete "$INSTDIR\*.json"
  Delete "$INSTDIR\*.txt"
  Delete "$INSTDIR\*.html"
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\Uninstall HG-Launcher.exe"
  RMDir "$INSTDIR"

  DeleteRegKey HKCU "Software\Classes\hglauncher"
  DeleteRegKey HKCU "Software\${APP_NAME}"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
