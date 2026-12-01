Unicode true
RequestExecutionLevel user

!include "MUI2.nsh"
!include "x64.nsh"

!ifndef CLIENT
  !error "Set CLIENT to the path to the compiled Windows client"
!endif
!ifndef OUTPUT
  !define OUTPUT "ClipBridge-Setup.exe"
!endif

Name "ClipBridge"
OutFile "${OUTPUT}"
!ifdef VERSION
  VIProductVersion "${VERSION}.0"
  VIAddVersionKey /LANG=2052 "ProductName" "ClipBridge"
  VIAddVersionKey /LANG=2052 "FileDescription" "ClipBridge 安装程序"
  VIAddVersionKey /LANG=2052 "FileVersion" "${VERSION}"
  VIAddVersionKey /LANG=2052 "ProductVersion" "${VERSION}"
  VIAddVersionKey /LANG=2052 "LegalCopyright" "ClipBridge contributors"
!endif
InstallDir "$LOCALAPPDATA\Programs\ClipBridge"
InstallDirRegKey HKCU "Software\ClipBridge" "InstallDir"
BrandingText "ClipBridge"
SetCompressor /SOLID lzma

!define MUI_ICON "..\assets\clipbridge.ico"
!define MUI_UNICON "..\assets\clipbridge.ico"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_RIGHT
!define MUI_HEADERIMAGE_BITMAP "..\assets\header.bmp"
!define MUI_WELCOMEFINISHPAGE_BITMAP "..\assets\wizard.bmp"
!define MUI_WELCOMEPAGE_TITLE "安装 ClipBridge"
!define MUI_WELCOMEPAGE_TEXT "ClipBridge 让两台电脑共享剪贴板，也能发送文件。$\r$\n$\r$\n首次使用时，在两台电脑上填写同一个中转地址，再用 6 位数字完成配对。之后会自动重连。$\r$\n$\r$\n点击「下一步」选择安装位置。"
!define MUI_FINISHPAGE_TITLE "ClipBridge 已安装"
!define MUI_FINISHPAGE_TEXT "打开 ClipBridge 连接两台电脑。同步状态、剪贴板历史和发送文件功能都可以从系统托盘访问。"
!define MUI_FINISHPAGE_RUN "$INSTDIR\ClipBridge.exe"
!define MUI_FINISHPAGE_RUN_TEXT "打开 ClipBridge"
!define MUI_ABORTWARNING

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\ClipBridge"

Function .onInit
    ${IfNot} ${RunningX64}
        MessageBox MB_OK|MB_ICONSTOP "此安装包需要 x64 Windows。"
        Abort
    ${EndIf}
FunctionEnd

!macro EnsureClientClosed
    System::Call 'kernel32::OpenMutexW(i 0x100000, i 0, w "Local\ClipBridge.Desktop.v1") p .r0'
    ${If} $0 != 0
        System::Call 'kernel32::CloseHandle(p r0)'
        MessageBox MB_OK|MB_ICONEXCLAMATION "请从托盘退出 ClipBridge，再继续。"
        Abort
    ${EndIf}
!macroend

Section "ClipBridge"
    !insertmacro EnsureClientClosed
    SetShellVarContext current
    SetOutPath "$INSTDIR"
    File /oname=ClipBridge.exe "${CLIENT}"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    CreateDirectory "$SMPROGRAMS\ClipBridge"
    CreateShortcut "$SMPROGRAMS\ClipBridge\ClipBridge.lnk" "$INSTDIR\ClipBridge.exe"

    WriteRegStr HKCU "Software\ClipBridge" "InstallDir" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "ClipBridge"
    !ifdef VERSION
        WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
    !endif
    WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\ClipBridge.exe"
    WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
    WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
SectionEnd

Section "Uninstall"
    !insertmacro EnsureClientClosed
    SetShellVarContext current
    ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "ClipBridge"
    ${If} $0 == '"$INSTDIR\ClipBridge.exe" --background'
        DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "ClipBridge"
    ${EndIf}
    Delete "$SMPROGRAMS\ClipBridge\ClipBridge.lnk"
    RMDir "$SMPROGRAMS\ClipBridge"
    Delete "$INSTDIR\ClipBridge.exe"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKCU "${UNINSTALL}"
    DeleteRegValue HKCU "Software\ClipBridge" "InstallDir"
    DeleteRegKey /ifempty HKCU "Software\ClipBridge"
SectionEnd
