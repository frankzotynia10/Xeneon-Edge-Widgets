# Used by the installed app (installer/boot.js), not by a git checkout. Runs as you, no admin needed.
#   before     stops the helper; with -First also a dashboard running from a checkout, and prints OLD=<that checkout>
#   after      points the scheduled tasks and the Claude hook at the installed files, and starts the helper
#   undo       after a failed setup: starts what was running before
#   uninstall  takes the tasks out and stops the helper
param([Parameter(Mandatory = $true)][ValidateSet('before', 'after', 'undo', 'uninstall')][string]$Phase,
  [Parameter(Mandatory = $true)][string]$Root, [switch]$First)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
$ignoreCase = [StringComparison]::OrdinalIgnoreCase

# The checkout the helper's or the dashboard's task runs from, or a dashboard that's open right now.
function Find-Old {
  $found = @()
  foreach ($a in (Get-ScheduledTask -TaskName 'Edge Widget Helpers', 'Edge Dashboard' -ErrorAction SilentlyContinue | ForEach-Object { $_.Actions })) {
    if ($a.Arguments) { $found += Split-Path (Split-Path $a.Arguments.Trim('"')) ; $found += Split-Path $a.Arguments.Trim('"') }
  }
  foreach ($p in Get-CimInstance Win32_Process -Filter "Name='electron.exe'") {
    $i = if ($p.ExecutablePath) { $p.ExecutablePath.IndexOf('\edge-dashboard\node_modules\', $ignoreCase) } else { -1 }
    if ($i -gt 0) { $found += $p.ExecutablePath.Substring(0, $i) }
  }
  $found | Where-Object { $_ -and -not $_.TrimEnd('\').Equals($Root.TrimEnd('\'), $ignoreCase) -and (Test-Path -LiteralPath (Join-Path $_ 'edge-dashboard\main.js')) } | Select-Object -First 1
}

# taskkill's complaints (a child that's already gone) would count as errors here.
function Stop-Tree([int]$id) { $ErrorActionPreference = 'Continue'; & taskkill.exe /PID $id /T /F 2>&1 | Out-Null }

# The helper's processes of one folder: the one in the pid file (made sure it's really the helper), and any other.
function Get-Helper([string]$dir) {
  $id = 0
  $file = Join-Path $dir 'edge-helper\edge-helper.pid'
  if (Test-Path -LiteralPath $file) { [void][int]::TryParse("$(Get-Content -LiteralPath $file -Raw)".Trim(), [ref]$id) }
  Get-CimInstance Win32_Process -Filter "Name='node.exe'" | Where-Object { $_.CommandLine -and (
    ($_.ProcessId -eq $id -and $_.CommandLine -like '*edge-helper*index.js*') -or
    $_.CommandLine.IndexOf((Join-Path $dir 'edge-helper\index.js'), $ignoreCase) -ge 0) }
}
# The watchdog goes first: one that's halfway through its check would start the helper again.
function Stop-Helper([string]$dir) {
  Get-CimInstance Win32_Process -Filter "Name='node.exe'" |
    Where-Object { $_.CommandLine -and $_.CommandLine.IndexOf((Join-Path $dir 'edge-helper\watchdog.js'), $ignoreCase) -ge 0 } |
    ForEach-Object { Stop-Tree $_.ProcessId }
  foreach ($p in Get-Helper $dir) { Stop-Tree $p.ProcessId }
}

try {
if ($Phase -eq 'before') {
  $o = if ($First) { Find-Old }
  # Its task would start the helper again in the middle of this. "after" and "undo" turn it back on.
  Get-ScheduledTask -TaskName 'Edge Widget Helpers' -ErrorAction SilentlyContinue | Disable-ScheduledTask | Out-Null
  if ($o) {
    foreach ($p in Get-CimInstance Win32_Process -Filter "Name='electron.exe'") {
      if ($p.ExecutablePath -and $p.ExecutablePath.StartsWith("$o\edge-dashboard\", $ignoreCase)) { Stop-Tree $p.ProcessId }
    }
    Stop-Helper $o
    "OLD=$o"
  }
  Stop-Helper $Root
}

if ($Phase -eq 'after') {
  # Adds the helper's task (over an old one) and starts it. Where the task doesn't run by itself, start it here.
  & (Join-Path $Root 'edge-helper\install-watchdog.ps1')
  $end = (Get-Date).AddSeconds(12)
  while (-not (Get-Helper $Root) -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 500 }
  if (-not (Get-Helper $Root)) { 'The task did not start the helper; starting it directly'; & "$env:WINDIR\System32\wscript.exe" (Join-Path $Root 'edge-helper\run-watchdog.vbs') }

  # The rest is nice to have: a problem here is logged and doesn't fail the setup.
  try {
  # Tunnels to other machines (claude-edge\connect-machine.ps1)
  foreach ($t in Get-ScheduledTask -TaskName 'Edge Claude Tunnel *' -ErrorAction SilentlyContinue) {
    $target = $t.TaskName.Substring('Edge Claude Tunnel '.Length)
    $vbs = Join-Path $Root 'claude-edge\tunnel.vbs'
    Set-ScheduledTask -TaskName $t.TaskName -Action (New-ScheduledTaskAction -Execute "$env:WINDIR\System32\wscript.exe" -Argument "`"$vbs`" $target" -WorkingDirectory (Split-Path $vbs)) | Out-Null
  }

  # The Claude hook, only if you already use it
  $claude = Join-Path $env:USERPROFILE '.claude'
  $settings = Join-Path $claude 'settings.json'
  if ((Test-Path $settings) -and (Get-Content $settings -Raw).Contains('claude-edge/hook.js')) {
    & (Join-Path $Root 'node\node.exe') (Join-Path $Root 'claude-edge\install-hooks.js')
  }
  # and its plugin
  $plugins = Join-Path $claude 'plugins\installed_plugins.json'
  if ((Test-Path $plugins) -and (Get-Content $plugins -Raw).Contains('edge-sessions@xeneon-edge-widgets') -and (Get-Command claude -ErrorAction SilentlyContinue)) {
    Start-Process powershell.exe -WindowStyle Hidden -ArgumentList '-NoProfile', '-NonInteractive', '-Command', 'claude plugin marketplace update xeneon-edge-widgets; claude plugin update edge-sessions@xeneon-edge-widgets'
  }
  } catch { "Skipped: $_" }
}

if ($Phase -eq 'undo') {
  $t = Get-ScheduledTask -TaskName 'Edge Widget Helpers' -ErrorAction SilentlyContinue
  if ($t) { $t | Enable-ScheduledTask | Start-ScheduledTask }
  if ($First) { Get-ScheduledTask -TaskName 'Edge Dashboard' -ErrorAction SilentlyContinue | Start-ScheduledTask }
}

if ($Phase -eq 'uninstall') {
  Get-ScheduledTask -TaskName 'Edge Widget Helpers', 'Edge Dashboard' -ErrorAction SilentlyContinue | Unregister-ScheduledTask -Confirm:$false
  Stop-Helper $Root
}
} catch { "Failed: $_"; exit 1 }
exit 0
