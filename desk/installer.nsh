; Paja's Windows installer also installs `paja.exe` next to Desk and puts that folder on
; the user's PATH, so the CLI and the Claude Code plugin work without a separate install.
; Uninstalling takes the folder off PATH again. The folder reaches PowerShell through an
; environment variable, so no path needs quoting, and Path is edited in the registry as
; written (`%VAR%` entries stay unexpanded). Setting and clearing a dummy variable tells
; running programs that the environment changed. `$$` is a literal `$` for PowerShell.

; Up to 0.6.0 the app was called "Paja Desk", which Tauri uses for the install folder, the
; Start menu shortcut and the uninstall entry; now it is "Paja", so an upgrade would otherwise
; leave the old app installed beside the new one, with its folder still on PATH ahead of the
; new one. Before installing, PREINSTALL removes that old install. Unless the install is silent
; or passive it says so first (Cancel stops the install). It runs the old uninstaller silently
; and in place (`_?=` makes ExecWait wait for it): that closes the old app if it runs, takes
; the old folder off PATH and keeps Desk's data, since the identifier and so the data folder
; stay the same. A failed uninstall stops the install rather than leave two, and an old entry
; without its uninstaller is reported. A `paja.exe` still running from the old folder (when
; that isn't also the new install folder), or anything else left in it, is deleted at the next
; restart, without asking for one. Tauri has made the install folder before the hook, so stopping removes it
; again if empty, and going on makes it again in case it was the old one. Everything here is
; in the macro, which Tauri expands inside its install section, after the variables, plugins
; and defines it uses exist.

!macro NSIS_HOOK_PREINSTALL
  ReadRegStr $R8 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Paja Desk" "InstallLocation"
  StrCpy $R9 $R8 1
  ${If} $R9 == '"'
    StrCpy $R8 $R8 -1 1
  ${EndIf}
  ${If} $R8 != ""
  ${AndIfNot} ${FileExists} "$R8\uninstall.exe"
  ${AndIfNot} ${Silent}
    MessageBox MB_ICONEXCLAMATION "Paja Desk's uninstaller is missing from $R8. After installing, remove Paja Desk under Installed apps and that folder from your PATH."
  ${ElseIf} $R8 != ""
  ${AndIf} ${FileExists} "$R8\uninstall.exe"
    ${IfNot} ${Silent}
    ${AndIf} $PassiveMode != 1
      ${If} ${Cmd} `MessageBox MB_OKCANCEL|MB_ICONINFORMATION "Paja Desk is now called Paja. Installing Paja removes Paja Desk from $R8 first, and closes it if it is open; your data stays." IDCANCEL`
        RMDir $INSTDIR
        Abort
      ${EndIf}
    ${EndIf}
    ClearErrors
    ExecWait '"$R8\uninstall.exe" /S _?=$R8' $R9
    ${If} ${Errors}
    ${OrIf} $R9 <> 0
      ${IfNot} ${Silent}
        MessageBox MB_ICONSTOP "Paja could not remove Paja Desk from $R8. Uninstall Paja Desk under Installed apps, then run this installer again."
      ${EndIf}
      RMDir $INSTDIR
      Abort
    ${EndIf}
    Delete "$R8\uninstall.exe"
    ${If} $R8 != $INSTDIR
      ; What stays behind needs no restart, since the old folder is off PATH: a `paja.exe` still
      ; running (Claude Code's `paja mcp`, say) or a file something else left there is removed at
      ; the next restart, but the finish page doesn't ask for one unless the flag was set before.
      StrCpy $R9 0
      ${If} ${RebootFlag}
        StrCpy $R9 1
      ${EndIf}
      Delete /REBOOTOK "$R8\paja.exe"
      RMDir /REBOOTOK "$R8"
      ${If} $R9 == 0
        SetRebootFlag false
      ${EndIf}
    ${EndIf}
    DeleteRegKey HKCU "Software\${MANUFACTURER}\Paja Desk"
    SetOutPath $INSTDIR
  ${EndIf}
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
