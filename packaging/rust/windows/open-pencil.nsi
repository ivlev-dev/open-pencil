Unicode true
!include "MUI2.nsh"

!ifndef APP_VERSION
  !define APP_VERSION "0.1.0"
!endif

!define APP_NAME "OpenPencil"
!define APP_EXE "open-pencil-desktop.exe"

Name "${APP_NAME} ${APP_VERSION}"
OutFile "target\package\OpenPencil-${APP_VERSION}-windows-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\OpenPencil"
InstallDirRegKey HKCU "Software\OpenPencil" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma

!define MUI_ICON "packaging\icons\icon.ico"
!define MUI_UNICON "packaging\icons\icon.ico"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section "Install"
  SetOutPath "$INSTDIR"
  File "target\release\open-pencil-desktop.exe"
  File "target\release\open-pencil.exe"
  File "packaging\icons\icon.ico"
  File "LICENSE"
  WriteRegStr HKCU "Software\OpenPencil" "InstallDir" "$INSTDIR"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateDirectory "$SMPROGRAMS\OpenPencil"
  CreateShortcut "$SMPROGRAMS\OpenPencil\OpenPencil.lnk" "$INSTDIR\${APP_EXE}"
  CreateShortcut "$DESKTOP\OpenPencil.lnk" "$INSTDIR\${APP_EXE}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenPencil" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenPencil" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenPencil" "Publisher" "OpenPencil contributors"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenPencil" "UninstallString" '"$INSTDIR\uninstall.exe"'
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\open-pencil-desktop.exe"
  Delete "$INSTDIR\open-pencil.exe"
  Delete "$INSTDIR\icon.ico"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\OpenPencil\OpenPencil.lnk"
  RMDir "$SMPROGRAMS\OpenPencil"
  Delete "$DESKTOP\OpenPencil.lnk"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenPencil"
  DeleteRegKey HKCU "Software\OpenPencil"
SectionEnd
