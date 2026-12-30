; Resh Voice — установщик NSIS
; Собирается: makensis.exe resh-voice.nsi
; Программа portable по устройству: все данные лежат в папке установки,
; поэтому ставим в локальный профиль без прав администратора.

!define APPNAME "Resh Voice"
!define VERSION "0.9.4"
!define PUBLISHER "Resh Team"
!define URL "https://resh-team.ru"

!include "MUI2.nsh"

Name "${APPNAME}"
OutFile "resh-voice-setup-${VERSION}.exe"
Unicode true
InstallDir "$LOCALAPPDATA\Programs\Resh Voice"
InstallDirRegKey HKCU "Software\ReshVoice" "InstallDir"
RequestExecutionLevel user

!define MUI_ABORTWARNING
!define MUI_ICON "..\icon.ico"
!define MUI_UNICON "..\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\resh-voice.exe"
!define MUI_FINISHPAGE_RUN_TEXT "$(RUN_TEXT)"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "..\LICENSE"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "Russian"
!insertmacro MUI_LANGUAGE "English"

; двуязычные строки: NSIS сам выберет язык по языку системы
LangString RUN_TEXT ${LANG_RUSSIAN} "Запустить Resh Voice"
LangString RUN_TEXT ${LANG_ENGLISH} "Run Resh Voice"
LangString UNINSTALL_LINK ${LANG_RUSSIAN} "Удалить Resh Voice"
LangString UNINSTALL_LINK ${LANG_ENGLISH} "Uninstall Resh Voice"
LangString WIPE_CONFIRM ${LANG_RUSSIAN} "Удалить также журнал, настройки и скачанные модели?$\n$\nДа — папка будет стёрта полностью.$\nНет — программа удалена, но ваши данные останутся в $INSTDIR."
LangString WIPE_CONFIRM ${LANG_ENGLISH} "Also delete the journal, settings and downloaded models?$\n$\nYes — the folder will be erased completely.$\nNo — the program is removed, but your data stays in $INSTDIR."

Section "Install"
    SetOutPath "$INSTDIR"
    ; завершить работающую копию, если она есть
    ExecWait 'taskkill /F /IM resh-voice.exe' $0
    File "..\target\release\resh-voice.exe"
    File "..\LICENSE"
    File "..\README.md"

    WriteUninstaller "$INSTDIR\uninstall.exe"

    CreateDirectory "$SMPROGRAMS\Resh Voice"
    CreateShortcut "$SMPROGRAMS\Resh Voice\Resh Voice.lnk" "$INSTDIR\resh-voice.exe"
    CreateShortcut "$SMPROGRAMS\Resh Voice\$(UNINSTALL_LINK).lnk" "$INSTDIR\uninstall.exe"
    CreateShortcut "$DESKTOP\Resh Voice.lnk" "$INSTDIR\resh-voice.exe"

    WriteRegStr HKCU "Software\ReshVoice" "InstallDir" "$INSTDIR"
    ; запись в «Установка и удаление программ»
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\ReshVoice" "DisplayName" "${APPNAME}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\ReshVoice" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\ReshVoice" "Publisher" "${PUBLISHER}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\ReshVoice" "URLInfoAbout" "${URL}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\ReshVoice" "UninstallString" "$INSTDIR\uninstall.exe"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\ReshVoice" "DisplayIcon" "$INSTDIR\resh-voice.exe"
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\ReshVoice" "NoModify" 1
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\ReshVoice" "NoRepair" 1
SectionEnd

Section "Uninstall"
    ExecWait 'taskkill /F /IM resh-voice.exe' $0
    Delete "$INSTDIR\resh-voice.exe"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\README.md"
    Delete "$INSTDIR\uninstall.exe"

    Delete "$SMPROGRAMS\Resh Voice\Resh Voice.lnk"
    Delete "$SMPROGRAMS\Resh Voice\$(UNINSTALL_LINK).lnk"
    RMDir "$SMPROGRAMS\Resh Voice"
    Delete "$DESKTOP\Resh Voice.lnk"

    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\ReshVoice"
    DeleteRegKey HKCU "Software\ReshVoice"

    ; внимание: данные пользователя (журнал, конфиг, модели) НЕ удаляем —
    ; они лежат в этой же папке и могут быть нужны. Спросим:
    IfSilent keep
    MessageBox MB_YESNO|MB_ICONQUESTION "$(WIPE_CONFIRM)" IDYES wipe IDNO keep
    wipe:
        RMDir /r "$INSTDIR"
        Goto done
    keep:
        ; убираем папку только если она опустела
        RMDir "$INSTDIR"
    done:
SectionEnd
