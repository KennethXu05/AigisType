Unicode true
RequestExecutionLevel user
ManifestSupportedOS all
!include "MUI2.nsh"
!include "x64.nsh"
!include "WinVer.nsh"
!define REGKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\AigisType"
!getdllversion "${SOURCE}\AigisType.exe" ProductVer_
Name "AigisType ${VERSION} beta"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\AigisType"
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "AigisType"
VIAddVersionKey "FileDescription" "AigisType Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "AigisType contributors"
!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\AigisType.exe"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"
LangString busy ${LANG_ENGLISH} "Exit all AigisType instances and check the installation folder before retrying."
LangString busy ${LANG_SIMPCHINESE} "请从托盘退出所有 AigisType 实例，检查安装目录后重试。"
LangString invalid ${LANG_ENGLISH} "Requires Windows 11 x64. Downgrades and overwriting a portable copy are blocked."
LangString invalid ${LANG_SIMPCHINESE} "需要 Windows 11 x64。无法降级或覆盖便携版。"

!macro CheckClosed
  ${If} ${FileExists} "$INSTDIR\AigisType.exe"
    System::Call 'kernel32::CreateFileW(w "$INSTDIR\AigisType.exe", i 0x40000000, i 0, p 0, i 3, i 0, p 0) p.r0'
    ${If} $0 == -1
      MessageBox MB_OK|MB_ICONSTOP "$(busy)" /SD IDOK
      SetErrorLevel 2
      Abort
    ${EndIf}
    System::Call 'kernel32::CloseHandle(p r0)'
  ${EndIf}
!macroend

Section "AigisType"
  SetShellVarContext current
  SetRegView 64
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\AigisType"
  ${IfNot} ${IsNativeAMD64}
  ${OrIfNot} ${AtLeastWin11}
    Goto invalidSetup
  ${EndIf}
  IfFileExists "$INSTDIR\installed.flag" existing
  IfFileExists "$INSTDIR\*.*" invalidSetup install
  existing:
  IfFileExists "$INSTDIR\AigisType.exe" 0 install
  ClearErrors
  GetDLLVersion "$INSTDIR\AigisType.exe" $1 $2
  IfErrors invalidSetup
  ; GetDLLVersion returns packed DWORDs, !getdllversion defines four WORDs.
  IntOp $3 ${ProductVer_1} << 16
  IntOp $3 $3 | ${ProductVer_2}
  IntOp $4 ${ProductVer_3} << 16
  IntOp $4 $4 | ${ProductVer_4}
  IntCmpU $1 $3 0 install invalidSetup
  IntCmpU $2 $4 install install invalidSetup
  invalidSetup:
    MessageBox MB_ICONSTOP|MB_OK "$(invalid)" /SD IDOK
    SetErrorLevel 3
    Abort
  install:
  !insertmacro CheckClosed
  SetOutPath "$INSTDIR"
  SetOverwrite on
  File "${SOURCE}\libsodium.dll"
  File "${SOURCE}\WebView2Loader.dll"
  File "${SOURCE}\THIRD-PARTY.md"
  File "${SOURCE}\QQ试用步骤.md"
  File "${SOURCE}\AigisType.exe"
  FileOpen $0 "$INSTDIR\installed.flag" w
  FileWrite $0 "AigisType"
  FileClose $0
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\AigisType.lnk" "$INSTDIR\AigisType.exe"
  WriteRegStr HKCU "${REGKEY}" "DisplayName" "AigisType (beta)"
  WriteRegStr HKCU "${REGKEY}" "DisplayIcon" "$INSTDIR\AigisType.exe"
  WriteRegStr HKCU "${REGKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${REGKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${REGKEY}" "UninstallString" '$\"$INSTDIR\Uninstall.exe$\"'
  WriteRegDWORD HKCU "${REGKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${REGKEY}" "NoRepair" 1
  IfErrors 0 done
    SetErrorLevel 4
    Abort
  done:
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  SetRegView 64
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\AigisType"
  IfFileExists "$INSTDIR\installed.flag" +2
    Abort
  !insertmacro CheckClosed
  Delete "$INSTDIR\AigisType.exe"
  Delete "$INSTDIR\libsodium.dll"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\QQ试用步骤.md"
  Delete "$INSTDIR\THIRD-PARTY.md"
  Delete "$INSTDIR\installed.flag"
  Delete "$INSTDIR\Uninstall.exe"
  Delete "$SMPROGRAMS\AigisType.lnk"
  DeleteRegKey HKCU "${REGKEY}"
  RMDir "$INSTDIR"
SectionEnd
