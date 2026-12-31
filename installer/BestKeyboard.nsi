; Установщик Best keyboard для Windows (NSIS 3). Собирает его выпуск на GitHub
; (.github/workflows/release.yml), можно и вручную:
;   makensis -DVERSION=2026.12.31 -DSRC=папка_с_BestKeyboard.exe_и_config -DOUT=BestKeyboard_setup.exe installer\BestKeyboard.nsi
;
; Ставит в Program Files\Best keyboard: BestKeyboard.exe и папку config. Настройки, которые уже есть,
; не трогает (кладёт только недостающие файлы). Ярлыки — в меню «Пуск» и, по желанию, на рабочем столе.
; Удаление — через «Приложения» Windows; настройки удаляются, только если согласиться.

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma

!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!ifndef SRC
  !define SRC "..\dist"
!endif
!ifndef OUT
  !define OUT "BestKeyboard_setup.exe"
!endif

!define APP "Best keyboard"
!define EXE "BestKeyboard.exe"
!define REGKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\BestKeyboard"

Name "${APP}"
OutFile "${OUT}"
InstallDir "$PROGRAMFILES64\${APP}"
InstallDirRegKey HKLM "Software\${APP}" "InstallDir"
RequestExecutionLevel admin
BrandingText "${APP} ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1049 "ProductName" "${APP}"
VIAddVersionKey /LANG=1049 "FileDescription" "Установка ${APP}"
VIAddVersionKey /LANG=1049 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1049 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1049 "CompanyName" "Ovolsan"
VIAddVersionKey /LANG=1049 "LegalCopyright" "Ovolsan"

!include "MUI2.nsh"
!include "x64.nsh"

!define MUI_ICON "..\assets\icon.ico"
!define MUI_UNICON "..\assets\icon.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Запустить ${APP}"

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Russian"

; Закрыть запущенную программу: она держит exe, и его нельзя заменить.
!macro CloseApp
  FindWindow $0 "BestKeyboard.Main"
  IntCmp $0 0 +3
    SendMessage $0 ${WM_CLOSE} 0 0
    Sleep 1500
  nsExec::Exec 'taskkill /IM "${EXE}" /F'
  Pop $0
  Sleep 300
!macroend

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "${APP} работает только в 64-битной Windows 10/11."
    Abort
  ${EndIf}
  SetRegView 64
FunctionEnd

Function un.onInit
  SetRegView 64
FunctionEnd

Section "${APP}" SecMain
  SectionIn RO
  !insertmacro CloseApp
  SetOutPath "$INSTDIR"
  File "${SRC}\${EXE}"
  ; Свои настройки и панели остаются: из комплекта — только файлы, которых ещё нет.
  SetOverwrite off
  SetOutPath "$INSTDIR\config"
  File /r "${SRC}\config\*.*"
  SetOverwrite on
  SetOutPath "$INSTDIR"

  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKLM "Software\${APP}" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "${REGKEY}" "DisplayName" "${APP}"
  WriteRegStr HKLM "${REGKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${REGKEY}" "Publisher" "Ovolsan"
  WriteRegStr HKLM "${REGKEY}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKLM "${REGKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${REGKEY}" "URLInfoAbout" "https://github.com/Ovolsan/Best-keyboard"
  WriteRegStr HKLM "${REGKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKLM "${REGKEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKLM "${REGKEY}" "NoModify" 1
  WriteRegDWORD HKLM "${REGKEY}" "NoRepair" 1
  WriteRegDWORD HKLM "${REGKEY}" "EstimatedSize" 9000

  SetShellVarContext all
  CreateShortCut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${EXE}"
SectionEnd

Section "Ярлык на рабочем столе" SecDesktop
  SetShellVarContext all
  CreateShortCut "$DESKTOP\${APP}.lnk" "$INSTDIR\${EXE}"
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecMain} "Программа и панели по умолчанию."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "Значок ${APP} на рабочем столе."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  !insertmacro CloseApp
  ; Автозапуск программы — задача планировщика «Best keyboard».
  nsExec::Exec 'schtasks /Delete /TN "${APP}" /F'
  Pop $0
  SetShellVarContext all
  Delete "$SMPROGRAMS\${APP}.lnk"
  Delete "$DESKTOP\${APP}.lnk"
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\Uninstall.exe"
  IfSilent keep
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Удалить и ваши настройки и панели (папка config)?" IDNO keep
    RMDir /r "$INSTDIR\config"
  keep:
  RMDir "$INSTDIR"
  DeleteRegKey HKLM "${REGKEY}"
  DeleteRegKey HKLM "Software\${APP}"
SectionEnd
