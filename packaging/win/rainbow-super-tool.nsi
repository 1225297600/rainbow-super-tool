; Rainbow Super Tool — Windows installer (NSIS 3.x, works with makensis on Linux)
;
; Required defines (pass on the makensis command line):
;   VERSION    0.1.0
;   INPUT_DIR  directory whose contents are installed (rainbow-super-tool.exe, rbt.exe, plugins\...)
;   OUTFILE    output setup exe path
;   ICON       rainbow.ico path
;   LOGO_NSH   optional path to a .nsh defining LOGOTXT (logo lines with $\r$\n) for the finish page

Unicode true
!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

!ifdef LOGO_NSH
  !include "${LOGO_NSH}"
!endif

!ifndef VERSION
  !define VERSION "0.1.0"
!endif
!ifndef INPUT_DIR
  !error "INPUT_DIR is not defined"
!endif
!ifndef OUTFILE
  !define OUTFILE "rainbow-super-tool-setup.exe"
!endif
!ifndef ICON
  !define ICON "rainbow.ico"
!endif
!ifndef LOGOTXT
  !define LOGOTXT "zzzzzzzz"
!endif

!define APP_NAME "Rainbow Super Tool"
!define APP_PUBLISHER "zzl+why"
!define APP_URL "https://github.com/1225297600/rainbow-super-tool"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\RainbowSuperTool"

Name "${APP_NAME} ${VERSION}"
OutFile "${OUTFILE}"
InstallDir "$PROGRAMFILES64\${APP_NAME}"
InstallDirRegKey HKLM "Software\RainbowSuperTool" "InstallDir"
RequestExecutionLevel admin
SetCompressor /SOLID lzma

Icon "${ICON}"
UninstallIcon "${ICON}"
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "CompanyName" "${APP_PUBLISHER}"
VIAddVersionKey "LegalCopyright" "${APP_PUBLISHER}"
VIAddVersionKey "FileDescription" "${APP_NAME} installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
Page custom FinishPage
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

!macro MakeLogoText
!macroend

Function FinishPage
  !insertmacro MUI_HEADER_TEXT "Installation complete" "${APP_NAME} ${VERSION} — ${APP_PUBLISHER}"
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateLabel} 0 0 100% 10u "${APP_NAME} ${VERSION} installed successfully."
  Pop $0
  CreateFont $R0 "Consolas" 10
  ${NSD_CreateLabel} 0 14u 100% 100u "${LOGOTXT}"
  Pop $R1
  ; replace | with real newlines in the static text
  SendMessage $R1 ${WM_SETFONT} $R0 1
  ${NSD_CreateLabel} 0 112u 100% 24u "Author: ${APP_PUBLISHER}$\r$\n${APP_URL}$\r$\nCLI: rbt.exe (run it from cmd / PowerShell)"
  Pop $0
  nsDialogs::Show
FunctionEnd

Section "Install"
  SetOutPath "$INSTDIR"
  File /r "${INPUT_DIR}\*.*"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKLM "Software\RainbowSuperTool" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayName" "${APP_NAME} ${VERSION}"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINST_KEY}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\rainbow-super-tool.exe"
  WriteRegStr HKLM "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINST_KEY}" "URLInfoAbout" "${APP_URL}"
  WriteRegStr HKLM "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKLM "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINST_KEY}" "NoRepair" 1

  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\rainbow-super-tool.exe" "" "$INSTDIR\rainbow-super-tool.exe" 0
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\rbt (CLI).lnk" "$INSTDIR\rbt.exe" "" "$INSTDIR\rbt.exe" 0
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\Uninstall.lnk" "$INSTDIR\uninstall.exe"
  CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\rainbow-super-tool.exe" "" "$INSTDIR\rainbow-super-tool.exe" 0

  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKLM "${UNINST_KEY}" "EstimatedSize" $0
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\rainbow-super-tool.exe"
  Delete "$INSTDIR\rbt.exe"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\LICENSE"
  RMDir /r "$INSTDIR\plugins"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\rbt (CLI).lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Uninstall.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"
  Delete "$DESKTOP\${APP_NAME}.lnk"

  DeleteRegKey HKLM "${UNINST_KEY}"
  DeleteRegKey HKLM "Software\RainbowSuperTool"
SectionEnd
