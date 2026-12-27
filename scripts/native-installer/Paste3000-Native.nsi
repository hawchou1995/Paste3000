; Per-user, side-by-side NSIS installer for the Windows x64 Paste3000 Slint native exe.
; Independent of the default PasteAtlas/Tauri product: no HKLM writes, no Run keys,
; no production data, no migration, no recursive/bounded-unknown deletes.

!include "MUI2.nsh"

Unicode true
RequestExecutionLevel user

!ifndef PASTE3000_VERSION
  !define PASTE3000_VERSION "0.6.0-alpha.30"
!endif
!ifndef STAGING_DIR
  !error "STAGING_DIR is required (directory containing Paste3000-Native-Alpha.exe)"
!endif
!ifndef OUTPUT_FILE
  !error "OUTPUT_FILE is required (path to the output setup.exe)"
!endif

!define APP_NAME "Paste3000 Native Alpha"
!define APP_ID "Paste3000.Native.Alpha"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Paste3000-Native-Alpha"
!define INSTALL_REL "Programs\Paste3000-Native-Alpha"
!define EXE_NAME "Paste3000-Native-Alpha.exe"
!define LAUNCH_ARGS "--desktop"
!define SHORTCUT_DIR "Paste3000 Native Alpha"
!define SHORTCUT_NAME "Paste3000 Native Alpha.lnk"

Name "${APP_NAME} ${PASTE3000_VERSION}"
OutFile "${OUTPUT_FILE}"
InstallDir "$LOCALAPPDATA\${INSTALL_REL}"
ShowInstDetails nevershow
ShowUninstDetails nevershow

!ifdef ICON_FILE
  Icon "${ICON_FILE}"
  UninstallIcon "${ICON_FILE}"
!endif

!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

Function AssertSafeInstallDir
  ; Exact path equality is the only allowlist: no custom drives, roots,
  ; parent traversal, quotes, or default PasteAtlas directories.
  StrCmp $INSTDIR "$LOCALAPPDATA\${INSTALL_REL}" 0 unsafe
  Return
unsafe:
  MessageBox MB_ICONSTOP "Refusing unsafe install directory: $INSTDIR"
  Abort
FunctionEnd

Function .onInit
  SetShellVarContext current
  StrCpy $INSTDIR "$LOCALAPPDATA\${INSTALL_REL}"
  Call AssertSafeInstallDir
FunctionEnd

Section "Install"
  SetShellVarContext current
  Call AssertSafeInstallDir
  SetOutPath "$INSTDIR"

  File "/oname=${EXE_NAME}" "${STAGING_DIR}\${EXE_NAME}"

  CreateDirectory "$SMPROGRAMS\${SHORTCUT_DIR}"
  CreateShortcut "$SMPROGRAMS\${SHORTCUT_DIR}\${SHORTCUT_NAME}" \
    "$INSTDIR\${EXE_NAME}" "${LAUNCH_ARGS}" "$INSTDIR\${EXE_NAME}" 0

  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Per-user uninstall registration only; never HKLM, never a Run/autostart key.
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${PASTE3000_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "Paste3000"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "AppId" "${APP_ID}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  StrCmp "$INSTDIR" "$LOCALAPPDATA\${INSTALL_REL}" 0 bad_dir
  ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "InstallLocation"
  StrCmp $0 "$INSTDIR" 0 bad_reg

  ; Allowlisted deletes only. No RMDir /r, no wildcard delete, and no access to
  ; %LOCALAPPDATA%\Paste3000-Native or any PasteAtlas/Tauri production file.
  Delete "$SMPROGRAMS\${SHORTCUT_DIR}\${SHORTCUT_NAME}"
  RMDir "$SMPROGRAMS\${SHORTCUT_DIR}"
  Delete "$INSTDIR\${EXE_NAME}"
  Delete "$INSTDIR\uninstall.exe"
  ; RMDir without /r removes the directory only when it is empty, preserving non-owned files.
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  Return

bad_dir:
bad_reg:
  MessageBox MB_ICONSTOP "Refusing uninstall from unexpected location: $INSTDIR"
  Abort
SectionEnd
