# Start at login for the Edge dashboard, as a Task Scheduler task that runs when you sign in.
# A task starts within seconds; the Startup list (HKCU\...\Run) runs its apps one by one, so the dashboard
# waited about 2 minutes behind OneDrive and Docker Desktop. Runs as you; no admin needed.
#   login-task.ps1 -On <electron.exe> <app folder>   register (or update) the task (the installed app: just its exe)
#   login-task.ps1 -Off                              remove it
param([switch]$On, [switch]$Off, [string]$Exe, [string]$AppDir)
$ErrorActionPreference = 'Stop'
$name = 'Edge Dashboard'

if ($Off) {
  if (Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue) { Unregister-ScheduledTask -TaskName $name -Confirm:$false }
  return
}
if (-not $On -or -not $Exe) { throw 'usage: login-task.ps1 -On <exe> [<app folder>] | -Off' }

$me = "$env:USERDOMAIN\$env:USERNAME"
$action = if ($AppDir) { New-ScheduledTaskAction -Execute $Exe -Argument "`"$AppDir`"" -WorkingDirectory $AppDir }
  else { New-ScheduledTaskAction -Execute $Exe -WorkingDirectory (Split-Path $Exe) }
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $me
# No time limit (the default stops it after 3 days), normal priority (tasks default to below normal),
# and a second copy is ignored (the app also refuses one).
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
  -MultipleInstances IgnoreNew -ExecutionTimeLimit ([TimeSpan]::Zero) -Priority 4
$principal = New-ScheduledTaskPrincipal -UserId $me -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskName $name -Action $action -Trigger $trigger -Settings $settings -Principal $principal `
  -Description 'Starts the Xeneon Edge dashboard when you sign in.' -Force | Out-Null
