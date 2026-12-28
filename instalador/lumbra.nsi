; Instalador por usuario, sin permisos de administrador. Lo compila scripts/instalador.ps1.
Unicode true
!include MUI2.nsh
Name "Lumbra"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Lumbra"
RequestExecutionLevel user
SetCompressor /SOLID lzma
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumbra"
!define MUI_ICON "${ROOT}\apps\desktop\assets\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\lumbra.exe"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Spanish"
!insertmacro MUI_LANGUAGE "SpanishInternational"
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "PortugueseBR"
!insertmacro MUI_LANGUAGE "French"
!insertmacro MUI_LANGUAGE "Italian"
!insertmacro MUI_LANGUAGE "German"

Section
  ; En silencio la lanza Lumbra al cerrarse: hay que esperar a que suelte sus ficheros.
  IfSilent 0 +2
    Sleep 4000
  SetOutPath "$INSTDIR"
  ClearErrors
  File "${ROOT}\target\release\lumbra.exe"
  IfErrors 0 +2
    Abort "Lumbra está abierta. Ciérrala y vuelve a intentarlo."
  File "${ROOT}\third_party\libmpv\libmpv-2.dll"
  File "${ROOT}\LICENSE"
  File "${ROOT}\TERCEROS.md"
  WriteUninstaller "$INSTDIR\desinstalar.exe"
  CreateShortcut "$SMPROGRAMS\Lumbra.lnk" "$INSTDIR\lumbra.exe"
  WriteRegStr HKCU "${KEY}" "DisplayName" "Lumbra"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\lumbra.exe"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\desinstalar.exe"'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
SectionEnd

; Solo quita lo que instaló. Los perfiles, la biblioteca y el historial se conservan.
Section Uninstall
  Delete "$INSTDIR\lumbra.exe"
  Delete "$INSTDIR\libmpv-2.dll"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\TERCEROS.md"
  Delete "$INSTDIR\desinstalar.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Lumbra.lnk"
  DeleteRegKey HKCU "${KEY}"
  DeleteRegKey HKCU "Software\Classes\AppUserModelId\app.lumbra"
  nsExec::Exec 'schtasks /Delete /TN "Lumbra avisos" /F'
SectionEnd
