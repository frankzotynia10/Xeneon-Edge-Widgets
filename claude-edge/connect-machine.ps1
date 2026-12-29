# Shows Claude sessions from another machine on the widget: keeps an SSH connection open that carries that
# machine's localhost:6795 to the Edge helper on this PC. Runs as you, no admin needed. Safe to run twice.
#   powershell -ExecutionPolicy Bypass -File claude-edge\connect-machine.ps1 you@machine            add
#   powershell -ExecutionPolicy Bypass -File claude-edge\connect-machine.ps1 you@machine -Remove    take out
param(
  [Parameter(Mandatory = $true, Position = 0)][ValidatePattern('^[A-Za-z0-9_][A-Za-z0-9_.@-]*$')][string]$Target,
  [switch]$Remove
)
$ErrorActionPreference = 'Stop'
$taskName = "Edge Claude Tunnel $Target"
$forward = '127.0.0.1:6795:127.0.0.1:6795'
$vbs = Join-Path $PSScriptRoot 'tunnel.vbs'

# Take out the old task and its connection first, so running this again starts fresh.
$old = Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
if ($old) {
  Stop-ScheduledTask -TaskName $taskName
  Unregister-ScheduledTask -TaskName $taskName -Confirm:$false
}
Get-CimInstance Win32_Process -Filter "Name='wscript.exe' OR Name='ssh.exe'" |
  Where-Object { $_.CommandLine -and $_.CommandLine.TrimEnd(' ', '"').EndsWith(" $Target") -and ($_.CommandLine.Contains($forward) -or $_.CommandLine.Contains($vbs)) } |
  Sort-Object Name -Descending | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
if ($Remove) { Write-Host "Disconnected $Target."; exit 0 }

$ssh = (Get-Command ssh.exe -ErrorAction SilentlyContinue).Source
if (-not $ssh) { Write-Host 'Windows'' OpenSSH client is missing: add it under Settings > System > Optional features.'; exit 1 }

# The task can't answer a prompt, so signing in has to work without one.
$ErrorActionPreference = 'Continue'
& $ssh -o BatchMode=yes -o ConnectTimeout=10 $Target exit
$ok = $LASTEXITCODE -eq 0
$ErrorActionPreference = 'Stop'
if (-not $ok) {
  Write-Host @"

SSH can't sign in to $Target without a prompt yet. Do this once, then run this script again:
  1. Only if you have no key yet (no .pub file in $HOME\.ssh). Leave the passphrase empty:
       ssh-keygen -t ed25519
  2. Put the key on the other machine (asks for your password there):
       type `$HOME\.ssh\id_ed25519.pub | ssh $Target "mkdir -p ~/.ssh && cat >> ~/.ssh/authorized_keys && chmod 700 ~/.ssh && chmod 600 ~/.ssh/authorized_keys"
"@
  exit 1
}

$action = New-ScheduledTaskAction -Execute "$env:WINDIR\System32\wscript.exe" -Argument "`"$vbs`" $Target" -WorkingDirectory $PSScriptRoot
$me = "$env:USERDOMAIN\$env:USERNAME"
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable `
  -MultipleInstances IgnoreNew -ExecutionTimeLimit ([TimeSpan]::Zero)
$principal = New-ScheduledTaskPrincipal -UserId $me -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskName $taskName -Action $action -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $me) -Settings $settings `
  -Principal $principal -Description "Carries Claude session status from $Target to the Xeneon Edge." -Force | Out-Null
Start-ScheduledTask -TaskName $taskName
Write-Host "Connected $Target. New Claude sessions there (with the edge-sessions plugin) show on the widget."
