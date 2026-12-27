; NSIS Installer Script for JavDB Desktop (built by scripts\build_installer.ps1)
!ifndef VERSION
  !define VERSION "1.0.0"
!endif
!ifndef OUT_EXE
  !define OUT_EXE "javdb-desktop-v${VERSION}-setup.exe"
!endif
!ifndef INSTALL_THIRD_PARTY
  !define INSTALL_THIRD_PARTY "THIRD_PARTY_NOTICES.txt"
!endif

Unicode True
Name "JavDB Desktop"
BrandingText "JavDB Desktop v${VERSION} 安装程序"
OutFile "${OUT_EXE}"
InstallDir "$LOCALAPPDATA\Programs\JavDBDesktop"
InstallDirRegKey HKCU "Software\JavDBDesktop" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "JavDB Desktop"
VIAddVersionKey "CompanyName" "JavDB Desktop Contributors"
VIAddVersionKey "LegalCopyright" "MIT License"
VIAddVersionKey "FileDescription" "JavDB Desktop 安装程序"
VIAddVersionKey "FileVersion" "${VERSION}"

!include "MUI2.nsh"
!define MUI_ICON "assets\icon.ico"
!define MUI_UNICON "assets\icon.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\javdb-desktop.exe"
!define MUI_FINISHPAGE_RUN_TEXT "立即启动 JavDB Desktop"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${INSTALL_LICENSE}"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_WELCOME
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH

!insertmacro MUI_LANGUAGE "SimpChinese"

!include "LogicLib.nsh"
!include "FileFunc.nsh"
!insertmacro GetParameters
!insertmacro GetOptions

Function StopRunningApp
  nsExec::ExecToStack 'taskkill /IM javdb-desktop.exe /T /F'
  Pop $0
  Pop $1
  Sleep 600
FunctionEnd

Function .onInit
  Call StopRunningApp
FunctionEnd

Function un.StopRunningAppFn
  nsExec::ExecToStack 'taskkill /IM javdb-desktop.exe /T /F'
  Pop $0
  Pop $1
  Sleep 500
FunctionEnd

Function un.onInit
  Call un.StopRunningAppFn
FunctionEnd

Section "JavDB Desktop 主程序（必需）" SecMain
  SectionIn RO
  Call StopRunningApp
  SetOutPath "$INSTDIR"
  File /oname=javdb-desktop.exe "${INSTALL_EXE}"
  File /oname=README.md "${INSTALL_README}"
  File /oname=LICENSE.txt "${INSTALL_LICENSE}"
  File /oname=THIRD_PARTY_NOTICES.txt "${INSTALL_THIRD_PARTY}"

  CreateDirectory "$SMPROGRAMS\JavDB Desktop"
  CreateShortcut "$SMPROGRAMS\JavDB Desktop\JavDB Desktop.lnk" "$INSTDIR\javdb-desktop.exe" "" "$INSTDIR\javdb-desktop.exe" 0
  CreateShortcut "$SMPROGRAMS\JavDB Desktop\卸载 JavDB Desktop.lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\uninstall.exe" 0

  WriteRegStr HKCU "Software\JavDBDesktop" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JavDBDesktop" "DisplayName" "JavDB Desktop"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JavDBDesktop" "Publisher" "JavDB Desktop Contributors"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JavDBDesktop" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JavDBDesktop" "DisplayIcon" "$INSTDIR\javdb-desktop.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JavDBDesktop" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JavDBDesktop" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JavDBDesktop" "EstimatedSize" 16000
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JavDBDesktop" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JavDBDesktop" "NoRepair" 1
  WriteUninstaller "$INSTDIR\uninstall.exe"
SectionEnd

Section "创建桌面快捷方式（推荐）" SecDesktop
  CreateShortcut "$DESKTOP\JavDB Desktop.lnk" "$INSTDIR\javdb-desktop.exe" "" "$INSTDIR\javdb-desktop.exe" 0
SectionEnd

Section /o "将 JavDB Desktop 设为磁力链接默认打开方式" SecMagnet
  ; 默认不选中，避免覆盖用户已有的迅雷 / qBittorrent 默认磁链关联
  WriteRegStr HKCU "Software\Classes\magnet" "" "URL:Magnet Protocol"
  WriteRegStr HKCU "Software\Classes\magnet" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\magnet\shell\open\command" "" '"$INSTDIR\javdb-desktop.exe" "%1"'
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecMain} "安装 JavDB Desktop 主程序、开始菜单项与卸载程序（必需）。"
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "在桌面创建一个快捷方式（默认勾选，可取消）。"
  !insertmacro MUI_DESCRIPTION_TEXT ${SecMagnet} "可选：接管 magnet: 协议（默认不勾选，避免覆盖你正在使用的下载器）。"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  Call un.StopRunningAppFn
  Delete "$INSTDIR\javdb-desktop.exe"
  Delete "$INSTDIR\javdb-desktop.exe.bak"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD_PARTY_NOTICES.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\JavDB Desktop\JavDB Desktop.lnk"
  Delete "$SMPROGRAMS\JavDB Desktop\卸载 JavDB Desktop.lnk"
  RMDir "$SMPROGRAMS\JavDB Desktop"
  Delete "$DESKTOP\JavDB Desktop.lnk"

  ; 清理开机自启（若指向本安装目录）
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "JavDBDesktop"
  StrCmp $0 "" skip_autostart_reg
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "JavDBDesktop"
  skip_autostart_reg:

  ; 仅当 magnet 关联仍指向本安装目录时才清理
  ReadRegStr $0 HKCU "Software\Classes\magnet\shell\open\command" ""
  StrCmp $0 '"$INSTDIR\javdb-desktop.exe" "%1"' 0 skip_magnet_reg
    DeleteRegKey HKCU "Software\Classes\magnet"
  skip_magnet_reg:

  DeleteRegKey HKCU "Software\JavDBDesktop"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JavDBDesktop"

  ; 个人数据（Cookie/收藏/SQLite 索引）默认保留；可通过复选框或 /DELETEUSERDATA 参数删除
  ${If} ${Silent}
    ${GetParameters} $0
    ClearErrors
    ${GetOptions} $0 "/DELETEUSERDATA" $1
    ${IfNot} ${Errors}
      RMDir /r "$APPDATA\JavDBDesktop"
    ${EndIf}
  ${Else}
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "是否同时删除本机的个人数据（收藏的 Cookie、浏览历史、下载与索引数据库）？$\r$\n$\r$\n选择「否」将保留数据，方便下次重装继续使用（默认）。" IDNO keep_user_data
      RMDir /r "$APPDATA\JavDBDesktop"
    keep_user_data:
  ${EndIf}
SectionEnd
