; Paja's Windows installer also installs `paja.exe` next to Desk and puts that folder on
; the user's PATH, so the CLI and the Claude Code plugin work without a separate install.
; Uninstalling takes the folder off PATH again. The folder reaches PowerShell through an
; environment variable, so no path needs quoting, and Path is edited in the registry as
; written (`%VAR%` entries stay unexpanded). Setting and clearing a dummy variable tells
; running programs that the environment changed. `$$` is a literal `$` for PowerShell.

; Up to 0.6.0 the app was called "Paja Desk", which Tauri uses for the install folder, the
; Start menu shortcut and the uninstall entry; now it is "Paja", so an upgrade would otherwise
; leave the old app installed beside the new one, with its folder still on PATH ahead of the
; new one. Before installing, PREINSTALL removes that old install: it asks to close the old app
; if it runs (cancelling stops the install), then runs the old uninstaller silently and in
; place (`_?=` makes ExecWait wait for it), which takes the old folder off PATH and keeps
; Desk's data, since the identifier and so the data folder stay the same. It is a function so
; the labels of Tauri's app check don't clash with those of the check in the install section,
; and the install folder is made again afterwards in case it was the old one.

Function PajaRemoveDeskInstall
  ReadRegStr $R8 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Paja Desk" "InstallLocation"
  StrCpy $R9 $R8 1
  ${If} $R9 == '"'
    StrCpy $R8 $R8 -1 1
  ${EndIf}
  ${If} $R8 != ""
  ${AndIf} ${FileExists} "$R8\uninstall.exe"
    !insertmacro CheckIfAppIsRunning "$R8\paja-desk.exe" "Paja Desk"
    ExecWait '"$R8\uninstall.exe" /S _?=$R8' $R9
    ${If} $R9 = 0
      Delete "$R8\uninstall.exe"
      RMDir "$R8"
    ${EndIf}
  ${EndIf}
FunctionEnd

!macro NSIS_HOOK_PREINSTALL
  Call PajaRemoveDeskInstall
  SetOutPath $INSTDIR
!macroend

!macro NSIS_HOOK_POSTINSTALL
  System::Call 'Kernel32::SetEnvironmentVariable(t "PAJA_DESK_DIR", t "$INSTDIR")i'
  nsExec::Exec `powershell.exe -NoProfile -NonInteractive -Command "$$d = $$env:PAJA_DESK_DIR; $$k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment'); $$p = [string]$$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames'); $$parts = @($$p -split ';' | Where-Object { $$_ }); if ($$parts -notcontains $$d) { $$k.SetValue('Path', (@($$parts + $$d) -join ';'), 'ExpandString'); [Environment]::SetEnvironmentVariable('PAJA_DESK_REFRESH', '1', 'User'); [Environment]::SetEnvironmentVariable('PAJA_DESK_REFRESH', $$null, 'User') }"`
  Pop $0
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  System::Call 'Kernel32::SetEnvironmentVariable(t "PAJA_DESK_DIR", t "$INSTDIR")i'
  nsExec::Exec `powershell.exe -NoProfile -NonInteractive -Command "$$d = $$env:PAJA_DESK_DIR; $$k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment'); $$p = [string]$$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames'); $$parts = @($$p -split ';' | Where-Object { $$_ }); $$kept = @($$parts | Where-Object { $$_ -ne $$d }); if ($$kept.Count -ne $$parts.Count) { $$k.SetValue('Path', ($$kept -join ';'), 'ExpandString'); [Environment]::SetEnvironmentVariable('PAJA_DESK_REFRESH', '1', 'User'); [Environment]::SetEnvironmentVariable('PAJA_DESK_REFRESH', $$null, 'User') }"`
  Pop $0
!macroend
