; Copyright (C) 2026 Bruno Macherel
; SPDX-License-Identifier: GPL-3.0-or-later
;
; Installer for vcam on Windows, built with NSIS by scripts/package-windows.sh:
;   makensis -DVERSION=<version> -DSTAGE=<staged release folder> -DVCREDIST=<VC_redist.x64.exe>
;            -DOUTFILE=<setup.exe> vcam.nsi
;
; Installs to C:\Program Files\vcam, registers the virtual camera's media source
; (vcam_camera.dll) for the Windows Camera Frame Server (which only reads machine-wide
; registrations: hence administrator rights), installs or updates the Visual C++ runtime that
; ONNX Runtime needs, adds Start menu shortcuts and, if chosen, starts vcam at login. Settings
; stay per user, in %APPDATA%\vcam; the uninstaller leaves them (and the runtime, which other
; apps may use).

Unicode true
!include "MUI2.nsh"
!include "x64.nsh"
!include "LogicLib.nsh"

!ifndef VERSION | STAGE | VCREDIST | OUTFILE
  !error "pass -DVERSION=... -DSTAGE=... -DVCREDIST=... -DOUTFILE=..."
!endif

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\vcam"
; "Start with Windows", also toggled from vcam's tray icon.
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"

Name "vcam ${VERSION}"
OutFile "${OUTFILE}"
InstallDir "$PROGRAMFILES64\vcam"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
BrandingText "vcam ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "vcam"
VIAddVersionKey "FileDescription" "vcam installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright (C) 2026 Bruno Macherel, GPL-3.0-or-later"

!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Start vcam now"
!define MUI_FINISHPAGE_RUN_FUNCTION StartVcam
!define MUI_FINISHPAGE_SHOWREADME ""
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION OpenSettings
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Open vcam's settings (once vcam runs)"
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED

!insertmacro MUI_PAGE_LICENSE "${STAGE}\LICENSE"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; vcam with no window (log in %LOCALAPPDATA%\vcam\vcam.log): what the shortcuts run.
!macro VcamShortcut path
  CreateShortcut "${path}" "$SYSDIR\conhost.exe" '--headless "$INSTDIR\vcam-background.cmd"' \
    "$INSTDIR\vcam.exe" 0 SW_SHOWMINIMIZED "" "vcam virtual camera"
!macroend

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "vcam needs 64-bit Windows."
    Abort
  ${EndIf}
  SetRegView 64
  ReadRegStr $0 HKLM "SOFTWARE\Microsoft\Windows NT\CurrentVersion" "CurrentBuildNumber"
  ${If} $0 < 22000
    MessageBox MB_ICONEXCLAMATION|MB_OKCANCEL \
      "The VCam virtual camera needs Windows 11: on this Windows, vcam can't provide a camera.$\n$\nInstall anyway?" \
      IDOK +2
    Abort
  ${EndIf}
FunctionEnd

; Started through Explorer, so that vcam runs as the user, not as administrator like the installer.
Function StartVcam
  Exec '"$WINDIR\explorer.exe" "$SMPROGRAMS\vcam\vcam.lnk"'
FunctionEnd

; Also through Explorer, so that the browser doesn't run as administrator.
Function OpenSettings
  Exec '"$WINDIR\explorer.exe" "$SMPROGRAMS\vcam\vcam settings.lnk"'
FunctionEnd

Function StopVcam
  nsExec::Exec 'taskkill /F /IM vcam.exe'
  Pop $0
  Sleep 500
FunctionEnd

Section "vcam (required)" SecMain
  SectionIn RO
  ${DisableX64FSRedirection}
  SetRegView 64
  Call StopVcam

  SetOutPath "$INSTDIR"
  ; The Frame Server may still hold the DLL of a previous version: a loaded DLL can't be
  ; overwritten, but it can be renamed (and deleted at the next restart).
  ${If} ${FileExists} "$INSTDIR\vcam_camera.dll"
    ExecWait '"$SYSDIR\regsvr32.exe" /s /u "$INSTDIR\vcam_camera.dll"'
    Delete "$INSTDIR\vcam_camera.dll.old"
    Rename "$INSTDIR\vcam_camera.dll" "$INSTDIR\vcam_camera.dll.old"
    Delete /REBOOTOK "$INSTDIR\vcam_camera.dll.old"
  ${EndIf}
  File /r /x install.ps1 "${STAGE}\*.*"

  ; The camera DLL's diagnostic log goes to %ProgramData%\vcam: writable by the Frame Server's
  ; account (Local Service) and by users (the DLL can also load in apps).
  SetShellVarContext all ; $APPDATA is then %ProgramData%
  CreateDirectory "$APPDATA\vcam"
  nsExec::Exec 'icacls "$APPDATA\vcam" /grant *S-1-5-19:(OI)(CI)M *S-1-5-32-545:(OI)(CI)M'
  Pop $1
  SetShellVarContext current

  ExecWait '"$SYSDIR\regsvr32.exe" /s "$INSTDIR\vcam_camera.dll"' $0
  ${If} $0 != 0
    MessageBox MB_ICONSTOP "Registering the VCam camera failed (regsvr32 exit code $0)."
  ${EndIf}

  ; The Visual C++ runtime, for ONNX Runtime. Run every time rather than only when its DLLs are
  ; missing: an old runtime has them too, but ONNX Runtime needs a recent one. With the same or
  ; a newer version installed, it does nothing.
  DetailPrint "Installing the Microsoft Visual C++ runtime..."
  InitPluginsDir
  File "/oname=$PLUGINSDIR\VC_redist.x64.exe" "${VCREDIST}"
  ExecWait '"$PLUGINSDIR\VC_redist.x64.exe" /install /quiet /norestart' $0
  Delete "$PLUGINSDIR\VC_redist.x64.exe"
  ${If} $0 == 3010
    SetRebootFlag true ; installed, finished by a restart
  ${ElseIf} $0 != 0
  ${AndIf} $0 != 1638 ; a newer version is installed
    MessageBox MB_ICONEXCLAMATION \
      "Installing the Microsoft Visual C++ runtime failed (code $0); vcam needs it. Install it with:$\n$\nwinget install Microsoft.VCRedist.2015+.x64"
  ${EndIf}

  ; Starting at login is the Run value now (SecStartup sets it back), no longer a Startup
  ; folder shortcut.
  Delete "$SMSTARTUP\vcam.lnk"
  DeleteRegValue HKCU "${RUN_KEY}" "vcam"

  CreateDirectory "$SMPROGRAMS\vcam"
  !insertmacro VcamShortcut "$SMPROGRAMS\vcam\vcam.lnk"
  ; The settings page, as an app window when a Chromium-based browser (such as Edge, which
  ; comes with Windows) is installed. conhost --headless: no console window.
  Delete "$SMPROGRAMS\vcam\vcam settings.url" ; older versions' shortcut
  CreateShortcut "$SMPROGRAMS\vcam\vcam settings.lnk" "$SYSDIR\conhost.exe" \
    '--headless "$INSTDIR\vcam.exe" --open-settings' "$INSTDIR\vcam.exe" 0 SW_SHOWMINIMIZED "" \
    "vcam's settings"
  CreateShortcut "$SMPROGRAMS\vcam\Uninstall vcam.lnk" "$INSTDIR\uninstall.exe"

  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayName" "vcam"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "Publisher" "vcam"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\vcam.exe"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINSTALL_KEY}" "NoRepair" 1
  ${EnableX64FSRedirection}
SectionEnd

Section "Start vcam when I log in" SecStartup
  ${DisableX64FSRedirection}
  WriteRegStr HKCU "${RUN_KEY}" "vcam" '"$SYSDIR\conhost.exe" --headless "$INSTDIR\vcam-background.cmd"'
  ${EnableX64FSRedirection}
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecMain} "vcam, its VCam virtual camera and Start menu shortcuts."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecStartup} "Start vcam with no window when you log in. It only uses your camera while an app watches VCam. Its tray icon can change this later."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Function un.onInit
  SetRegView 64
FunctionEnd

Section "Uninstall"
  ${DisableX64FSRedirection}
  nsExec::Exec 'taskkill /F /IM vcam.exe'
  Pop $0
  Sleep 500
  ExecWait '"$SYSDIR\regsvr32.exe" /s /u "$INSTDIR\vcam_camera.dll"'

  Delete "$SMSTARTUP\vcam.lnk"
  DeleteRegValue HKCU "${RUN_KEY}" "vcam"
  RMDir /r "$SMPROGRAMS\vcam"
  DeleteRegKey HKLM "${UNINSTALL_KEY}"

  ; The Frame Server may still hold the DLL: then it goes at the next restart.
  Delete /REBOOTOK "$INSTDIR\vcam_camera.dll"
  Delete /REBOOTOK "$INSTDIR\vcam_camera.dll.old"
  Delete "$INSTDIR\uninstall.exe"
  RMDir /r /REBOOTOK "$INSTDIR"
  ${EnableX64FSRedirection}
SectionEnd
