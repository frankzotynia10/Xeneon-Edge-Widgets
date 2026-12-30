# Used by the installed app (installer/boot.js), not by a git checkout. Runs as you, no admin needed.
#   before     stops the helper, and a dashboard running from an old checkout; prints OLD=<that checkout>
#   after      points the scheduled tasks and the Claude hook at the installed files, and starts the helper
#   uninstall  takes the tasks out and stops the helper
param([Parameter(Mandatory = $true)][ValidateSet('before', 'after', 'uninstall')][string]$Phase,
  [Parameter(Mandatory = $true)][string]$Root, [string]$Old)
$ErrorActionPreference = 'Continue'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
$ignoreCase = [StringComparison]::OrdinalIgnoreCase

# The checkout the helper's or the dashboard's task runs from, or a dashboard that's open right now.
function Find-Old {
  $found = @()
  foreach ($a in (Get-ScheduledTask -TaskName 'Edge Widget Helpers', 'Edge Dashboard' -ErrorAction SilentlyContinue).Actions) {
    if ($a.Arguments) { $found += Split-Path (Split-Path $a.Arguments.Trim('"')) ; $found += Split-Path $a.Arguments.Trim('"') }
  }
  foreach ($p in Get-CimInstance Win32_Process -Filter "Name='electron.exe'") {
    $i = if ($p.ExecutablePath) { $p.ExecutablePath.IndexOf('\edge-dashboard\node_modules\', $ignoreCase) } else { -1 }
    if ($i -gt 0) { $found += $p.ExecutablePath.Substring(0, $i) }
  }
  $found | Where-Object { $_ -and -not $_.TrimEnd('\').Equals($Root.TrimEnd('\'), $ignoreCase) -and (Test-Path -LiteralPath (Join-Path $_ 'edge-dashboard\main.js')) } | Select-Object -First 1
}

# The helper of one folder, with what it started. The pid file can be stale, so make sure it's really the helper.
function Stop-Helper([string]$dir) {
  $file = Join-Path $dir 'edge-helper\edge-helper.pid'
  if (-not (Test-Path -LiteralPath $file)) { return }
  $id = 0
  if (-not [int]::TryParse((Get-Content -LiteralPath $file -Raw).Trim(), [ref]$id)) { return }
  $p = Get-CimInstance Win32_Process -Filter "ProcessId=$id"
  if ($p -and $p.Name -eq 'node.exe' -and $p.CommandLine -like '*edge-helper*index.js*') { & taskkill.exe /PID $id /T /F | Out-Null }
}

function Start-Watchdog { & "$env:WINDIR\System32\wscript.exe" (Join-Path $Root 'edge-helper\run-watchdog.vbs') }

if ($Phase -eq 'before') {
  $o = Find-Old
  if ($o) {
    foreach ($p in Get-CimInstance Win32_Process -Filter "Name='electron.exe'") {
      if ($p.ExecutablePath -and $p.ExecutablePath.StartsWith("$o\edge-dashboard\", $ignoreCase)) { & taskkill.exe /PID $p.ProcessId /T /F 2>$null | Out-Null }
    }
    Stop-Helper $o
    "OLD=$o"
  }
  Stop-Helper $Root
}

if ($Phase -eq 'after') {
  # The helper's task, and a start right now that doesn't depend on it.
  try { & (Join-Path $Root 'edge-helper\install-watchdog.ps1') } catch { "Couldn't add the helper's task: $_" }
  Start-Watchdog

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
}

if ($Phase -eq 'uninstall') {
  Get-ScheduledTask -TaskName 'Edge Widget Helpers', 'Edge Dashboard' -ErrorAction SilentlyContinue | Unregister-ScheduledTask -Confirm:$false
  Stop-Helper $Root
}
exit 0
