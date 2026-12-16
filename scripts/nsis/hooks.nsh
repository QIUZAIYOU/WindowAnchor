; WindowAnchor installer hooks (NSIS). Included by the pinned Tauri template.
!macro NSIS_HOOK_POSTINSTALL
  ; Keep a desktop shortcut for both interactive and passive installs.
  Call CreateOrUpdateDesktopShortcut
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Stop the tray process by its exact image name before NSIS checks for it.
  ; The Tauri installer runs this hook for uninstall and for /UPDATE installs.
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM "${MAINBINARYNAME}.exe" /T'
  Pop $0
  Sleep 500
!macroend
