; Removes the scheduled tasks and stops the helper. Your layout and logins stay in %LOCALAPPDATA%\EdgeDashboard.
!macro customUnInstall
  ${ifNot} ${isUpdated}
    nsExec::Exec 'powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$LOCALAPPDATA\EdgeDashboard\edge-helper\setup.ps1" -Phase uninstall -Root "$LOCALAPPDATA\EdgeDashboard"'
  ${endIf}
!macroend
