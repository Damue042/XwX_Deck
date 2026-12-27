Unicode true
RequestExecutionLevel user
ManifestDPIAware true
SetFont "Microsoft YaHei UI" 10
!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "FileFunc.nsh"
!include "WordFunc.nsh"
!include "x64.nsh"
!include "StrFunc.nsh"
${Using:StrFunc} StrRep
Name "XwX Deck"
Caption "XwX Deck 安装程序"
UninstallCaption "XwX Deck 卸载程序"
BrandingText " "
OutFile "@@OUTPUT@@"
@@UNINST_FINALIZE@@
InstallDir "$LOCALAPPDATA\Programs\XwX Deck"
InstallDirRegKey HKCU "Software\XwX Deck\Installation" "Path"
SetCompressor zlib
SetOverwrite on
ShowInstDetails nevershow
ShowUninstDetails nevershow
VIProductVersion "@@VERSION@@.0"
VIAddVersionKey /LANG=1033 "CompanyName" "XwX Deck"
VIAddVersionKey /LANG=1033 "ProductName" "XwX Deck Setup"
VIAddVersionKey /LANG=1033 "InternalName" "XwX-Deck-Setup"
VIAddVersionKey /LANG=1033 "ProductVersion" "@@VERSION@@"
VIAddVersionKey /LANG=1033 "FileVersion" "@@VERSION@@"
VIAddVersionKey /LANG=1033 "FileDescription" "XwX Deck Setup"
VIAddVersionKey /LANG=1033 "OriginalFilename" "XwX-Deck-windows-x64-setup.exe"
VIAddVersionKey /LANG=1033 "InstallScope" "per-user"
VIAddVersionKey /LANG=1033 "LegalCopyright" "Copyright (c) XwX Deck"
!define KEY "Software\XwX Deck\Installation"
!define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\XwX Deck"
!define MUI_ICON "@@ICON@@"
!define MUI_UNICON "@@ICON@@"
!define MUI_BGCOLOR FFFFFF
!define MUI_TEXTCOLOR 191A18
!define MUI_INSTFILESPAGE_PROGRESSBAR smooth
!define MUI_INSTFILESPAGE_HEADER_TEXT "正在$OperationName XwX Deck"
!define MUI_CUSTOMFUNCTION_ABORT Rollback
Page custom InstallPage InstallLeave
!define MUI_PAGE_CUSTOMFUNCTION_SHOW InstallProgress
!insertmacro MUI_PAGE_INSTFILES
Page custom FinishPage FinishLeave
UninstPage custom un.ConfirmPage un.ConfirmLeave
!define MUI_PAGE_CUSTOMFUNCTION_SHOW un.Progress
!insertmacro MUI_UNPAGE_INSTFILES
UninstPage custom un.FinishPage
!insertmacro MUI_LANGUAGE "SimpChinese"

Var Dialog
Var LocationField
Var BrowseButton
Var ErrorLabel
Var ErrorMessage
Var InitError
Var PreviousPath
Var CheckPath
Var CheckOptions
Var RunningVersion
Var RunningPrompt
Var ConfirmCancelled
Var PreviousVersion
Var PreviousHash
Var PreviousSize
Var Stage
Var HadApp
Var HadUninstaller
Var HadShortcut
Var WriteShortcut
Var ShortcutPath
Var ShortcutCheck
Var HadAlternateShortcut
Var HadDesktopShortcut
Var WriteDesktopShortcut
Var LogPath
Var LogHandle
Var Mutex
Var OperationName
Var PilotRoot
Var OwnStaging
Var OwnNewApp
Var OwnNewUninstaller
Var RollbackFailed
Var UninstallMetadataTouched
Var PreviousStartup
Var LegacyInstall
Var LegacyLink
Var PreviousAppId
Var PreviousInstallerType
Var PreviousDisplayName
Var PreviousPublisher
Var PreviousInstallLocation
Var PreviousDisplayIcon
Var PreviousUninstallString
Var PreviousQuietUninstallString
Var StartupMoved
Var DesktopCheck
Var LaunchCheck
Var PurgeDataCheck
Var PurgeUserData
Var PurgeError
Var HelperReady

!macro Log Message
  FileWrite $LogHandle "${Message}$\r$\n"
!macroend

!macro Status Message
  SetDetailsPrint textonly
  DetailPrint "${Message}"
  SetDetailsPrint none
!macroend

!macro BackupUninstallShortcut CheckFlag LinkPath BackupName Had
  StrCpy ${Had} 0
  ClearErrors
  ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" ${CheckFlag} "$INSTDIR\XwX Deck.exe" --shortcut-exact-target' $0
  ${IfNot} ${Errors}
  ${AndIf} $0 == 0
  ${AndIf} ${FileExists} "${LinkPath}"
    CopyFiles /SILENT "${LinkPath}" "$PLUGINSDIR\${BackupName}"
    IfErrors uninstall_failed
    StrCpy ${Had} 1
  ${EndIf}
!macroend

!macro RestoreUninstallShortcut CheckFlag LinkPath BackupName Had
  ${If} ${Had} == 1
    ClearErrors
    ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" ${CheckFlag} "$INSTDIR\XwX Deck.exe" --shortcut-exact-target' $0
    ${IfNot} ${Errors}
    ${AndIf} $0 == 0
      CopyFiles /SILENT "$PLUGINSDIR\${BackupName}" "${LinkPath}"
      IfErrors 0 +2
        StrCpy $RollbackFailed 1
    ${Else}
      !insertmacro Log "保留卸载期间外部修改的快捷方式：${LinkPath}"
    ${EndIf}
  ${EndIf}
!macroend

Function EnsureSetupHelper
  ${If} $HelperReady == 1
    Return
  ${EndIf}
  Push $R9
  StrCpy $R9 $OUTDIR
  SetOutPath "$PLUGINSDIR"
  File /oname=xwx-setup-helper.exe "@@BINARY@@"
  SetOutPath "$R9"
  Pop $R9
  StrCpy $HelperReady 1
FunctionEnd

Function .onInit
  System::Call 'user32::SetThreadDpiAwarenessContext(p -4) p .r0'
  SetAutoClose true
  SetShellVarContext current
  SetRegView 64
  InitPluginsDir
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\app.xwxdeck.desktop.setup") p .r0 ?e'
  Pop $1
  StrCpy $Mutex $0
  ${If} $0 == 0
  ${OrIf} $1 == 183
    SetErrorLevel 2
    Quit
  ${EndIf}
  System::Call 'kernel32::GetCurrentProcessId() i .r0'
  StrCpy $LogPath "$TEMP\XwXDeck-setup-$0.log"
  ${GetParameters} $0
  ; Windows callers quote the whole argument when a path contains spaces.
  ; FileFunc expects quotes around the value instead; preserve the same value.
  ${StrRep} $0 $0 '$\"/PILOTROOT=' '/PILOTROOT=$\"'
  ${StrRep} $0 $0 '$\"/LOG=' '/LOG=$\"'
  ${GetOptions} $0 "/PILOTROOT=" $PilotRoot
  ${GetOptions} $0 "/LOG=" $1
  ${If} $1 != ""
    StrCpy $LogPath $1
  ${EndIf}
  FileOpen $LogHandle $LogPath w
  !insertmacro Log "准备检查已有安装"
  StrCpy $Stage 0
  StrCpy $StartupMoved 0
  StrCpy $HelperReady 0
  SetOutPath "$PLUGINSDIR"
  File /oname=XwXSetupSkin.dll "@@SKIN@@"
  Call ReadInstallation
  !insertmacro Log "安装检查：$OperationName；$INSTDIR；旧版=$LegacyInstall；$ErrorMessage"
  ${IfNot} ${RunningX64}
    StrCpy $ErrorMessage "本安装包需要 64 位 Windows。"
  ${EndIf}
  StrCpy $InitError $ErrorMessage
  ${If} ${Silent}
    Call ValidateTarget
    ${If} $ErrorMessage != ""
      !insertmacro Log "$ErrorMessage"
      SetErrorLevel 2
      Quit
    ${EndIf}
  ${EndIf}
FunctionEnd

Function ReadInstallation
  StrCpy $ErrorMessage ""
  StrCpy $LegacyInstall 0
  StrCpy $OperationName "安装"
  ReadRegStr $PreviousPath HKCU "${KEY}" "Path"
  ReadRegStr $PreviousVersion HKCU "${KEY}" "Version"
  ReadRegStr $PreviousHash HKCU "${KEY}" "BinarySha256"
  ReadRegDWORD $PreviousSize HKCU "${ARP}" "EstimatedSize"
  ReadRegStr $PreviousAppId HKCU "${KEY}" "AppId"
  ReadRegStr $PreviousInstallerType HKCU "${KEY}" "InstallerType"
  ReadRegStr $PreviousDisplayName HKCU "${ARP}" "DisplayName"
  ReadRegStr $PreviousPublisher HKCU "${ARP}" "Publisher"
  ReadRegStr $PreviousInstallLocation HKCU "${ARP}" "InstallLocation"
  ReadRegStr $PreviousDisplayIcon HKCU "${ARP}" "DisplayIcon"
  ReadRegStr $PreviousUninstallString HKCU "${ARP}" "UninstallString"
  ReadRegStr $PreviousQuietUninstallString HKCU "${ARP}" "QuietUninstallString"
  ReadRegStr $PreviousStartup HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "XwX Deck"
  ${If} $PreviousPath != ""
    ReadRegStr $0 HKCU "${KEY}" "InstallerType"
    ReadRegStr $1 HKCU "${KEY}" "AppId"
    ${If} $0 != "nsis-v1"
    ${OrIf} $1 != "app.xwxdeck.desktop"
      Call EnsureSetupHelper
      ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" --check-legacy-setup "$PreviousPath\XwX Deck.exe"' $2
      !insertmacro Log "旧版产品核对结果：$2"
      ${If} $2 == 0
        StrCpy $LegacyInstall 1
        StrCpy $OperationName "升级安装"
      ${EndIf}
    ${Else}
      ${VersionCompare} "@@VERSION@@" $PreviousVersion $0
      StrCpy $OperationName "更新"
      ${If} $0 == 0
        ; Compare the actual installed bytes, not stale registration alone.
        Call EnsureSetupHelper
        ClearErrors
        ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" --check-setup-payload "$PreviousPath\XwX Deck.exe"' $1
        ${IfNot} ${Errors}
        ${AndIf} $1 == 0
          StrCpy $OperationName "重新安装"
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${EndIf}
  StrCpy $InitError $ErrorMessage
FunctionEnd

Function ValidateTarget
  StrCpy $ConfirmCancelled 0
  ${If} $ErrorMessage != ""
    Return
  ${EndIf}
  ${GetRoot} "$INSTDIR" $0
  ${If} $INSTDIR == ""
  ${OrIf} $INSTDIR == $0
  ${OrIf} $INSTDIR == "$0\"
    StrCpy $ErrorMessage "请选择应用的安装文件夹，不能安装在磁盘根目录。"
    Return
  ${EndIf}
  StrCpy $CheckPath "$INSTDIR\XwX Deck.exe"
  StrCpy $CheckOptions ""
  Call CheckRunningApp
  ${If} $ErrorMessage == ""
  ${AndIf} $ConfirmCancelled == 0
  ${AndIf} $PreviousPath != ""
  ${AndIf} $PreviousPath != $INSTDIR
    StrCpy $CheckPath "$PreviousPath\XwX Deck.exe"
    ${If} $LegacyInstall == 1
      StrCpy $CheckOptions "--legacy-msi"
    ${Else}
      StrCpy $CheckOptions "--previous-install"
    ${EndIf}
    Call CheckRunningApp
  ${EndIf}
  ${If} $ErrorMessage == ""
  ${AndIf} $ConfirmCancelled == 0
    Call SelectShortcut
  ${EndIf}
FunctionEnd

Function CheckRunningApp
  Call EnsureSetupHelper
  Delete "$PLUGINSDIR\target-error.txt"
  Delete "$PLUGINSDIR\target-version.txt"
  ClearErrors
  ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" --check-setup-target "$CheckPath" $CheckOptions --setup-error-file "$PLUGINSDIR\target-error.txt" --setup-version-file "$PLUGINSDIR\target-version.txt"' $0
  ${IfNot} ${Errors}
  ${AndIf} $0 == 3
  ${AndIfNot} ${Silent}
    StrCpy $RunningVersion ""
    ClearErrors
    FileOpen $1 "$PLUGINSDIR\target-version.txt" r
    ${IfNot} ${Errors}
      FileReadUTF16LE $1 $RunningVersion
      FileClose $1
    ${EndIf}
    StrCpy $RunningPrompt "检测到旧版 XwX Deck 正在运行，$\n继续安装将立即关闭旧版，是否确认？"
    ${If} $RunningVersion != ""
      ${VersionCompare} "@@VERSION@@" $RunningVersion $1
      ${If} $1 == 1
        StrCpy $RunningPrompt "检测到旧版 XwX Deck $RunningVersion 正在运行，$\n继续安装将立即关闭旧版，是否确认？"
      ${ElseIf} $1 == 0
        StrCpy $RunningPrompt "检测到 XwX Deck 正在运行，$\n继续安装将立即关闭程序，是否确认？"
      ${Else}
        StrCpy $RunningPrompt "检测到 XwX Deck $RunningVersion 正在运行，$\n继续安装将立即关闭程序，是否确认？"
      ${EndIf}
    ${EndIf}
    StrCpy $2 "$RunningPrompt"
    StrCpy $3 '"$PLUGINSDIR\xwx-setup-helper.exe" --check-setup-target "$CheckPath" $CheckOptions --setup-close-confirmed --setup-error-file "$PLUGINSDIR\target-error.txt"'
    StrCpy $4 "$PLUGINSDIR\target-error.txt"
    System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::ConfirmCloseRunning(p $HWNDPARENT, w r2, w r3, w r4) i .r1'
    ${If} $1 == 1
      !insertmacro Log "用户已确认关闭运行中的旧版：$CheckPath"
      StrCpy $0 0
      ClearErrors
    ${Else}
      !insertmacro Log "用户取消关闭运行中的旧版：$CheckPath"
      StrCpy $ConfirmCancelled 1
      Return
    ${EndIf}
  ${EndIf}
  !insertmacro Log "安装目标核对结果：$0"
  ${If} ${Errors}
  ${OrIf} $0 != 0
    StrCpy $ErrorMessage "无法完成安装检查，请重新打开本安装包后重试。"
    FileOpen $1 "$PLUGINSDIR\target-error.txt" r
    ${IfNot} ${Errors}
      FileReadUTF16LE $1 $ErrorMessage
      FileClose $1
    ${EndIf}
  ${EndIf}
FunctionEnd

Function SelectShortcut
  Call EnsureSetupHelper
  StrCpy $WriteShortcut 0
  StrCpy $ShortcutCheck "--check-setup-shortcut"
  StrCpy $ShortcutPath "$SMPROGRAMS\XwX Deck.lnk"
  ClearErrors
  ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" $ShortcutCheck "$INSTDIR\XwX Deck.exe"' $0
  ${If} ${Errors}
  ${OrIf} $0 != 0
    StrCpy $ShortcutCheck "--check-setup-alternate-shortcut"
    StrCpy $ShortcutPath "$SMPROGRAMS\XwX Deck (当前安装).lnk"
    ClearErrors
    ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" $ShortcutCheck "$INSTDIR\XwX Deck.exe"' $0
    ${If} ${Errors}
    ${OrIf} $0 != 0
      StrCpy $ErrorMessage "两个开始菜单入口均由其他文件占用。请先在开始菜单中重命名其中一个入口后重试；原安装未变。"
      Return
    ${EndIf}
    !insertmacro Log "保留原开始菜单入口；本次入口：XwX Deck (当前安装)"
  ${EndIf}
  StrCpy $WriteShortcut 1
FunctionEnd

Function InstallPage
  nsDialogs::Create 1018
  Pop $Dialog
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Skin(p $HWNDPARENT, p $Dialog, w "@@VERSION@@", i 0)'
  ${NSD_CreateText} 247 108 303 22 "$INSTDIR"
  Pop $LocationField
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Field(p $LocationField, i 0)'
  ${NSD_CreateButton} 558 104 54 30 "更改"
  Pop $BrowseButton
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Field(p $BrowseButton, i 1)'
  ${NSD_OnClick} $BrowseButton Browse
  ${NSD_CreateLabel} 225 140 363 34 "$ErrorMessage"
  Pop $ErrorLabel
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Field(p $ErrorLabel, i 3)'
  SetCtlColors $ErrorLabel A63429 FFFFFF
  ${If} $ErrorMessage == ""
    ShowWindow $ErrorLabel ${SW_HIDE}
  ${EndIf}
  ${If} $ErrorMessage != ""
    ${NSD_CreateLink} 225 158 363 20 "打开系统应用管理"
    Pop $LegacyLink
    System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Field(p $LegacyLink, i 8)'
    ${NSD_OnClick} $LegacyLink ManageLegacyInstallation
  ${EndIf}
  GetDlgItem $0 $HWNDPARENT 1
  SendMessage $0 ${WM_SETTEXT} 0 "STR:$OperationName"
  nsDialogs::Show
FunctionEnd

Function ManageLegacyInstallation
  ExecShell "open" "ms-settings:appsfeatures"
FunctionEnd

Function Browse
  ${NSD_GetText} $LocationField $INSTDIR
  SetCtlColors $ErrorLabel 777777 FFFFFF
  ${NSD_SetText} $ErrorLabel "正在打开系统文件夹窗口…"
  ShowWindow $ErrorLabel ${SW_SHOW}
  System::Call 'user32::UpdateWindow(p $ErrorLabel)'
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::ChooseFolder(p $HWNDPARENT, w "$INSTDIR", w .r0, i ${NSIS_MAX_STRLEN}) i .r1'
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::FolderOpenMilliseconds() i .r2'
  !insertmacro Log "系统文件夹窗口显示耗时：$2 ms；结果：$1"
  SetCtlColors $ErrorLabel A63429 FFFFFF
  ${NSD_SetText} $ErrorLabel $ErrorMessage
  ${If} $ErrorMessage == ""
    ShowWindow $ErrorLabel ${SW_HIDE}
  ${EndIf}
  ${If} $1 == 1
    StrCpy $INSTDIR $0
    ${NSD_SetText} $LocationField $INSTDIR
  ${ElseIf} $1 == -1
    ${NSD_SetText} $ErrorLabel "无法打开系统文件夹窗口，请直接编辑安装路径后重试。"
    ShowWindow $ErrorLabel ${SW_SHOW}
  ${EndIf}
FunctionEnd

Function InstallLeave
  ${NSD_GetText} $LocationField $INSTDIR
  ${If} $InitError != ""
    ; Re-read after the user handles an unknown installation in Windows Settings.
    Call ReadInstallation
  ${EndIf}
  StrCpy $ErrorMessage $InitError
  Call ValidateTarget
  ${If} $ConfirmCancelled == 1
    ${NSD_SetText} $ErrorLabel ""
    ShowWindow $ErrorLabel ${SW_HIDE}
    Abort
  ${EndIf}
  ${If} $ErrorMessage != ""
    ${NSD_SetText} $ErrorLabel $ErrorMessage
    ShowWindow $ErrorLabel ${SW_SHOW}
    Abort
  ${EndIf}
FunctionEnd

Function FinishPage
  nsDialogs::Create 1018
  Pop $Dialog
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Skin(p $HWNDPARENT, p $Dialog, w "@@VERSION@@", i 1)'
  ${NSD_CreateCheckbox} 0 0 100% 24 "添加桌面快捷方式"
  Pop $DesktopCheck
  ${NSD_Check} $DesktopCheck
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Field(p $DesktopCheck, i 9)'
  ${NSD_CreateCheckbox} 0 0 100% 24 "立即打开 XwX Deck"
  Pop $LaunchCheck
  ${NSD_Check} $LaunchCheck
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Field(p $LaunchCheck, i 10)'
  ${NSD_CreateLabel} 0 0 100% 34 ""
  Pop $ErrorLabel
  ShowWindow $ErrorLabel ${SW_HIDE}
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Field(p $ErrorLabel, i 3)'
  ${If} $ShortcutCheck == "--check-setup-alternate-shortcut"
    ${NSD_CreateLabel} 225 145 363 44 "原入口已保留。请从开始菜单的 XwX Deck (当前安装) 启动。"
    Pop $0
    System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Field(p $0, i 11)'
  ${EndIf}
  GetDlgItem $0 $HWNDPARENT 1
  SendMessage $0 ${WM_SETTEXT} 0 "STR:完成"
  GetDlgItem $0 $HWNDPARENT 3
  EnableWindow $0 0
  nsDialogs::Show
FunctionEnd

Function InstallProgress
  StrCpy $Dialog $mui.InstFilesPage
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Skin(p $HWNDPARENT, p $Dialog, w "@@VERSION@@", i 2)'
FunctionEnd

Function FinishLeave
  ShowWindow $ErrorLabel ${SW_HIDE}
  ${NSD_GetState} $DesktopCheck $0
  ${If} $0 == ${BST_CHECKED}
    Call EnsureSetupHelper
    ClearErrors
    ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" --check-setup-desktop-shortcut "$INSTDIR\XwX Deck.exe"' $0
    ${If} ${Errors}
    ${OrIf} $0 != 0
      StrCpy $ErrorMessage "无法添加桌面快捷方式。请检查桌面权限或已有同名入口，重试或取消勾选后完成。"
      Goto finish_failed
    ${EndIf}
    ClearErrors
    SetOutPath "$INSTDIR"
    CreateShortCut "$DESKTOP\XwX Deck.lnk" "$INSTDIR\XwX Deck.exe" "" "$INSTDIR\XwX Deck.exe" 0 SW_SHOWNORMAL "" "XwX Deck"
    ${If} ${Errors}
      StrCpy $ErrorMessage "无法写入桌面快捷方式。请检查桌面权限，重试或取消勾选后完成。"
      Goto finish_failed
    ${EndIf}
  ${EndIf}
  ${NSD_GetState} $LaunchCheck $0
  ${If} $0 != ${BST_CHECKED}
    Return
  ${EndIf}
  ClearErrors
  ${If} $PilotRoot == ""
    ExecShell "open" "$INSTDIR\XwX Deck.exe"
  ${Else}
    ExecShell "open" "$INSTDIR\XwX Deck.exe" '--pilot-root "$PilotRoot"'
  ${EndIf}
  ${If} ${Errors}
    StrCpy $ErrorMessage "安装已完成，程序未能打开。请重试或取消勾选后，从开始菜单打开 XwX Deck。"
    Goto finish_failed
  ${EndIf}
  Return
finish_failed:
  !insertmacro Log "$ErrorMessage"
  ${NSD_SetText} $ErrorLabel "$ErrorMessage"
  ShowWindow $ErrorLabel ${SW_SHOW}
  Abort
FunctionEnd

Function ShowInstallFailure
  ${IfNot} ${Silent}
    ${If} $RollbackFailed == 1
      StrCpy $ErrorMessage "安装失败，恢复未完成，请保留安装目录及日志。|$LogPath"
    ${Else}
      StrCpy $ErrorMessage "安装未完成，原有程序与数据保留。|$LogPath"
    ${EndIf}
    System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Failure(p $HWNDPARENT, w "$ErrorMessage")'
  ${EndIf}
FunctionEnd

Function Rollback
  ${If} $Stage == 0
  ${OrIf} $Stage == 9
    Return
  ${EndIf}
  StrCpy $RollbackFailed 0
  ClearErrors
  ${If} $OwnStaging == 1
    Delete "$INSTDIR\.xwx-deck-new.exe"
  ${EndIf}
  IfErrors 0 +2
    StrCpy $RollbackFailed 1
  ${If} $Stage >= 2
    ClearErrors
    ${If} $OwnNewApp == 1
      Delete "$INSTDIR\XwX Deck.exe"
    ${EndIf}
    ${If} $HadApp == 1
      Rename "$INSTDIR\.xwx-deck-old.exe" "$INSTDIR\XwX Deck.exe"
    ${EndIf}
    IfErrors 0 +2
      StrCpy $RollbackFailed 1
    ClearErrors
    ${If} $OwnNewUninstaller == 1
      Delete "$INSTDIR\uninstall.exe"
    ${EndIf}
    ${If} $HadUninstaller == 1
      Rename "$INSTDIR\.xwx-deck-old-uninstall.exe" "$INSTDIR\uninstall.exe"
    ${EndIf}
    IfErrors 0 +2
      StrCpy $RollbackFailed 1
    ClearErrors
    ${If} $Stage >= 3
    ${AndIf} $WriteShortcut == 1
      Call EnsureSetupHelper
      ClearErrors
      ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" $ShortcutCheck "$INSTDIR\XwX Deck.exe" --shortcut-exact-target' $0
      ${IfNot} ${Errors}
      ${AndIf} $0 == 0
        ${If} $HadShortcut == 1
          CopyFiles /SILENT "$PLUGINSDIR\previous-shortcut.lnk" "$ShortcutPath"
        ${Else}
          Delete "$ShortcutPath"
        ${EndIf}
      ${Else}
        StrCpy $RollbackFailed 1
        !insertmacro Log "快捷方式在安装期间发生变化，已保留当前入口。"
      ${EndIf}
    ${EndIf}
    ${If} $Stage >= 3
    ${AndIf} $WriteDesktopShortcut == 1
      Call EnsureSetupHelper
      ClearErrors
      ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" --check-setup-desktop-shortcut "$INSTDIR\XwX Deck.exe" --shortcut-exact-target' $0
      ${IfNot} ${Errors}
      ${AndIf} $0 == 0
        CopyFiles /SILENT "$PLUGINSDIR\previous-desktop-shortcut.lnk" "$DESKTOP\XwX Deck.lnk"
      ${Else}
        StrCpy $RollbackFailed 1
        !insertmacro Log "桌面快捷方式在安装期间发生变化，已保留当前入口。"
      ${EndIf}
    ${EndIf}
    IfErrors 0 +2
      StrCpy $RollbackFailed 1
  ${EndIf}
  ${If} $Stage >= 4
    ClearErrors
    ${If} $PreviousPath == ""
      DeleteRegKey HKCU "${KEY}"
      DeleteRegKey HKCU "${ARP}"
    ${Else}
      WriteRegStr HKCU "${KEY}" "Path" $PreviousPath
      WriteRegStr HKCU "${KEY}" "AppId" $PreviousAppId
      WriteRegStr HKCU "${KEY}" "InstallerType" $PreviousInstallerType
      WriteRegStr HKCU "${KEY}" "Version" $PreviousVersion
      WriteRegStr HKCU "${KEY}" "BinarySha256" $PreviousHash
      WriteRegStr HKCU "${ARP}" "DisplayName" $PreviousDisplayName
      WriteRegStr HKCU "${ARP}" "Publisher" $PreviousPublisher
      WriteRegStr HKCU "${ARP}" "InstallLocation" $PreviousInstallLocation
      WriteRegStr HKCU "${ARP}" "DisplayIcon" $PreviousDisplayIcon
      WriteRegStr HKCU "${ARP}" "UninstallString" $PreviousUninstallString
      WriteRegStr HKCU "${ARP}" "QuietUninstallString" $PreviousQuietUninstallString
      WriteRegStr HKCU "${ARP}" "DisplayVersion" $PreviousVersion
      WriteRegDWORD HKCU "${ARP}" "EstimatedSize" $PreviousSize
    ${EndIf}
    ${If} $StartupMoved == 1
      WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "XwX Deck" $PreviousStartup
    ${EndIf}
    IfErrors 0 +2
      StrCpy $RollbackFailed 1
  ${EndIf}
  StrCpy $Stage 0
  ${If} $RollbackFailed == 1
    !insertmacro Log "恢复未完成；请保留安装目录中的 .xwx-deck-old 文件，并使用本安装包重试。日志：$LogPath"
  ${Else}
    !insertmacro Log "原程序文件已恢复；配置和数据保留。"
  ${EndIf}
FunctionEnd

Section "XwX Deck"
  !insertmacro Status "检查安装位置…"
  Call ValidateTarget
  ${If} $ErrorMessage != ""
  ${OrIf} $ConfirmCancelled == 1
    !insertmacro Log "$ErrorMessage"
    SetErrorLevel 2
    Abort
  ${EndIf}
  ; Select and back up links before any program/registration/MSI mutation.
  StrCpy $HadShortcut 0
  IfFileExists "$ShortcutPath" 0 shortcut_prepared
    ClearErrors
    CopyFiles /SILENT "$ShortcutPath" "$PLUGINSDIR\previous-shortcut.lnk"
    ${If} ${Errors}
      SetErrorLevel 2
      Abort "无法备份已有快捷方式；原安装未变。"
    ${EndIf}
    StrCpy $HadShortcut 1
shortcut_prepared:
  StrCpy $WriteDesktopShortcut 0
  IfFileExists "$DESKTOP\XwX Deck.lnk" 0 desktop_shortcut_prepared
    Call EnsureSetupHelper
    ClearErrors
    ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" --check-setup-desktop-shortcut "$INSTDIR\XwX Deck.exe"' $0
    ${IfNot} ${Errors}
    ${AndIf} $0 == 0
      CopyFiles /SILENT "$DESKTOP\XwX Deck.lnk" "$PLUGINSDIR\previous-desktop-shortcut.lnk"
      ${If} ${Errors}
        SetErrorLevel 2
        Abort "无法备份已有桌面快捷方式；原安装未变。"
      ${EndIf}
      StrCpy $WriteDesktopShortcut 1
    ${Else}
      !insertmacro Log "保留已有的其他桌面快捷方式。"
    ${EndIf}
desktop_shortcut_prepared:
  ${If} $LegacyInstall == 1
    IfFileExists "$INSTDIR\.xwx-deck-new.exe" legacy_prepare_failed
    IfFileExists "$INSTDIR\.xwx-deck-old.exe" legacy_prepare_failed
    IfFileExists "$INSTDIR\.xwx-deck-old-uninstall.exe" legacy_prepare_failed
    !insertmacro Status "正在移除旧版程序，保留配置和数据…"
    !insertmacro Log "升级旧版 Windows Installer：$PreviousPath"
    Call EnsureSetupHelper
    ClearErrors
    ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" --remove-legacy-setup "$PreviousPath\XwX Deck.exe"' $0
    ${If} ${Errors}
    ${OrIf} $0 != 0
      SetErrorLevel 2
      Abort "旧版升级未完成，请重试。旧位置：$PreviousPath。也可在系统设置的已安装应用中管理 XwX Deck。"
    ${EndIf}
    ; MSI owns its own uninstall transaction. The following NSIS transaction is a fresh install.
    DeleteRegKey HKCU "${KEY}"
    StrCpy $PreviousPath ""
    StrCpy $PreviousVersion ""
    StrCpy $PreviousHash ""
    StrCpy $PreviousSize 0
    StrCpy $LegacyInstall 0
    Goto legacy_prepared
legacy_prepare_failed:
    SetErrorLevel 2
    Abort "旧目录存在未完成的恢复文件，请保留旧目录并重试。旧版程序和数据未变。"
legacy_prepared:
  ${EndIf}
  StrCpy $OwnStaging 0
  StrCpy $OwnNewApp 0
  StrCpy $OwnNewUninstaller 0
  StrCpy $Stage 1
  ClearErrors
  CreateDirectory "$INSTDIR"
  SetOutPath "$INSTDIR"
  !insertmacro Log "准备程序文件"
  !insertmacro Status "准备程序文件…"
  IfFileExists "$INSTDIR\.xwx-deck-new.exe" install_failed
  IfFileExists "$INSTDIR\.xwx-deck-old.exe" install_failed
  IfFileExists "$INSTDIR\.xwx-deck-old-uninstall.exe" install_failed
  ; Reserve the name atomically. Never claim/delete a file created by someone else.
  System::Call 'kernel32::CreateFileW(w "$INSTDIR\.xwx-deck-new.exe", i 0x40000000, i 0, p 0, i 1, i 128, p 0) p .r0 ?e'
  Pop $1
  ${If} $0 == -1
    !insertmacro Log "无法创建程序暂存文件（Win32 $1）；请保留现有文件后重试。"
    Goto install_failed
  ${EndIf}
  System::Call 'kernel32::CloseHandle(p r0)'
  StrCpy $OwnStaging 1
  ; A Win32 copy returns an error without a system Retry/Ignore dialog.
  Call EnsureSetupHelper
  System::Call 'kernel32::CopyFileW(w "$PLUGINSDIR\xwx-setup-helper.exe", w "$INSTDIR\.xwx-deck-new.exe", i 0) i .r0 ?e'
  Pop $1
  ${If} $0 == 0
    !insertmacro Log "无法写入程序暂存文件（Win32 $1）；现有程序保留。"
    Goto install_failed
  ${EndIf}
  StrCpy $HadApp 0
  StrCpy $HadUninstaller 0
  IfFileExists "$INSTDIR\XwX Deck.exe" 0 app_prepared
    StrCpy $0 0
    rename_app_retry:
      ClearErrors
      Rename "$INSTDIR\XwX Deck.exe" "$INSTDIR\.xwx-deck-old.exe"
      ${IfNot} ${Errors}
        Goto rename_app_done
      ${EndIf}
      IntOp $0 $0 + 1
      ${If} $0 < 20
        Sleep 100
        Goto rename_app_retry
      ${EndIf}
      !insertmacro Log "无法备份现有程序；可能仍被占用，请稍后重试。"
      Goto install_failed
    rename_app_done:
    StrCpy $HadApp 1
    StrCpy $Stage 2
app_prepared:
  IfFileExists "$INSTDIR\uninstall.exe" 0 uninstaller_prepared
    ClearErrors
    Rename "$INSTDIR\uninstall.exe" "$INSTDIR\.xwx-deck-old-uninstall.exe"
    ${If} ${Errors}
      !insertmacro Log "无法备份已有卸载程序；现有安装将恢复，请稍后重试。"
      Goto install_failed
    ${EndIf}
    StrCpy $HadUninstaller 1
uninstaller_prepared:
  StrCpy $Stage 2
  !insertmacro Log "安装 XwX Deck"
  !insertmacro Status "正在$OperationName…"
  ClearErrors
  Rename "$INSTDIR\.xwx-deck-new.exe" "$INSTDIR\XwX Deck.exe"
  ${If} ${Errors}
    !insertmacro Log "无法启用新程序；现有安装将恢复，请稍后重试。"
    Goto install_failed
  ${EndIf}
  StrCpy $OwnStaging 0
  StrCpy $OwnNewApp 1
  !if @@FAILURE_FIXTURE@@ == 1
    Goto install_failed
  !endif
  StrCpy $Stage 3
  StrCpy $OwnNewUninstaller 1
  WriteUninstaller "$INSTDIR\uninstall.exe"
  IfErrors install_failed
  ${If} $WriteShortcut == 1
    ClearErrors
    ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" $ShortcutCheck "$INSTDIR\XwX Deck.exe"' $0
    ${If} ${Errors}
    ${OrIf} $0 != 0
      !insertmacro Log "开始菜单入口已变化；保留外部文件并恢复安装。"
      Goto install_failed
    ${EndIf}
    SetOutPath "$INSTDIR"
    CreateShortCut "$ShortcutPath" "$INSTDIR\XwX Deck.exe" "" "$INSTDIR\XwX Deck.exe" 0 SW_SHOWNORMAL "" "XwX Deck"
    IfErrors install_failed
  ${EndIf}
  ${If} $WriteDesktopShortcut == 1
    ClearErrors
    ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" --check-setup-desktop-shortcut "$INSTDIR\XwX Deck.exe"' $0
    ${If} ${Errors}
    ${OrIf} $0 != 0
      !insertmacro Log "桌面入口已变化；保留外部文件并恢复安装。"
      Goto install_failed
    ${EndIf}
    SetOutPath "$INSTDIR"
    CreateShortCut "$DESKTOP\XwX Deck.lnk" "$INSTDIR\XwX Deck.exe" "" "$INSTDIR\XwX Deck.exe" 0 SW_SHOWNORMAL "" "XwX Deck"
    IfErrors install_failed
  ${EndIf}
  !insertmacro Log "登记当前用户安装"
  !insertmacro Status "正在完成安装…"
  StrCpy $Stage 4
  WriteRegStr HKCU "${KEY}" "AppId" "app.xwxdeck.desktop"
  WriteRegStr HKCU "${KEY}" "InstallerType" "nsis-v1"
  WriteRegStr HKCU "${KEY}" "Path" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "Version" "@@VERSION@@"
  WriteRegStr HKCU "${KEY}" "BinarySha256" "@@BINARY_SHA256@@"
  WriteRegStr HKCU "${ARP}" "DisplayName" "XwX Deck"
  WriteRegStr HKCU "${ARP}" "DisplayVersion" "@@VERSION@@"
  WriteRegStr HKCU "${ARP}" "Publisher" "XwX Deck"
  WriteRegStr HKCU "${ARP}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${ARP}" "DisplayIcon" '$\"$INSTDIR\XwX Deck.exe$\",0'
  WriteRegStr HKCU "${ARP}" "UninstallString" '$\"$INSTDIR\uninstall.exe$\"'
  WriteRegStr HKCU "${ARP}" "QuietUninstallString" '$\"$INSTDIR\uninstall.exe$\" /S'
  WriteRegDWORD HKCU "${ARP}" "NoModify" 1
  WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
  FileOpen $0 "$INSTDIR\XwX Deck.exe" r
  FileSeek $0 0 END $1
  FileClose $0
  FileOpen $0 "$INSTDIR\uninstall.exe" r
  FileSeek $0 0 END $2
  FileClose $0
  IntOp $1 $1 + $2
  IntOp $1 $1 / 1024
  WriteRegDWORD HKCU "${ARP}" "EstimatedSize" $1
  ${If} $PreviousPath != ""
  ${AndIf} $PreviousPath != $INSTDIR
  ${AndIf} $PreviousStartup == '$\"$PreviousPath\XwX Deck.exe$\" --launch-hidden'
    StrCpy $StartupMoved 1
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "XwX Deck" '$\"$INSTDIR\XwX Deck.exe$\" --launch-hidden'
  ${EndIf}
  IfErrors install_failed
  !if @@FAILURE_FIXTURE@@ == 2
    Goto install_failed
  !endif
  @@OPTIONAL_WORKER@@
  StrCpy $Stage 9
  Delete "$INSTDIR\.xwx-deck-old.exe"
  Delete "$INSTDIR\.xwx-deck-old-uninstall.exe"
  !insertmacro Log "安装完成；配置和数据保留"
  SetErrorLevel 0
  Goto install_done
install_failed:
  Call Rollback
  SetErrorLevel 3
  Call ShowInstallFailure
  ${If} $RollbackFailed == 1
    Abort "安装失败，恢复未完成。请保留安装目录及日志：$LogPath"
  ${Else}
    Abort "安装未完成。配置与数据保留，请查看安装日志：$LogPath"
  ${EndIf}
install_done:
SectionEnd

Function un.onInit
  System::Call 'user32::SetThreadDpiAwarenessContext(p -4) p .r0'
  SetAutoClose true
  SetShellVarContext current
  SetRegView 64
  InitPluginsDir
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\app.xwxdeck.desktop.setup") p .r0 ?e'
  Pop $1
  StrCpy $Mutex $0
  ${If} $0 == 0
  ${OrIf} $1 == 183
    SetErrorLevel 2
    Quit
  ${EndIf}
  ReadRegStr $PreviousPath HKCU "${KEY}" "Path"
  ReadRegStr $0 HKCU "${KEY}" "InstallerType"
  ${If} $PreviousPath != $INSTDIR
  ${OrIf} $0 != "nsis-v1"
    SetErrorLevel 2
    Quit
  ${EndIf}
  ReadRegStr $PreviousVersion HKCU "${KEY}" "Version"
  ReadRegStr $PreviousHash HKCU "${KEY}" "BinarySha256"
  ReadRegDWORD $PreviousSize HKCU "${ARP}" "EstimatedSize"
  ReadRegStr $PreviousStartup HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "XwX Deck"
  StrCpy $PurgeUserData 0
  StrCpy $PurgeError 0
  ${un.GetParameters} $0
  ClearErrors
  ${un.GetOptions} $0 "/PURGEDATA" $1
  ${IfNot} ${Errors}
    StrCpy $PurgeUserData 1
  ${EndIf}
  SetOutPath "$PLUGINSDIR"
  File /oname=xwx-setup-helper.exe "@@BINARY@@"
  File /oname=XwXSetupSkin.dll "@@SKIN@@"
  ${If} ${Silent}
    Call un.VerifyUninstall
  ${EndIf}
FunctionEnd

Function un.ConfirmPage
  nsDialogs::Create 1018
  Pop $Dialog
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Skin(p $HWNDPARENT, p $Dialog, w "@@VERSION@@", i 3)'
  GetDlgItem $0 $HWNDPARENT 1
  SendMessage $0 ${WM_SETTEXT} 0 "STR:卸载"
  ${NSD_CreateCheckbox} 0 0 100% 26 "同时删除配置与数据"
  Pop $PurgeDataCheck
  ${If} $PurgeUserData == 1
    ${NSD_Check} $PurgeDataCheck
  ${EndIf}
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Field(p $PurgeDataCheck, i 12)'
  ${NSD_CreateLabel} 225 140 363 34 "$ErrorMessage"
  Pop $ErrorLabel
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Field(p $ErrorLabel, i 3)'
  SetCtlColors $ErrorLabel A63429 FFFFFF
  ShowWindow $ErrorLabel ${SW_HIDE}
  nsDialogs::Show
FunctionEnd

Function un.ConfirmLeave
  ${NSD_GetState} $PurgeDataCheck $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $PurgeUserData 1
  ${Else}
    StrCpy $PurgeUserData 0
  ${EndIf}
  Call un.VerifyUninstall
FunctionEnd

Function un.VerifyUninstall
  ClearErrors
  ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" --check-setup-uninstall "$INSTDIR\XwX Deck.exe"' $0
  ${If} ${Errors}
  ${OrIf} $0 != 0
    StrCpy $ErrorMessage "请先从托盘退出 XwX Deck，再卸载。当前程序和数据保留。"
    ${IfNot} ${Silent}
      ${NSD_SetText} $ErrorLabel $ErrorMessage
      ShowWindow $ErrorLabel ${SW_SHOW}
      Abort
    ${EndIf}
    SetErrorLevel 2
    Quit
  ${EndIf}
FunctionEnd

Function un.FinishPage
  nsDialogs::Create 1018
  Pop $Dialog
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Skin(p $HWNDPARENT, p $Dialog, w "@@VERSION@@", i 4)'
  ${If} $PurgeError == 1
    ${NSD_CreateLabel} 0 0 100% 34 "程序已卸载，部分配置或数据文件正被占用，未能完全清除。"
    Pop $ErrorLabel
    System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Field(p $ErrorLabel, i 3)'
  ${EndIf}
  GetDlgItem $0 $HWNDPARENT 1
  SendMessage $0 ${WM_SETTEXT} 0 "STR:完成"
  GetDlgItem $0 $HWNDPARENT 3
  EnableWindow $0 0
  nsDialogs::Show
FunctionEnd

Function un.Progress
  StrCpy $Dialog $mui.InstFilesPage
  System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Skin(p $HWNDPARENT, p $Dialog, w "@@VERSION@@", i 5)'
FunctionEnd

Function un.ShowFailure
  ${IfNot} ${Silent}
    ${If} $RollbackFailed == 1
      StrCpy $ErrorMessage "卸载失败，恢复未完成。请保留安装目录，使用安装包修复。"
    ${Else}
      StrCpy $ErrorMessage "卸载未完成。配置和数据保留，可从原卸载入口重试。"
    ${EndIf}
    System::Call /NOUNLOAD '$PLUGINSDIR\XwXSetupSkin.dll::Failure(p $HWNDPARENT, w "$ErrorMessage")'
  ${EndIf}
FunctionEnd

Function un.RestoreRegistration
  ClearErrors
  WriteRegStr HKCU "${KEY}" "AppId" "app.xwxdeck.desktop"
  WriteRegStr HKCU "${KEY}" "InstallerType" "nsis-v1"
  WriteRegStr HKCU "${KEY}" "Path" "$PreviousPath"
  WriteRegStr HKCU "${KEY}" "Version" "$PreviousVersion"
  WriteRegStr HKCU "${KEY}" "BinarySha256" "$PreviousHash"
  WriteRegStr HKCU "${ARP}" "DisplayName" "XwX Deck"
  WriteRegStr HKCU "${ARP}" "DisplayVersion" "$PreviousVersion"
  WriteRegStr HKCU "${ARP}" "Publisher" "XwX Deck"
  WriteRegStr HKCU "${ARP}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${ARP}" "DisplayIcon" '$\"$INSTDIR\XwX Deck.exe$\",0'
  WriteRegStr HKCU "${ARP}" "UninstallString" '$\"$INSTDIR\uninstall.exe$\"'
  WriteRegStr HKCU "${ARP}" "QuietUninstallString" '$\"$INSTDIR\uninstall.exe$\" /S'
  WriteRegDWORD HKCU "${ARP}" "NoModify" 1
  WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
  WriteRegDWORD HKCU "${ARP}" "EstimatedSize" $PreviousSize
  IfErrors 0 +2
    StrCpy $RollbackFailed 1
FunctionEnd

Section "Uninstall"
  !insertmacro Status "正在卸载…"
  StrCpy $Stage 0
  StrCpy $RollbackFailed 0
  StrCpy $UninstallMetadataTouched 0
  Call un.VerifyUninstall
  ClearErrors
  CopyFiles /SILENT "$INSTDIR\uninstall.exe" "$PLUGINSDIR\recovery-uninstall.exe"
  IfErrors uninstall_failed
  !insertmacro BackupUninstallShortcut "--check-setup-shortcut" "$SMPROGRAMS\XwX Deck.lnk" "recovery-shortcut.lnk" $HadShortcut
  !insertmacro BackupUninstallShortcut "--check-setup-alternate-shortcut" "$SMPROGRAMS\XwX Deck (当前安装).lnk" "recovery-alternate-shortcut.lnk" $HadAlternateShortcut
  !insertmacro BackupUninstallShortcut "--check-setup-desktop-shortcut" "$DESKTOP\XwX Deck.lnk" "recovery-desktop-shortcut.lnk" $HadDesktopShortcut
  IfFileExists "$INSTDIR\.xwx-deck-remove.exe" uninstall_failed
  Rename "$INSTDIR\XwX Deck.exe" "$INSTDIR\.xwx-deck-remove.exe"
  IfErrors uninstall_failed
  StrCpy $Stage 1
  ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" --finish-setup-uninstall "$INSTDIR\XwX Deck.exe"' $0
  ${If} ${Errors}
  ${OrIf} $0 != 0
    Goto uninstall_failed
  ${EndIf}
  ; Keep the application backup and uninstall entry until metadata deletion succeeds.
  StrCpy $UninstallMetadataTouched 1
  ClearErrors
  DeleteRegKey HKCU "${ARP}"
  IfErrors uninstall_failed
  DeleteRegKey HKCU "${KEY}"
  IfErrors uninstall_failed
  !if @@FAILURE_FIXTURE@@ == 3
    Goto uninstall_failed
  !endif
  Delete "$INSTDIR\uninstall.exe"
  IfErrors uninstall_failed
  Delete "$INSTDIR\.xwx-deck-remove.exe"
  IfErrors uninstall_failed
  ; Old program backups from automatic updates belong to this installation.
  Delete "$INSTDIR\XwX Deck.exe.previous-*"
  ClearErrors
  StrCpy $Stage 9
  ${If} $PurgeUserData == 1
    ClearErrors
    ExecWait '"$PLUGINSDIR\xwx-setup-helper.exe" --purge-setup-data "$INSTDIR\XwX Deck.exe"' $0
    ${If} ${Errors}
    ${OrIf} $0 != 0
      StrCpy $PurgeError 1
    ${EndIf}
  ${EndIf}
  RMDir "$INSTDIR"
  SetErrorLevel 0
  Goto uninstall_done
uninstall_failed:
  ${If} $Stage == 1
    ClearErrors
    ${If} ${FileExists} "$INSTDIR\.xwx-deck-remove.exe"
      Rename "$INSTDIR\.xwx-deck-remove.exe" "$INSTDIR\XwX Deck.exe"
    ${Else}
      CopyFiles /SILENT "$PLUGINSDIR\xwx-setup-helper.exe" "$INSTDIR\XwX Deck.exe"
    ${EndIf}
    IfErrors 0 +2
      StrCpy $RollbackFailed 1
    ClearErrors
    CopyFiles /SILENT "$PLUGINSDIR\recovery-uninstall.exe" "$INSTDIR\uninstall.exe"
    IfErrors 0 +2
      StrCpy $RollbackFailed 1
    ${If} $UninstallMetadataTouched == 1
      Call un.RestoreRegistration
    ${EndIf}
    ; Do not overwrite a shortcut or startup choice changed externally during uninstall.
    !insertmacro RestoreUninstallShortcut "--check-setup-shortcut" "$SMPROGRAMS\XwX Deck.lnk" "recovery-shortcut.lnk" $HadShortcut
    !insertmacro RestoreUninstallShortcut "--check-setup-alternate-shortcut" "$SMPROGRAMS\XwX Deck (当前安装).lnk" "recovery-alternate-shortcut.lnk" $HadAlternateShortcut
    !insertmacro RestoreUninstallShortcut "--check-setup-desktop-shortcut" "$DESKTOP\XwX Deck.lnk" "recovery-desktop-shortcut.lnk" $HadDesktopShortcut
    StrCpy $0 '$\"$INSTDIR\XwX Deck.exe$\"'
    StrLen $1 $0
    StrCpy $2 $PreviousStartup $1
    ${If} $2 == $0
      ReadRegStr $3 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "XwX Deck"
      ${If} $3 == ""
        ClearErrors
        WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "XwX Deck" "$PreviousStartup"
        IfErrors 0 +2
          StrCpy $RollbackFailed 1
      ${EndIf}
    ${EndIf}
  ${EndIf}
  SetErrorLevel 3
  Call un.ShowFailure
  ${If} $RollbackFailed == 1
    Abort "卸载失败，恢复未完成。请保留安装目录和恢复文件，使用安装包修复。配置和数据保留。"
  ${Else}
    Abort "卸载未完成。配置和数据保留，可使用原卸载入口重试。"
  ${EndIf}
uninstall_done:
SectionEnd
