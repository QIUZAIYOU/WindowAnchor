Unicode true
ManifestDPIAware true
; Add in `dpiAwareness` `PerMonitorV2` to manifest for Windows 10 1607+ (note this should not affect lower versions since they should be able to ignore this and pick up `dpiAware` `true` set by `ManifestDPIAware true`)
; Currently undocumented on NSIS's website but is in the Docs folder of source tree, see
; https://github.com/kichik/nsis/blob/5fc0b87b819a9eec006df4967d08e522ddd651c9/Docs/src/attributes.but#L286-L300
; https://github.com/tauri-apps/tauri/pull/10106
ManifestDPIAwareness PerMonitorV2

!if "{{compression}}" == "none"
  SetCompress off
!else
  ; Set the compression algorithm. We default to LZMA.
  SetCompressor /SOLID "{{compression}}"
!endif

; Keep above !include to stay ahead of any plugin command
; see https://github.com/tauri-apps/tauri/pull/15422#discussion_r3289239624
{{#if signed_plugins_path}}
!addplugindir "{{signed_plugins_path}}"
{{/if}}

!include MUI2.nsh
!include FileFunc.nsh
!include x64.nsh
!include WordFunc.nsh
!include "utils.nsh"
!include "FileAssociation.nsh"
!include "Win\COM.nsh"
!include "Win\Propkey.nsh"
!include "Win\RestartManager.nsh"
!include "StrFunc.nsh"
${StrCase}
${StrLoc}

{{#if installer_hooks}}
!include "{{installer_hooks}}"
{{/if}}

!define WEBVIEW2APPGUID "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

!define MANUFACTURER "{{manufacturer}}"
!define PRODUCTNAME "{{product_name}}"
!define VERSION "{{version}}"
!define VERSIONWITHBUILD "{{version_with_build}}"
!define HOMEPAGE "{{homepage}}"
!define INSTALLMODE "{{install_mode}}"
!define LICENSE "{{license}}"
!define INSTALLERICON "{{installer_icon}}"
!define SIDEBARIMAGE "{{sidebar_image}}"
!define HEADERIMAGE "{{header_image}}"
!define UNINSTALLERICON "{{uninstaller_icon}}"
!define UNINSTALLERHEADERIMAGE "{{uninstaller_header_image}}"
!define MAINBINARYNAME "{{main_binary_name}}"
!define MAINBINARYSRCPATH "{{main_binary_path}}"
!define BUNDLEID "{{bundle_id}}"
!define COPYRIGHT "{{copyright}}"
!define OUTFILE "{{out_file}}"
!define ARCH "{{arch}}"
!define ADDITIONALPLUGINSPATH "{{additional_plugins_path}}"
!define ALLOWDOWNGRADES "{{allow_downgrades}}"
!define DISPLAYLANGUAGESELECTOR "{{display_language_selector}}"
!define INSTALLWEBVIEW2MODE "{{install_webview2_mode}}"
!define WEBVIEW2INSTALLERARGS "{{webview2_installer_args}}"
!define WEBVIEW2BOOTSTRAPPERPATH "{{webview2_bootstrapper_path}}"
!define WEBVIEW2INSTALLERPATH "{{webview2_installer_path}}"
!define MINIMUMWEBVIEW2VERSION "{{minimum_webview2_version}}"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCTNAME}"
!define MANUKEY "Software\${MANUFACTURER}"
!define MANUPRODUCTKEY "${MANUKEY}\${PRODUCTNAME}"
!define UNINSTALLERSIGNCOMMAND "{{uninstaller_sign_cmd}}"
!define ESTIMATEDSIZE "{{estimated_size}}"
!define STARTMENUFOLDER "{{start_menu_folder}}"

Var PassiveMode
Var UpdateMode
Var NoShortcutMode
Var OldMainBinaryName
Var AppStartMenuFolder
Var WaInstalledVersion
Var WaReadyTitle
Var WaReadyText
Var WaFinishTitle
Var WaFinishText
Var WaNextLabel
Var WaCanInstall
Var WaCloseDetail
Var WaStageDir
Var WaBackupDir
Var WaMovedExe
Var WaMovedUninstaller
Var WaPlacedExe
Var WaPlacedUninstaller
Var WaFailureDetail
Var WaRecoveryFailed
Var WaInstallDisplay
Var WaUiFont
Var WaUiTitleFont
Var WaUiHeaderFont
Var WaRegisteredDir
Var WaPreviousInstallDir

Name "${PRODUCTNAME}"
BrandingText "${COPYRIGHT}"
OutFile "${OUTFILE}"

; We don't actually use this value as default install path,
; it's just for nsis to append the product name folder in the directory selector
; https://nsis.sourceforge.io/Reference/InstallDir
!define PLACEHOLDER_INSTALL_DIR "placeholder\${PRODUCTNAME}"
InstallDir "${PLACEHOLDER_INSTALL_DIR}"

VIProductVersion "${VERSIONWITHBUILD}"
VIAddVersionKey "ProductName" "${PRODUCTNAME}"
VIAddVersionKey "FileDescription" "${PRODUCTNAME}"
VIAddVersionKey "LegalCopyright" "${COPYRIGHT}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

# additional plugins
!addplugindir "${ADDITIONALPLUGINSPATH}"

; Uninstaller signing command
!if "${UNINSTALLERSIGNCOMMAND}" != ""
  !uninstfinalize '${UNINSTALLERSIGNCOMMAND}'
!endif

; WindowAnchor runs elevated. A limited installer cannot reliably close an elevated
; tray instance or replace its files. Keep the user's install path, but elevate setup.
RequestExecutionLevel admin

!if "${INSTALLMODE}" == "both"
  !define MULTIUSER_MUI
  !define MULTIUSER_INSTALLMODE_INSTDIR "${PRODUCTNAME}"
  !define MULTIUSER_INSTALLMODE_COMMANDLINE
  !if "${ARCH}" == "x64"
    !define MULTIUSER_USE_PROGRAMFILES64
  !else if "${ARCH}" == "arm64"
    !define MULTIUSER_USE_PROGRAMFILES64
  !endif
  !define MULTIUSER_INSTALLMODE_DEFAULT_REGISTRY_KEY "${UNINSTKEY}"
  !define MULTIUSER_INSTALLMODE_DEFAULT_REGISTRY_VALUENAME "CurrentUser"
  !define MULTIUSER_INSTALLMODEPAGE_SHOWUSERNAME
  !define MULTIUSER_INSTALLMODE_FUNCTION RestorePreviousInstallLocation
  !define MULTIUSER_EXECUTIONLEVEL Highest
  !include MultiUser.nsh
!endif

; Installer icon
!if "${INSTALLERICON}" != ""
  !define MUI_ICON "${INSTALLERICON}"
!endif

; Installer sidebar image
!if "${SIDEBARIMAGE}" != ""
  !define MUI_WELCOMEFINISHPAGE_BITMAP "${SIDEBARIMAGE}"
!endif

; Enable header images for installer and uninstaller pages when either image is configured.
!if "${HEADERIMAGE}" != ""
  !define MUI_HEADERIMAGE
!else if "${UNINSTALLERHEADERIMAGE}" != ""
  !define MUI_HEADERIMAGE
!endif

; Installer header image
!if "${HEADERIMAGE}" != ""
  !define MUI_HEADERIMAGE_BITMAP "${HEADERIMAGE}"
!endif

; Uninstaller header image
!if "${UNINSTALLERHEADERIMAGE}" != ""
  !define MUI_HEADERIMAGE_UNBITMAP "${UNINSTALLERHEADERIMAGE}"
!endif

; Uninstaller icon
!if "${UNINSTALLERICON}" != ""
  !define MUI_UNICON "${UNINSTALLERICON}"
!endif

; Define registry key to store installer language
!define MUI_LANGDLL_REGISTRY_ROOT "HKCU"
!define MUI_LANGDLL_REGISTRY_KEY "${MANUPRODUCTKEY}"
!define MUI_LANGDLL_REGISTRY_VALUENAME "Installer Language"

; Calm Instrument palette for the native wizard chrome.
!define MUI_BGCOLOR "EDF1ED"
!define MUI_TEXTCOLOR "14231F"

; Installer pages, must be ordered as they appear
; 4. One ready page for install, update and repair. No uninstall or path choices.
!define MUI_WELCOMEPAGE_TITLE "$WaReadyTitle"
!define MUI_WELCOMEPAGE_TEXT "$WaReadyText"
!define MUI_WELCOMEPAGE_TITLE_3LINES
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!define MUI_PAGE_CUSTOMFUNCTION_SHOW WaWelcomeShow
!insertmacro MUI_PAGE_WELCOME

; 5. The reliable NSIS extraction page stays responsible for the real install.
!define MUI_PAGE_HEADER_TEXT "正在安装 WindowAnchor"
!define MUI_PAGE_HEADER_SUBTEXT "正在更新程序文件，原有规则与记录会保留。"
!define MUI_PAGE_CUSTOMFUNCTION_SHOW WaInstFilesShow
!define MUI_INSTFILESPAGE_FINISHHEADER_TEXT "WindowAnchor 已准备好"
!define MUI_INSTFILESPAGE_FINISHHEADER_SUBTEXT "程序文件和快捷方式已更新。"
!insertmacro MUI_PAGE_INSTFILES

; 6. Finish page. Desktop shortcut is on by default; Run is on by default.
!define MUI_FINISHPAGE_NOAUTOCLOSE
!define MUI_FINISHPAGE_TITLE "$WaFinishTitle"
!define MUI_FINISHPAGE_TEXT "$WaFinishText"
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "立即运行 WindowAnchor"
!define MUI_FINISHPAGE_RUN_FUNCTION RunMainBinary
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "创建桌面快捷方式"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreateOrUpdateDesktopShortcut
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!define MUI_PAGE_CUSTOMFUNCTION_SHOW WaFinishShow
!insertmacro MUI_PAGE_FINISH

Function RunMainBinary
  nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" ""
FunctionEnd

; Uninstaller Pages
; WindowAnchor does not offer deleting the user profile from the uninstaller.
!insertmacro MUI_UNPAGE_CONFIRM

; 2. Uninstalling Page
!insertmacro MUI_UNPAGE_INSTFILES

; Languages
{{#each languages}}
!insertmacro MUI_LANGUAGE "{{this}}"
{{/each}}
!insertmacro MUI_RESERVEFILE_LANGDLL
{{#each language_files}}
  !include "{{this}}"
{{/each}}

Function .onInit
  ${GetOptions} $CMDLINE "/P" $PassiveMode
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}
  ${GetOptions} $CMDLINE "/NS" $NoShortcutMode
  ${IfNot} ${Errors}
    StrCpy $NoShortcutMode 1
  ${EndIf}
  ${GetOptions} $CMDLINE "/UPDATE" $UpdateMode
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
  ${EndIf}

  !insertmacro SetContext
  ; New default is D:\QIAN\WindowAnchor. A legacy default install is moved there on update.
  !if "${INSTALLMODE}" == "currentUser"
    StrCpy $INSTDIR "D:\QIAN\WindowAnchor"
  !endif
  ReadRegStr $WaRegisteredDir SHCTX "${MANUPRODUCTKEY}" ""
  StrCpy $WaPreviousInstallDir ""
  ${If} $WaRegisteredDir != ""
  ${AndIf} $WaRegisteredDir != $INSTDIR
    StrCpy $WaPreviousInstallDir $WaRegisteredDir
  ${EndIf}
  !if "${INSTALLMODE}" == "both"
    !insertmacro MULTIUSER_INIT
  !endif

  ; Keep long custom paths readable in the native header.
  StrCpy $WaInstallDisplay "$INSTDIR"
  StrLen $R1 "$INSTDIR"
  ${If} $R1 > 44
    IntOp $R1 $R1 - 40
    StrCpy $R3 "$INSTDIR" 40 $R1
    StrCpy $WaInstallDisplay "…$R3"
  ${EndIf}

  StrCpy $WaStageDir "$INSTDIR\.windowanchor-setup"
  StrCpy $WaBackupDir "$INSTDIR\.windowanchor-previous"
  StrCpy $WaCanInstall 1
  StrCpy $WaInstalledVersion ""
  ReadRegStr $WaInstalledVersion SHCTX "${UNINSTKEY}" "DisplayVersion"

  ${If} $WaInstalledVersion == ""
    StrCpy $WaReadyTitle "安装 WindowAnchor"
    StrCpy $WaNextLabel "安装"
    StrCpy $WaFinishTitle "WindowAnchor 已安装完成。"
    StrCpy $WaReadyText "欢迎使用 WindowAnchor。它会把常用的窗口放回熟悉的屏幕、位置和大小。$\r$\n$\r$\n即将安装 v${VERSION}$\r$\n安装位置：$WaInstallDisplay$\r$\n$\r$\n窗口规则、运行记录和日志会保留。"
    StrCpy $WaFinishText "WindowAnchor v${VERSION} 已安装到：$WaInstallDisplay$\r$\n$\r$\n规则、运行记录和日志会保留在原处。"
  ${Else}
    nsis_tauri_utils::SemverCompare "${VERSION}" "$WaInstalledVersion"
    Pop $R0
    ${If} $R0 = -1
      StrCpy $WaCanInstall 0
      StrCpy $WaReadyTitle "已有更新的版本。"
      StrCpy $WaNextLabel "安装"
      StrCpy $WaReadyText "这台电脑已安装 v$WaInstalledVersion，比此安装程序提供的 v${VERSION} 更新。$\r$\n$\r$\n为避免降级，安装已暂停。现有程序没有任何改动，也不需要卸载。$\r$\n$\r$\n安装位置：$WaInstallDisplay"
    ${ElseIf} $R0 = 0
      StrCpy $WaReadyTitle "准备好修复安装了。"
      StrCpy $WaNextLabel "修复安装"
      StrCpy $WaFinishTitle "修复安装已完成。"
      StrCpy $WaReadyText "已安装 v$WaInstalledVersion，将按原样重新覆盖一次。$\r$\n$\r$\n安装位置：$WaInstallDisplay$\r$\n$\r$\n不需要先卸载。如果 WindowAnchor 正在运行，安装时会自动关闭它。$\r$\n$\r$\n规则、运行记录和日志会保留。"
      StrCpy $WaFinishText "WindowAnchor v${VERSION} 已修复，程序文件已替换。$\r$\n$\r$\n规则、运行记录和日志都保留在原处。"
    ${Else}
      StrCpy $WaReadyTitle "准备好更新了。"
      StrCpy $WaNextLabel "覆盖更新"
      StrCpy $WaFinishTitle "已更新到 v${VERSION}。"
      StrCpy $WaReadyText "已安装 v$WaInstalledVersion，将更新到 v${VERSION}。$\r$\n$\r$\n安装位置：$WaInstallDisplay$\r$\n$\r$\n新版本会在原位置覆盖，无需先卸载。如果 WindowAnchor 正在运行，安装时会自动关闭它。$\r$\n$\r$\n规则、运行记录和日志会保留。"
      StrCpy $WaFinishText "WindowAnchor 已从 v$WaInstalledVersion 更新到 v${VERSION}。$\r$\n$\r$\n你的规则、运行记录和日志都还在原来的位置。"
    ${EndIf}
  ${EndIf}

  ; No downgrade through silent, passive, or /UPDATE installs either.
  ${If} $WaCanInstall <> 1
  ${AndIf} ${Silent}
    SetErrorLevel 2
    Abort
  ${EndIf}
FunctionEnd

Function WaWelcomeShow
  ; MUI's labels are native STATIC controls; give them the app typeface explicitly.
  CreateFont $WaUiTitleFont "Microsoft YaHei UI" "15" "700"
  SendMessage $mui.WelcomePage.Title ${WM_SETFONT} $WaUiTitleFont 1
  CreateFont $WaUiFont "Microsoft YaHei UI" "10" "400"
  SendMessage $mui.WelcomePage.Text ${WM_SETFONT} $WaUiFont 1
  ${If} $WaCanInstall <> 1
    GetDlgItem $0 $HWNDPARENT 1
    EnableWindow $0 0
  ${EndIf}
  ${If} $WaNextLabel != ""
    GetDlgItem $0 $HWNDPARENT 1
    SendMessage $0 ${WM_SETTEXT} 0 "STR:$WaNextLabel"
  ${EndIf}
FunctionEnd

Function WaInstFilesShow
  CreateFont $WaUiHeaderFont "Microsoft YaHei UI" "12" "700"
  SendMessage $mui.Header.Text ${WM_SETFONT} $WaUiHeaderFont 1
  CreateFont $WaUiFont "Microsoft YaHei UI" "10" "400"
  SendMessage $mui.Header.SubText ${WM_SETFONT} $WaUiFont 1
  SendMessage $mui.InstFilesPage.Text ${WM_SETFONT} $WaUiFont 1
FunctionEnd

Function WaFinishShow
  CreateFont $WaUiTitleFont "Microsoft YaHei UI" "15" "700"
  SendMessage $mui.FinishPage.Title ${WM_SETFONT} $WaUiTitleFont 1
  CreateFont $WaUiFont "Microsoft YaHei UI" "10" "400"
  SendMessage $mui.FinishPage.Text ${WM_SETFONT} $WaUiFont 1
  SendMessage $mui.FinishPage.Run ${WM_SETFONT} $WaUiFont 1
  SendMessage $mui.FinishPage.ShowReadme ${WM_SETFONT} $WaUiFont 1
FunctionEnd

Section WebView2
  ; Check if Webview2 is already installed and skip this section
  ${If} ${RunningX64}
    ReadRegStr $4 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\${WEBVIEW2APPGUID}" "pv"
  ${Else}
    ReadRegStr $4 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\${WEBVIEW2APPGUID}" "pv"
  ${EndIf}
  ${If} $4 == ""
    ReadRegStr $4 HKCU "SOFTWARE\Microsoft\EdgeUpdate\Clients\${WEBVIEW2APPGUID}" "pv"
  ${EndIf}

  ${If} $4 == ""
    ; Webview2 installation
    ;
    ; Skip if updating
    ${If} $UpdateMode <> 1
      !if "${INSTALLWEBVIEW2MODE}" == "downloadBootstrapper"
        Delete "$TEMP\MicrosoftEdgeWebview2Setup.exe"
        DetailPrint "$(webview2Downloading)"
        NSISdl::download "https://go.microsoft.com/fwlink/p/?LinkId=2124703" "$TEMP\MicrosoftEdgeWebview2Setup.exe"
        Pop $0
        ${If} $0 == "success"
          DetailPrint "$(webview2DownloadSuccess)"
        ${Else}
          DetailPrint "$(webview2DownloadError)"
          Abort "$(webview2AbortError)"
        ${EndIf}
        StrCpy $6 "$TEMP\MicrosoftEdgeWebview2Setup.exe"
        Goto install_webview2
      !endif

      !if "${INSTALLWEBVIEW2MODE}" == "embedBootstrapper"
        Delete "$TEMP\MicrosoftEdgeWebview2Setup.exe"
        File "/oname=$TEMP\MicrosoftEdgeWebview2Setup.exe" "${WEBVIEW2BOOTSTRAPPERPATH}"
        DetailPrint "$(installingWebview2)"
        StrCpy $6 "$TEMP\MicrosoftEdgeWebview2Setup.exe"
        Goto install_webview2
      !endif

      !if "${INSTALLWEBVIEW2MODE}" == "offlineInstaller"
        Delete "$TEMP\MicrosoftEdgeWebView2RuntimeInstaller.exe"
        File "/oname=$TEMP\MicrosoftEdgeWebView2RuntimeInstaller.exe" "${WEBVIEW2INSTALLERPATH}"
        DetailPrint "$(installingWebview2)"
        StrCpy $6 "$TEMP\MicrosoftEdgeWebView2RuntimeInstaller.exe"
        Goto install_webview2
      !endif

      Goto webview2_done

      install_webview2:
        DetailPrint "$(installingWebview2)"
        ; $6 holds the path to the webview2 installer
        ExecWait "$6 ${WEBVIEW2INSTALLERARGS} /install" $1
        ${If} $1 = 0
          DetailPrint "$(webview2InstallSuccess)"
        ${Else}
          DetailPrint "$(webview2InstallError)"
          Abort "$(webview2AbortError)"
        ${EndIf}
      webview2_done:
    ${EndIf}
  ${Else}
    !if "${MINIMUMWEBVIEW2VERSION}" != ""
      ${VersionCompare} "${MINIMUMWEBVIEW2VERSION}" "$4" $R0
      ${If} $R0 = 1
        update_webview:
          DetailPrint "$(installingWebview2)"
          ${If} ${RunningX64}
            ReadRegStr $R1 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate" "path"
          ${Else}
            ReadRegStr $R1 HKLM "SOFTWARE\Microsoft\EdgeUpdate" "path"
          ${EndIf}
          ${If} $R1 == ""
            ReadRegStr $R1 HKCU "SOFTWARE\Microsoft\EdgeUpdate" "path"
          ${EndIf}
          ${If} $R1 != ""
            ; Chromium updater docs: https://source.chromium.org/chromium/chromium/src/+/main:docs/updater/user_manual.md
            ; Modified from "HKEY_LOCAL_MACHINE\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Microsoft EdgeWebView\ModifyPath"
            ExecWait `"$R1" /install appguid=${WEBVIEW2APPGUID}&needsadmin=true` $1
            ${If} $1 = 0
              DetailPrint "$(webview2InstallSuccess)"
            ${Else}
              MessageBox MB_ICONEXCLAMATION|MB_ABORTRETRYIGNORE "$(webview2InstallError)" IDIGNORE ignore IDRETRY update_webview
              Quit
              ignore:
            ${EndIf}
          ${EndIf}
      ${EndIf}
    !endif
  ${EndIf}
SectionEnd

Function WaCloseInstalledApp
  ; Restart Manager targets only processes holding this exact executable. Force means no prompt.
  StrCpy $R8 "$INSTDIR\${MAINBINARYNAME}.exe"
  ${If} $WaPreviousInstallDir != ""
  ${AndIf} ${FileExists} "$WaPreviousInstallDir\${MAINBINARYNAME}.exe"
    StrCpy $R8 "$WaPreviousInstallDir\${MAINBINARYNAME}.exe"
  ${EndIf}
  ${If} ${FileExists} "$R8"
    !insertmacro RestartManager_ShutdownFile "$R8" $R9
    StrCpy $WaCloseDetail "$R9"
    Sleep 450
  ${Else}
    StrCpy $WaCloseDetail "not-installed"
  ${EndIf}
FunctionEnd

Function un.WaCloseInstalledApp
  !insertmacro RestartManager_ShutdownFile "$INSTDIR\${MAINBINARYNAME}.exe" $R9
  Sleep 450
FunctionEnd

Function WaWriteDiagnostics
  StrCpy $R8 "$LOCALAPPDATA\WindowAnchor-Setup"
  ClearErrors
  CreateDirectory "$R8"
  FileOpen $R7 "$R8\installer-diagnostics.log" a
  ${If} $R7 != ""
    FileWrite $R7 "---- WindowAnchor ${VERSION} ----$\r$\n"
    FileWrite $R7 "$WaFailureDetail$\r$\n"
    FileWrite $R7 "source=$EXEPATH$\r$\n"
    FileWrite $R7 "target=$INSTDIR$\r$\n"
    FileClose $R7
  ${EndIf}
FunctionEnd

Function WaRollbackInstall
  StrCpy $WaRecoveryFailed 0
  ${If} $WaPlacedUninstaller = 1
    Delete "$INSTDIR\uninstall.exe"
    StrCpy $WaPlacedUninstaller 0
  ${EndIf}
  ${If} $WaPlacedExe = 1
    Delete "$INSTDIR\${MAINBINARYNAME}.exe"
    StrCpy $WaPlacedExe 0
  ${EndIf}
  ${If} $WaMovedUninstaller = 1
    Sleep 150
    ClearErrors
    Rename "$WaBackupDir\uninstall.exe" "$INSTDIR\uninstall.exe"
    ${IfNot} ${Errors}
      StrCpy $WaMovedUninstaller 0
    ${Else}
      StrCpy $WaRecoveryFailed 1
    ${EndIf}
  ${EndIf}
  ${If} $WaMovedExe = 1
    Sleep 150
    ClearErrors
    Rename "$WaBackupDir\${MAINBINARYNAME}.exe" "$INSTDIR\${MAINBINARYNAME}.exe"
    ${IfNot} ${Errors}
      StrCpy $WaMovedExe 0
    ${Else}
      StrCpy $WaRecoveryFailed 1
    ${EndIf}
  ${EndIf}
FunctionEnd

Section Install
  StrCpy $WaFailureDetail ""
  StrCpy $WaMovedExe 0
  StrCpy $WaMovedUninstaller 0
  StrCpy $WaPlacedExe 0
  StrCpy $WaPlacedUninstaller 0

  !ifmacrodef NSIS_HOOK_PREINSTALL
    !insertmacro NSIS_HOOK_PREINSTALL
  !endif

  ClearErrors
  CreateDirectory "$INSTDIR"
  ${If} ${Errors}
    StrCpy $WaFailureDetail "prepare: cannot create install directory ($INSTDIR)"
    Call WaWriteDiagnostics
    MessageBox MB_ICONSTOP|MB_OK "安装没有开始。无法访问安装位置：$WaInstallDisplay$\r$\n$\r$\n现有安装没有被改动。"
    SetErrorLevel 2
    Quit
  ${EndIf}

  ; A previous interrupted transaction must restore the old executable before any cleanup.
  ${If} ${FileExists} "$WaBackupDir\${MAINBINARYNAME}.exe"
  ${AndIfNot} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
    Rename "$WaBackupDir\${MAINBINARYNAME}.exe" "$INSTDIR\${MAINBINARYNAME}.exe"
    ${If} ${FileExists} "$WaBackupDir\uninstall.exe"
      Rename "$WaBackupDir\uninstall.exe" "$INSTDIR\uninstall.exe"
    ${EndIf}
  ${EndIf}
  RMDir /r "$WaBackupDir"
  RMDir /r "$WaStageDir"

retry_install_close:
  DetailPrint "正在检查 WindowAnchor 的运行状态…"
  Call WaCloseInstalledApp

  DetailPrint "正在准备新版程序文件…"
  ClearErrors
  CreateDirectory "$WaStageDir"
  ${If} ${Errors}
    Goto wa_stage_failed
  ${EndIf}
  SetOutPath "$WaStageDir"
  ClearErrors
  File "${MAINBINARYSRCPATH}"
  ${If} ${Errors}
    Goto wa_stage_failed
  ${EndIf}
  {{#each resources_dirs}}
    CreateDirectory "$WaStageDir\{{this}}"
  {{/each}}
  {{#each resources}}
    File /a "/oname={{this.[1]}}" "{{no-escape @key}}"
  {{/each}}
  {{#each binaries}}
    File /a "/oname={{this}}" "{{no-escape @key}}"
  {{/each}}
  ClearErrors
  WriteUninstaller "$WaStageDir\uninstall.exe"
  ${If} ${Errors}
    Goto wa_stage_failed
  ${EndIf}
  ${IfNot} ${FileExists} "$WaStageDir\${MAINBINARYNAME}.exe"
    Goto wa_stage_failed
  ${EndIf}

  DetailPrint "正在保留旧版本以便回滚…"
  ClearErrors
  CreateDirectory "$WaBackupDir"
  ${If} ${Errors}
    Goto wa_stage_failed
  ${EndIf}

  ${If} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
    StrCpy $R6 0
    wa_wait_old_exe:
      ClearErrors
      Rename "$INSTDIR\${MAINBINARYNAME}.exe" "$WaBackupDir\${MAINBINARYNAME}.exe"
      ${IfNot} ${Errors}
        StrCpy $WaMovedExe 1
        Goto wa_old_exe_moved
      ${EndIf}
      IntOp $R6 $R6 + 1
      ${If} $R6 < 8
        Sleep 300
        Goto wa_wait_old_exe
      ${EndIf}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "无法关闭或替换正在运行的 WindowAnchor。$\r$\n$\r$\n请先从系统托盘退出旧版本，再点“重试”。旧版程序还没有被改动。" IDRETRY wa_retry_locked IDCANCEL wa_user_cancelled
      Goto wa_user_cancelled
    wa_old_exe_moved:
  ${EndIf}

  ${If} ${FileExists} "$INSTDIR\uninstall.exe"
    ClearErrors
    Rename "$INSTDIR\uninstall.exe" "$WaBackupDir\uninstall.exe"
    ${If} ${Errors}
      Call WaRollbackInstall
      StrCpy $WaFailureDetail "backup: uninstaller locked; restart manager code=$WaCloseDetail; recoveryFailed=$WaRecoveryFailed"
      Call WaWriteDiagnostics
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "旧的卸载程序正在被占用。旧版本已保留，可以稍后重试。$\r$\n$\r$\n如果问题持续，请重启 Windows 再运行安装程序。" IDRETRY wa_retry_locked IDCANCEL wa_user_cancelled
      Goto wa_user_cancelled
    ${EndIf}
    StrCpy $WaMovedUninstaller 1
  ${EndIf}

  DetailPrint "正在替换新版程序文件…"
  ClearErrors
  Rename "$WaStageDir\${MAINBINARYNAME}.exe" "$INSTDIR\${MAINBINARYNAME}.exe"
  ${If} ${Errors}
    StrCpy $WaFailureDetail "promote-exe: restart manager code=$WaCloseDetail"
    Goto wa_replace_failed
  ${EndIf}
  StrCpy $WaPlacedExe 1
  ClearErrors
  Rename "$WaStageDir\uninstall.exe" "$INSTDIR\uninstall.exe"
  ${If} ${Errors}
    StrCpy $WaFailureDetail "promote-uninstaller: restart manager code=$WaCloseDetail"
    Goto wa_replace_failed
  ${EndIf}
  StrCpy $WaPlacedUninstaller 1

  ; New binaries are in place. Old binaries are no longer needed.
  Delete "$WaBackupDir\${MAINBINARYNAME}.exe"
  Delete "$WaBackupDir\uninstall.exe"
  ; Leave staging before removing it: Windows keeps a process cwd open.
  SetOutPath "$INSTDIR"
  RMDir "$WaBackupDir"
  RMDir "$WaStageDir"

  ; Create file associations
  {{#each file_associations as |association| ~}}
    {{#each association.ext as |ext| ~}}
       !insertmacro APP_ASSOCIATE "{{ext}}" "{{or association.name ext}}" "{{association-description association.description ext}}" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0" "Open with ${PRODUCTNAME}" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
    {{/each}}
  {{/each}}

  ; Register deep links
  {{#each deep_link_protocols as |protocol| ~}}
    WriteRegStr SHCTX "Software\Classes\\{{protocol}}" "URL Protocol" ""
    WriteRegStr SHCTX "Software\Classes\\{{protocol}}" "" "URL:${BUNDLEID} protocol"
    WriteRegStr SHCTX "Software\Classes\\{{protocol}}\DefaultIcon" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0"
    WriteRegStr SHCTX "Software\Classes\\{{protocol}}\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
  {{/each}}

  ; Save $INSTDIR in registry for future installations
  WriteRegStr SHCTX "${MANUPRODUCTKEY}" "" $INSTDIR

  !if "${INSTALLMODE}" == "both"
    WriteRegStr SHCTX "${UNINSTKEY}" $MultiUser.InstallMode 1
  !endif

  ; Remove old main binary if it doesn't match new main binary name
  ReadRegStr $OldMainBinaryName SHCTX "${UNINSTKEY}" "MainBinaryName"
  ${If} $OldMainBinaryName != ""
  ${AndIf} $OldMainBinaryName != "${MAINBINARYNAME}.exe"
    Delete "$INSTDIR\$OldMainBinaryName"
  ${EndIf}

  WriteRegStr SHCTX "${UNINSTKEY}" "MainBinaryName" "${MAINBINARYNAME}.exe"
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayName" "${PRODUCTNAME}"
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\""
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr SHCTX "${UNINSTKEY}" "Publisher" "${MANUFACTURER}"
  WriteRegStr SHCTX "${UNINSTKEY}" "InstallLocation" "$\"$INSTDIR$\""
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
  WriteRegDWORD SHCTX "${UNINSTKEY}" "NoModify" "1"
  WriteRegDWORD SHCTX "${UNINSTKEY}" "NoRepair" "1"

  ${GetSize} "$INSTDIR" "/M=uninstall.exe /S=0K /G=0" $0 $1 $2
  IntOp $0 $0 + ${ESTIMATEDSIZE}
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD SHCTX "${UNINSTKEY}" "EstimatedSize" "$0"

  !if "${HOMEPAGE}" != ""
    WriteRegStr SHCTX "${UNINSTKEY}" "URLInfoAbout" "${HOMEPAGE}"
    WriteRegStr SHCTX "${UNINSTKEY}" "URLUpdateInfo" "${HOMEPAGE}"
    WriteRegStr SHCTX "${UNINSTKEY}" "HelpLink" "${HOMEPAGE}"
  !endif

  ; Keep the existing Start menu entry and refresh desktop shortcut in silent/passive modes.
  Call CreateOrUpdateStartMenuShortcut
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    Call CreateOrUpdateDesktopShortcut
  ${EndIf}
  Call WaSwitchDataLocation
  ; The new copy is installed and registered; remove only the two known legacy binaries.
  ${If} $WaPreviousInstallDir != ""
  ${AndIf} $WaPreviousInstallDir != $INSTDIR
    Delete "$WaPreviousInstallDir\${MAINBINARYNAME}.exe"
    Delete "$WaPreviousInstallDir\uninstall.exe"
    RMDir "$WaPreviousInstallDir"
    RMDir "$LOCALAPPDATA\Programs\WindowAnchor"
  ${EndIf}

  !ifmacrodef NSIS_HOOK_POSTINSTALL
    !insertmacro NSIS_HOOK_POSTINSTALL
  !endif

  ${If} $PassiveMode = 1
    SetAutoClose true
  ${EndIf}
  Return

wa_stage_failed:
  SetOutPath "$INSTDIR"
  StrCpy $WaFailureDetail "stage: cannot prepare new executable or uninstaller in $WaStageDir; recoveryFailed=0"
  Call WaWriteDiagnostics
  ${If} $WaMovedExe = 0
    RMDir /r "$WaStageDir"
    RMDir /r "$WaBackupDir"
  ${EndIf}
  MessageBox MB_ICONSTOP|MB_OK "安装没有完成。新版程序文件没能准备好，可能是磁盘空间或文件权限不足。$\r$\n$\r$\n旧版本没有被替换，仍可继续使用。诊断信息已保存到：$LOCALAPPDATA\WindowAnchor-Setup\installer-diagnostics.log"
  SetErrorLevel 2
  Quit

wa_replace_failed:
  Call WaRollbackInstall
  ${If} $WaRecoveryFailed = 0
    StrCpy $WaFailureDetail "$WaFailureDetail; old version restored; recoveryFailed=0"
    Call WaWriteDiagnostics
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "新版程序文件没能替换成功。旧版本已经恢复，仍可继续使用。$\r$\n$\r$\n可以点“重试”再安装一次，或先取消并重新打开旧版本。" IDRETRY wa_retry_locked IDCANCEL wa_user_cancelled
    Goto wa_retry_locked
  ${Else}
    StrCpy $WaFailureDetail "$WaFailureDetail; rollback FAILED; backup=$WaBackupDir"
    Call WaWriteDiagnostics
    MessageBox MB_ICONSTOP|MB_OK "新版程序文件没能替换成功，旧版文件也没能自动恢复。$\r$\n$\r$\n请先不要卸载，也不要删除安装目录。旧文件保留在：$WaBackupDir$\r$\n诊断信息：$LOCALAPPDATA\WindowAnchor-Setup\installer-diagnostics.log$\r$\n$\r$\n请把这两项发给维护者，以便手动恢复。"
    SetErrorLevel 3
    Quit
  ${EndIf}

wa_retry_locked:
  SetOutPath "$INSTDIR"
  RMDir /r "$WaStageDir"
  RMDir /r "$WaBackupDir"
  Goto retry_install_close

wa_user_cancelled:
  SetOutPath "$INSTDIR"
  RMDir /r "$WaStageDir"
  RMDir /r "$WaBackupDir"
  MessageBox MB_OK|MB_ICONINFORMATION "安装已取消。旧版本没有被改动。"
  SetErrorLevel 2
  Quit
SectionEnd

Function .onInstSuccess
  ; Check for `/R` flag only in silent and passive installers because
  ; GUI installer has a toggle for the user to (re)start the app
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    ${GetOptions} $CMDLINE "/R" $R0
    ${IfNot} ${Errors}
      ${GetOptions} $CMDLINE "/ARGS" $R0
      nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" "$R0"
    ${EndIf}
  ${EndIf}
FunctionEnd

Function un.onInit
  !insertmacro SetContext

  !if "${INSTALLMODE}" == "both"
    !insertmacro MULTIUSER_UNINIT
  !endif

  !insertmacro MUI_UNGETLANGUAGE

  ${GetOptions} $CMDLINE "/P" $PassiveMode
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}

  ${GetOptions} $CMDLINE "/UPDATE" $UpdateMode
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
  ${EndIf}
FunctionEnd

Section Uninstall

  !ifmacrodef NSIS_HOOK_PREUNINSTALL
    !insertmacro NSIS_HOOK_PREUNINSTALL
  !endif

  ; Close only instances of this installation before removing its files.
  Call un.WaCloseInstalledApp

  ; Delete the app directory and its content from disk
  ; Copy main executable
  Delete "$INSTDIR\${MAINBINARYNAME}.exe"

  ; Delete resources
  {{#each resources}}
    Delete "$INSTDIR\\{{this.[1]}}"
  {{/each}}

  ; Delete external binaries
  {{#each binaries}}
    Delete "$INSTDIR\\{{this}}"
  {{/each}}

  ; Delete app associations
  {{#each file_associations as |association| ~}}
    {{#each association.ext as |ext| ~}}
      !insertmacro APP_UNASSOCIATE "{{ext}}" "{{or association.name ext}}"
    {{/each}}
  {{/each}}

  ; Delete deep links
  {{#each deep_link_protocols as |protocol| ~}}
    ReadRegStr $R7 SHCTX "Software\Classes\\{{protocol}}\shell\open\command" ""
    ${If} $R7 == "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
      DeleteRegKey SHCTX "Software\Classes\\{{protocol}}"
    ${EndIf}
  {{/each}}


  ; Delete uninstaller
  Delete "$INSTDIR\uninstall.exe"

  {{#each resources_ancestors}}
  RMDir /REBOOTOK "$INSTDIR\\{{this}}"
  {{/each}}
  RMDir "$INSTDIR"

  ; Remove shortcuts if not updating
  ${If} $UpdateMode <> 1
    !insertmacro DeleteAppUserModelId

    ; Remove start menu shortcut
    StrCpy $AppStartMenuFolder ""
    !insertmacro IsShortcutTarget "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Pop $0
    ${If} $0 = 1
      !insertmacro UnpinShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk"
      Delete "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    ${EndIf}

    ; Remove desktop shortcuts
    !insertmacro IsShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Pop $0
    ${If} $0 = 1
      !insertmacro UnpinShortcut "$DESKTOP\${PRODUCTNAME}.lnk"
      Delete "$DESKTOP\${PRODUCTNAME}.lnk"
    ${EndIf}
  ${EndIf}

  ; Remove registry information for add/remove programs
  !if "${INSTALLMODE}" == "both"
    DeleteRegKey SHCTX "${UNINSTKEY}"
  !else if "${INSTALLMODE}" == "perMachine"
    DeleteRegKey HKLM "${UNINSTKEY}"
  !else
    DeleteRegKey HKCU "${UNINSTKEY}"
  !endif

  ; Removes the Autostart entry for ${PRODUCTNAME} from the HKCU Run key if it exists.
  ; This ensures the program does not launch automatically after uninstallation if it exists.
  ; If it doesn't exist, it does nothing.
  ; We do this when not updating (to preserve the registry value on updates)
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  ${EndIf}

  ; WindowAnchor keeps user data in %LOCALAPPDATA%\WindowAnchor, separate from
  ; the install folder. Uninstalling removes program files, shortcuts and the
  ; startup entry, and never touches rules, history, logs or backups.

  !ifmacrodef NSIS_HOOK_POSTUNINSTALL
    !insertmacro NSIS_HOOK_POSTUNINSTALL
  !endif

  ; Auto close if passive mode or updating
  ${If} $PassiveMode = 1
  ${OrIf} $UpdateMode = 1
    SetAutoClose true
  ${EndIf}
SectionEnd

Function RestorePreviousInstallLocation
  ReadRegStr $4 SHCTX "${MANUPRODUCTKEY}" ""
  StrCmp $4 "" +2 0
    StrCpy $INSTDIR $4
FunctionEnd

Function WaSwitchDataLocation
  ; Keep the bootstrap anchor in LocalAppData; point the app at data beside the new installation.
  ; Existing legacy files are copied first and left untouched, so a failed copy never loses data.
  StrCpy $R8 "$LOCALAPPDATA\WindowAnchor"
  StrCpy $R7 "D:\QIAN\WindowAnchor\data"
  ClearErrors
  CreateDirectory "$R7"
  IfErrors wa_data_done
  IfFileExists "$R7\config.json" wa_data_marker
  IfFileExists "$R8\config.json" 0 wa_data_marker
  CopyFiles /SILENT "$R8\*.*" "$R7"
  IfErrors wa_data_done
  IfFileExists "$R7\config.json" 0 wa_data_done
  wa_data_marker:
  CreateDirectory "$R8"
  ClearErrors
  FileOpen $R9 "$R8\storage-location.json" w
  IfErrors wa_data_done
  FileWrite $R9 '{"version":1,"dataDir":"D:\\QIAN\\WindowAnchor\\data"}'
  FileWrite $R9 "$\n"
  FileClose $R9
  wa_data_done:
FunctionEnd

Function SkipIfPassive
  ${IfThen} $PassiveMode = 1  ${|} Abort ${|}
FunctionEnd

Function CreateOrUpdateStartMenuShortcut
  ; We used to use product name as MAINBINARYNAME
  ; migrate old shortcuts to target the new MAINBINARYNAME
  StrCpy $R0 0

  !insertmacro IsShortcutTarget "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk" "$INSTDIR\$OldMainBinaryName"
  Pop $0
  ${If} $0 = 1
    !insertmacro SetShortcutTarget "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    StrCpy $R0 1
  ${EndIf}

  !insertmacro IsShortcutTarget "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\$OldMainBinaryName"
  Pop $0
  ${If} $0 = 1
    !insertmacro SetShortcutTarget "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    StrCpy $R0 1
  ${EndIf}

  ${If} $R0 = 1
    Return
  ${EndIf}

  ${If} $UpdateMode = 1
  ${OrIf} $NoShortcutMode = 1
    Return
  ${EndIf}

  !if "${STARTMENUFOLDER}" != ""
    CreateDirectory "$SMPROGRAMS\$AppStartMenuFolder"
    CreateShortcut "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
  !else
    CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${PRODUCTNAME}.lnk"
  !endif
FunctionEnd

Function CreateOrUpdateDesktopShortcut
  ; We used to use product name as MAINBINARYNAME
  ; migrate old shortcuts to target the new MAINBINARYNAME
  !insertmacro IsShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\$OldMainBinaryName"
  Pop $0
  ${If} $0 = 1
    !insertmacro SetShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Return
  ${EndIf}

  ${If} $UpdateMode = 1
  ${OrIf} $NoShortcutMode = 1
    Return
  ${EndIf}

  CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
  !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
FunctionEnd
