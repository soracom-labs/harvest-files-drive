; ==============================================================================
; Harvest Files Drive - NSIS Installer Script
; ==============================================================================

Unicode True

; --- Definitions ---
!define PRODUCT_NAME "Harvest Files Drive"
!define PRODUCT_PUBLISHER "SORACOM"
!define PRODUCT_WEB_SITE "https://soracom.jp/"
!define PRODUCT_DIR_REGKEY "Software\Microsoft\Windows\CurrentVersion\App Paths\harvest-files-drive.exe"
!define PRODUCT_UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT_NAME}"
!define PRODUCT_UNINST_ROOT_KEY "HKLM"
!define PRODUCT_AUTORUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"

; Version (defaults to reading from Cargo.toml, can be overridden with /DPRODUCT_VERSION=x.x.x)
!ifndef PRODUCT_VERSION
  !searchparse /file "..\Cargo.toml" 'version = "' PRODUCT_VERSION '"'
!endif
!ifndef PRODUCT_VERSION
  !error "PRODUCT_VERSION is not defined and could not be extracted from Cargo.toml."
!endif

; Binary path (can be overridden with /DBIN_PATH=path\to\exe)
!ifndef BIN_PATH
  !define BIN_PATH "..\bin\harvest-files-drive.exe"
!endif

; Target architecture and privilege
RequestExecutionLevel admin

; Modern UI
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"

; --- UI Configuration ---
!define MUI_ICON "..\assets\app.ico"
!define MUI_UNICON "..\assets\app.ico"
!define MUI_ABORTWARNING

; --- Pages ---
; Installer Pages
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES

; Finish Page configuration
; Finish Page configuration (Launch non-elevated as current user)
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT $(FinishRunApp)
!define MUI_FINISHPAGE_RUN_FUNCTION "LaunchAppAsUser"

!define MUI_FINISHPAGE_SHOWREADME ""
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_SHOWREADME_TEXT $(FinishRunConfig)
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION "LaunchConfigGuiAsUser"

!insertmacro MUI_PAGE_FINISH

; Uninstaller Pages
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH

; --- Languages ---
!insertmacro MUI_LANGUAGE "Japanese"
!insertmacro MUI_LANGUAGE "English"

; --- Language Strings ---
LangString WinFspNotFoundMsg ${LANG_JAPANESE} "Harvest Files Drive を使用するには WinFsp が必要です。$\r$\n$\r$\nシステムに WinFsp が見つかりませんでした。$\r$\n今すぐ WinFsp のダウンロードページを開きますか？$\r$\n$\r$\n[はい]: ブラウザでダウンロードページを開いてインストールを中断します$\r$\n[いいえ]: このままインストールを続行します"
LangString WinFspNotFoundMsg ${LANG_ENGLISH}  "Harvest Files Drive requires WinFsp to be installed.$\r$\n$\r$\nWinFsp was not detected on this system.$\r$\nWould you like to open the WinFsp download page now?$\r$\n$\r$\n[Yes]: Open browser and abort installation$\r$\n[No]: Continue installation anyway"

LangString SecMainDesc ${LANG_JAPANESE} "Harvest Files Drive のメイン実行ファイルとリソースです（必須）。"
LangString SecMainDesc ${LANG_ENGLISH}  "Main executable and resources for Harvest Files Drive (Required)."

LangString SecShortcutsDesc ${LANG_JAPANESE} "スタートメニューにショートカットを作成します。"
LangString SecShortcutsDesc ${LANG_ENGLISH}  "Create shortcuts in Start Menu."

LangString SecDesktopDesc ${LANG_JAPANESE} "デスクトップにショートカットを作成します。"
LangString SecDesktopDesc ${LANG_ENGLISH}  "Create a shortcut on Desktop."

LangString SecAutostartDesc ${LANG_JAPANESE} "Windows 起動時にタスクトレイ常駐として自動起動します。"
LangString SecAutostartDesc ${LANG_ENGLISH}  "Automatically start in system tray when Windows starts."

LangString FinishRunApp ${LANG_JAPANESE} "Harvest Files Drive を今すぐ起動する (タスクトレイ)"
LangString FinishRunApp ${LANG_ENGLISH}  "Launch Harvest Files Drive now (System Tray)"

LangString FinishRunConfig ${LANG_JAPANESE} "設定画面 (GUI) を開く"
LangString FinishRunConfig ${LANG_ENGLISH}  "Open Settings (GUI)"

LangString ShortcutTrayName ${LANG_JAPANESE} "Harvest Files Drive"
LangString ShortcutTrayName ${LANG_ENGLISH}  "Harvest Files Drive"

LangString ShortcutConfigName ${LANG_JAPANESE} "Harvest Files Drive 設定"
LangString ShortcutConfigName ${LANG_ENGLISH}  "Harvest Files Drive Settings"

LangString ShortcutUninstallName ${LANG_JAPANESE} "Harvest Files Drive のアンインストール"
LangString ShortcutUninstallName ${LANG_ENGLISH}  "Uninstall Harvest Files Drive"

; --- General Settings ---
Name "${PRODUCT_NAME} ${PRODUCT_VERSION}"
OutFile "..\dist\harvest-files-drive-setup-${PRODUCT_VERSION}.exe"
InstallDir "$PROGRAMFILES64\harvest-files-drive"
InstallDirRegKey HKLM "${PRODUCT_DIR_REGKEY}" ""
ShowInstDetails show
ShowUnInstDetails show

; --- Functions ---
Function .onInit
  ; Check if 64-bit Windows
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "Harvest Files Drive requires 64-bit Windows."
    Abort
  ${EndIf}

  ; Check WinFsp runtime
  Var /GLOBAL WinFspFound
  StrCpy $WinFspFound "0"

  ; 1. Check registry (Native 64-bit and WOW6432Node)
  SetRegView 64
  ReadRegStr $0 HKLM "SOFTWARE\WinFsp" "InstallDir"
  ${If} $0 != ""
    StrCpy $WinFspFound "1"
  ${EndIf}

  ${If} $WinFspFound == "0"
    SetRegView 32
    ReadRegStr $0 HKLM "SOFTWARE\WinFsp" "InstallDir"
    ${If} $0 != ""
      StrCpy $WinFspFound "1"
    ${EndIf}
  ${EndIf}
  SetRegView 64

  ; 2. Fallback check filesystem
  ${If} $WinFspFound == "0"
    ${If} ${FileExists} "$PROGRAMFILES64\WinFsp\bin\winfsp-x64.dll"
    ${OrIf} ${FileExists} "$PROGRAMFILES\WinFsp\bin\winfsp-x64.dll"
    ${OrIf} ${FileExists} "C:\Program Files (x86)\WinFsp\bin\winfsp-x64.dll"
    ${OrIf} ${FileExists} "C:\Program Files\WinFsp\bin\winfsp-x64.dll"
      StrCpy $WinFspFound "1"
    ${EndIf}
  ${EndIf}

  ; Alert if WinFsp is not installed
  ${If} $WinFspFound == "0"
    MessageBox MB_YESNO|MB_ICONEXCLAMATION $(WinFspNotFoundMsg) IDYES open_url IDNO continue_setup
    open_url:
      ExecShell "open" "https://winfsp.dev/rel/"
      Abort
    continue_setup:
  ${EndIf}
FunctionEnd

Function LaunchAppAsUser
  ; Launch non-elevated by delegating shortcut execution to desktop explorer.exe
  ${If} ${FileExists} "$SMPROGRAMS\Harvest Files Drive\$(ShortcutTrayName).lnk"
    Exec '"$WINDIR\explorer.exe" "$SMPROGRAMS\Harvest Files Drive\$(ShortcutTrayName).lnk"'
  ${Else}
    Exec '"$WINDIR\explorer.exe" "$INSTDIR\harvest-files-drive.exe"'
  ${EndIf}
FunctionEnd

Function LaunchConfigGuiAsUser
  ; Launch non-elevated by delegating shortcut execution to desktop explorer.exe
  ${If} ${FileExists} "$SMPROGRAMS\Harvest Files Drive\$(ShortcutConfigName).lnk"
    Exec '"$WINDIR\explorer.exe" "$SMPROGRAMS\Harvest Files Drive\$(ShortcutConfigName).lnk"'
  ${Else}
    Exec '"$INSTDIR\harvest-files-drive.exe" config gui'
  ${EndIf}
FunctionEnd

Function un.onInit
  ; 実行中のプロセスがあれば終了
  nsExec::Exec 'taskkill /F /IM harvest-files-drive.exe'
FunctionEnd

; --- Component Sections ---
Section "!$(SecMainDesc)" SecMain
  SectionIn RO ; Read-Only (Required)

  SetOutPath "$INSTDIR"
  SetOverwrite ifnewer

  ; Copy files
  File "/oname=harvest-files-drive.exe" "${BIN_PATH}"
  File "..\assets\app.ico"
  File "..\LICENSE"

  ; Create uninstaller
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Registry for App Paths
  WriteRegStr HKLM "${PRODUCT_DIR_REGKEY}" "" "$INSTDIR\harvest-files-drive.exe"
  WriteRegStr HKLM "${PRODUCT_DIR_REGKEY}" "Path" "$INSTDIR;$PROGRAMFILES64\WinFsp\bin;C:\Program Files (x86)\WinFsp\bin"

  ; Registry for Add/Remove Programs
  WriteRegStr ${PRODUCT_UNINST_ROOT_KEY} "${PRODUCT_UNINST_KEY}" "DisplayName" "${PRODUCT_NAME}"
  WriteRegStr ${PRODUCT_UNINST_ROOT_KEY} "${PRODUCT_UNINST_KEY}" "UninstallString" "$INSTDIR\uninstall.exe"
  WriteRegStr ${PRODUCT_UNINST_ROOT_KEY} "${PRODUCT_UNINST_KEY}" "DisplayIcon" "$INSTDIR\app.ico"
  WriteRegStr ${PRODUCT_UNINST_ROOT_KEY} "${PRODUCT_UNINST_KEY}" "DisplayVersion" "${PRODUCT_VERSION}"
  WriteRegStr ${PRODUCT_UNINST_ROOT_KEY} "${PRODUCT_UNINST_KEY}" "URLInfoAbout" "${PRODUCT_WEB_SITE}"
  WriteRegStr ${PRODUCT_UNINST_ROOT_KEY} "${PRODUCT_UNINST_KEY}" "Publisher" "${PRODUCT_PUBLISHER}"

  ; Estimate installed size
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD ${PRODUCT_UNINST_ROOT_KEY} "${PRODUCT_UNINST_KEY}" "EstimatedSize" "$0"
SectionEnd

Section "$(SecShortcutsDesc)" SecShortcuts
  CreateDirectory "$SMPROGRAMS\Harvest Files Drive"
  CreateShortcut "$SMPROGRAMS\Harvest Files Drive\$(ShortcutTrayName).lnk" "$INSTDIR\harvest-files-drive.exe" "tray" "$INSTDIR\app.ico" 0
  CreateShortcut "$SMPROGRAMS\Harvest Files Drive\$(ShortcutConfigName).lnk" "$INSTDIR\harvest-files-drive.exe" "config gui" "$INSTDIR\app.ico" 0
  CreateShortcut "$SMPROGRAMS\Harvest Files Drive\$(ShortcutUninstallName).lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\uninstall.exe" 0
SectionEnd

Section "$(SecDesktopDesc)" SecDesktop
  CreateShortcut "$DESKTOP\$(ShortcutTrayName).lnk" "$INSTDIR\harvest-files-drive.exe" "tray" "$INSTDIR\app.ico" 0
SectionEnd

Section "$(SecAutostartDesc)" SecAutostart
  ; Register to Run key for current user
  WriteRegStr HKCU "${PRODUCT_AUTORUN_KEY}" "HarvestFilesDrive" '"$INSTDIR\harvest-files-drive.exe" tray'
SectionEnd

; Component Descriptions
!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecMain} $(SecMainDesc)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecShortcuts} $(SecShortcutsDesc)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} $(SecDesktopDesc)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecAutostart} $(SecAutostartDesc)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

; --- Uninstaller Section ---
Section "Uninstall"
  ; Remove autostart entry
  DeleteRegValue HKCU "${PRODUCT_AUTORUN_KEY}" "HarvestFilesDrive"

  ; Remove shortcuts
  Delete "$DESKTOP\$(ShortcutTrayName).lnk"
  Delete "$SMPROGRAMS\Harvest Files Drive\$(ShortcutTrayName).lnk"
  Delete "$SMPROGRAMS\Harvest Files Drive\$(ShortcutConfigName).lnk"
  Delete "$SMPROGRAMS\Harvest Files Drive\$(ShortcutUninstallName).lnk"
  RMDir "$SMPROGRAMS\Harvest Files Drive"

  ; Remove application files
  Delete "$INSTDIR\harvest-files-drive.exe"
  Delete "$INSTDIR\app.ico"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  ; Remove registry keys
  DeleteRegKey HKLM "${PRODUCT_DIR_REGKEY}"
  DeleteRegKey ${PRODUCT_UNINST_ROOT_KEY} "${PRODUCT_UNINST_KEY}"

  SetAutoClose true
SectionEnd