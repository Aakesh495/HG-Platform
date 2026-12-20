!macro customHeader
  !define MUI_WELCOMEPAGE_TITLE "Welcome to HG-Launcher Setup"
  !define MUI_WELCOMEPAGE_TEXT "This wizard will install HG-Launcher (Crafted by HATTODI) on your Windows 11 PC.$\r$\n$\r$\nFeatures:$\r$\n• Official Microsoft & Local Offline Profiles$\r$\n• HG Smart Performance Engine — Developed by HATTODI$\r$\n• Modrinth, Fabric, Quilt, Forge & NeoForge Management$\r$\n• Live Multiplayer Server Status & Quick Play$\r$\n$\r$\nYour user profiles and settings in %APPDATA%\\HG-Launcher are preserved across updates."
!macroend

!macro customInstall
  ; Register custom URI protocol hglauncher:// if desired
  WriteRegStr HKCU "Software\Classes\hglauncher" "" "URL:HG-Launcher Protocol"
  WriteRegStr HKCU "Software\Classes\hglauncher" "URL Protocol" ""
!macroend

!macro customUnInstall
  DeleteRegKey HKCU "Software\Classes\hglauncher"
!macroend
