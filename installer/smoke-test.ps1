# Installs the built app on a throwaway Windows PC (CI) that already runs the dashboard from a git checkout, and checks
# that it takes over: files brought along, helper running, hook moved, off the taskbar, updates itself, uninstalls.
# It changes scheduled tasks and %USERPROFILE%\.claude, so don't run it on your own PC.
param([Parameter(Mandatory = $true)][string]$Installer, [string]$UpdateDir, [string]$NewVersion)
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'CI only' }
$app = "$env:LOCALAPPDATA\EdgeDashboard"; $failed = 0
function Check($what, $ok) { if ($ok) { "ok    $what" } else { "FAIL  $what"; $script:failed++ } }
function Get-Api($url) { try { Invoke-RestMethod $url -TimeoutSec 5 } catch { $null } }
function Wait-For([scriptblock]$test, $seconds = 60) { $end = (Get-Date).AddSeconds($seconds); do { if (& $test) { return $true }; Start-Sleep 1 } while ((Get-Date) -lt $end); $false }

# A checkout in use: its own layout, a login, the helper's and the login task, and the Claude hook.
$old = 'C:\old\xeneon-edge'
git clone -q . $old
'{ "pages": [{ "name": "Mine", "items": [] }], "mouseLock": false }' | Set-Content "$old\edge-dashboard\layout.json"
# The choice made in the tray, which goes before the layout's: the mouse lock only runs here if this file comes along
# too. This PC has no 2560x720 screen, so there is nothing for it to keep the mouse off.
'{ "mouseLock": true }' | Set-Content "$old\edge-dashboard\prefs.json"
'{ "clientId": "1", "clientSecret": "x" }' | Set-Content "$old\discord-edge\helper\config.json"
'{ "secret": 1 }' | Set-Content "$old\discord-edge\helper\token.json"
& "$old\edge-helper\install-watchdog.ps1" | Out-Null
& "$old\edge-dashboard\login-task.ps1" -On -Exe C:\Windows\System32\cmd.exe -AppDir "$old\edge-dashboard"
node "$old\claude-edge\install-hooks.js" | Out-Null

$env:EDGE_DISPLAY = 'primary'
if ($UpdateDir) {
  $env:EDGE_UPDATE_URL = 'http://127.0.0.1:9099/'
  $web = Start-Process python -ArgumentList '-m', 'http.server', '9099', '--bind', '127.0.0.1', '--directory', $UpdateDir -PassThru -WindowStyle Hidden
}
Start-Process $Installer -ArgumentList '/S' -Wait
$exe = (Get-ChildItem "$env:LOCALAPPDATA\Programs" -Recurse -Filter 'Edge Dashboard.exe' | Select-Object -First 1).FullName
Check "installed ($exe)" $exe

# First a setup that fails halfway (a login that can't be read): what ran before has to come back.
$lock = [IO.File]::Open("$old\discord-edge\helper\token.json", 'Open', 'Read', 'None')
Start-Process $exe
Check 'failed setup is noticed' (Wait-For { (Test-Path "$app\setup.log") -and (Get-Content "$app\setup.log" -Raw) -match 'setup undo: exit 0' } 60)
Check 'failed setup leaves no mark' (-not (Test-Path "$app\installed.json"))
Check 'failed setup leaves the old helper task on' ((Get-ScheduledTask 'Edge Widget Helpers').State -ne 'Disabled' -and (Get-ScheduledTask 'Edge Widget Helpers').Actions[0].Arguments -like "*$old*")
Get-Process 'Edge Dashboard' -ErrorAction SilentlyContinue | Stop-Process -Force
$lock.Close()
Start-Process $exe

Check 'dashboard answers' (Wait-For { Get-Api http://127.0.0.1:6800/api/update } 120)
Check 'helper answers' (Wait-For { Get-Api http://127.0.0.1:6795/state })
foreach ($port in 6789, 6790, 6791, 6793, 6794, 6796) { Check "helper port $port" (Wait-For { Get-NetTCPConnection -LocalPort $port -State Listen -ErrorAction SilentlyContinue } 20) }
$helperId = [int](Get-Content "$app\edge-helper\edge-helper.pid")
Check 'helper uses the bundled Node' ((Get-Process -Id $helperId).Path -eq "$app\node\node.exe")
Check 'layout came along' ((Get-Api http://127.0.0.1:6800/layout.json).pages[0].name -eq 'Mine')
$skull = try { Invoke-WebRequest http://127.0.0.1:6800/deck-icon/wow/target-8-skull.png -UseBasicParsing -TimeoutSec 5 } catch { $null }
$wow = @((Get-Api http://127.0.0.1:6800/api/deck/icons) | ForEach-Object { $_ } | Where-Object { $_ -like 'wow/*' }).Count
Check "WoW deck icons ship ($wow)" ($wow -eq 46 -and $skull.StatusCode -eq 200 -and $skull.RawContentLength -gt 0)
Check 'one helper runs' (@(Get-CimInstance Win32_Process -Filter "Name='node.exe'" | Where-Object { $_.CommandLine -like '*edge-helper*index.js*' }).Count -eq 1)
Check 'login came along' (Test-Path "$app\discord-edge\helper\token.json")
Check 'checkout left alone' ((Test-Path "$old\edge-dashboard\layout.json") -and -not (git -C $old status --short))
Check 'helper task moved' ((Get-ScheduledTask 'Edge Widget Helpers').Actions[0].Arguments -like "*$app*")
Check 'login task moved' (Wait-For { (Get-ScheduledTask 'Edge Dashboard').Actions[0].Execute.Trim('"') -eq $exe } 30)
$hooks = Get-Content "$env:USERPROFILE\.claude\settings.json" -Raw
Check 'hook moved' ($hooks.Contains('EdgeDashboard/claude-edge/hook.js') -and -not $hooks.Contains('xeneon-edge/claude-edge'))
$native = "$app\edge-native\edge-native.exe"
$nativeVersion = if (Test-Path $native) { try { & $native --version } catch { $null } }
Check "native helper ships and runs ($nativeVersion)" ($nativeVersion -and $LASTEXITCODE -eq 0)
$musicLog = "$app\apple-music-edge\helper\helper.log"
Check 'Apple Music media bridge started with the native helper' (Wait-For { try { (Test-Path $musicLog) -and [bool](Select-String -Path $musicLog -Pattern 'Started media bridge \(pid \d+\) via edge-native' -Quiet) } catch { $false } } 30)
Check 'Apple Music audio bridge started with the native helper' (Wait-For { try { (Test-Path $musicLog) -and [bool](Select-String -Path $musicLog -Pattern 'Started audio bridge \(pid \d+\) via edge-native' -Quiet) } catch { $false } } 30)
$dashLog = "$app\edge-dashboard\dashboard.log"
Check 'Deck key sender started with the native helper' (Wait-For { try { (Test-Path $dashLog) -and [bool](Select-String -Path $dashLog -Pattern 'Started deck key sender \(pid \d+\) via edge-native' -Quiet) } catch { $false } } 30)
Check 'Mouse lock started with the native helper, as chosen in the prefs.json that came along' (Wait-For { try { (Test-Path $dashLog) -and [bool](Select-String -Path $dashLog -Pattern 'Started mouse lock \(pid \d+\) via edge-native' -Quiet) } catch { $false } } 30)
# That line is there as soon as it was launched. One that can't work (Windows refuses the hook, say) ends at once.
Check 'Mouse lock keeps running' (Wait-For { [bool](Get-CimInstance Win32_Process -Filter "Name='edge-native.exe'" | Where-Object { $_.CommandLine -match '\bmouselock\b' -and ((Get-Date) - $_.CreationDate).TotalSeconds -ge 5 }) } 30)

# The App launcher's bridge: on the exe, and one that really read the Start menu (launcher-edge/helper/bridge.js logs how
# many apps it got). The answer has to come after the start of the exe, with no other start in between.
$launcherLog = "$app\launcher-edge\helper\helper.log"
function Get-LauncherAnswer {
  $via = $false
  foreach ($line in @(Get-Content $launcherLog -ErrorAction Stop)) {
    if ($line -match 'Started app launcher bridge \(pid \d+\) via (\S+)') { $via = $Matches[1] -eq 'edge-native' }
    elseif ($via -and $line -match '\b([1-9]\d*) Start menu apps') { return [int]$Matches[1] }
  }
  0
}
Check 'App launcher bridge started with the native helper' (Wait-For { try { (Test-Path $launcherLog) -and [bool](Select-String -Path $launcherLog -Pattern 'Started app launcher bridge \(pid \d+\) via edge-native' -Quiet) } catch { $false } } 30)
$answered = Wait-For { try { (Get-LauncherAnswer) -gt 0 } catch { $false } } 30
Check "App launcher bridge on the native helper lists the Start menu ($(try { Get-LauncherAnswer } catch { 0 }) apps)" $answered
# One that answers and then ends would be started again, and after three runs of under 10 seconds the script takes over.
Check 'App launcher bridge keeps running on the native helper' (Wait-For { [bool](Get-CimInstance Win32_Process -Filter "Name='edge-native.exe'" | Where-Object { $_.CommandLine -match '\blauncher\b' -and ((Get-Date) - $_.CreationDate).TotalSeconds -ge 10 }) } 30)

# The sleep cover, which the combined helper runs itself (edge-helper/system.js).
$systemLog = "$app\edge-helper\system.log"
Check 'Sleep cover started with the native helper' (Wait-For { try { (Test-Path $systemLog) -and [bool](Select-String -Path $systemLog -Pattern 'Started sleep cover \(pid \d+\) via edge-native' -Quiet) } catch { $false } } 30)
Check 'Sleep cover keeps running on the native helper' (Wait-For { [bool](Get-CimInstance Win32_Process -Filter "Name='edge-native.exe'" | Where-Object { $_.CommandLine -match '\bsleep --config\b' -and ((Get-Date) - $_.CreationDate).TotalSeconds -ge 10 }) } 30)

# The Teams meeting bridge, which looks for a meeting window whether Teams is there or not (teams-edge/helper/index.js).
$teamsLog = "$app\teams-edge\helper\helper.log"
Check 'Teams bridge started with the native helper' (Wait-For { try { (Test-Path $teamsLog) -and [bool](Select-String -Path $teamsLog -Pattern 'Started Teams bridge \(pid \d+\) via edge-native' -Quiet) } catch { $false } } 30)
# One that can't work (no UI Automation, say) ends at once, and after three runs of under 10 seconds the script takes over.
Check 'Teams bridge keeps running on the native helper' (Wait-For { [bool](Get-CimInstance Win32_Process -Filter "Name='edge-native.exe'" | Where-Object { $_.CommandLine -match '\bteams\s*$' -and ((Get-Date) - $_.CreationDate).TotalSeconds -ge 10 }) } 30)

# A click finds an update. Soon after the start: after 30 seconds the app looks by itself, and a click on what it found installs it.
if ($UpdateDir) {
  $h = @{ 'x-edge-dashboard' = '1' }
  Invoke-RestMethod http://127.0.0.1:6800/api/update -Method Post -Headers $h -Body '{}' -ContentType application/json | Out-Null
  Check 'update found' (Wait-For { (Get-Api http://127.0.0.1:6800/api/update).status -eq 'available' } 40)
}

Add-Type @'
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class Win {
  delegate bool Cb(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Cb cb, IntPtr l);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int i);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  public static string[] Find(string title) { var r = new List<string>(); EnumWindows((h, l) => { var s = new StringBuilder(200); GetWindowText(h, s, 200);
    if (IsWindowVisible(h) && s.ToString() == title) r.Add((GetWindowLong(h, -20) & 0x40080).ToString("X")); return true; }, IntPtr.Zero); return r.ToArray(); }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] static extern IntPtr GetTopWindow(IntPtr h);
  [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, int f);
  [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
  public static void Focus(IntPtr h) { keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero); SetForegroundWindow(h); }
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  public static void Post(string c, uint m, int w) { PostMessage(FindWindow(c, null), m, (IntPtr)w, IntPtr.Zero); }
  public static bool Shown(string c) { var h = FindWindow(c, null); return h != IntPtr.Zero && IsWindowVisible(h); }
  // Which comes first, front to back: the dashboard or the taskbar?
  public static string First(string title) { IntPtr bar = FindWindow("Shell_TrayWnd", null), w = FindWindow(null, title); if (bar == IntPtr.Zero || w == IntPtr.Zero) return "missing";
    int i = 0; for (var h = GetTopWindow(IntPtr.Zero); h != IntPtr.Zero && i++ < 5000; h = GetWindow(h, 2)) { if (h == w) return "dashboard"; if (h == bar) return "taskbar"; } return "missing"; }
  // And of the sleep cover and the dashboard?
  public static string Front(string cover, string title) { IntPtr c = FindWindow(cover, null), w = FindWindow(null, title); if (c == IntPtr.Zero || w == IntPtr.Zero || !IsWindowVisible(c)) return "missing";
    int i = 0; for (var h = GetTopWindow(IntPtr.Zero); h != IntPtr.Zero && i++ < 5000; h = GetWindow(h, 2)) { if (h == c) return "cover"; if (h == w) return "dashboard"; } return "missing"; }
}
'@
# 80 = tool window; 40000 = forced onto the taskbar
$styles = [Win]::Find('Edge dashboard')
Check "window stays off the taskbar (style: $styles)" ($styles.Count -eq 1 -and $styles[0] -eq '80')

if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer; Start-Sleep 8 }
$first = @()
[Win]::Focus([Win]::FindWindow('Shell_TrayWnd', $null)); Start-Sleep 2; $first += [Win]::First('Edge dashboard')
Get-Process explorer | Stop-Process -Force; Start-Sleep 7
if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer; Start-Sleep 6 }
$first += [Win]::First('Edge dashboard')
[Win]::Focus([Win]::FindWindow('Shell_TrayWnd', $null)); Start-Sleep 2; $first += [Win]::First('Edge dashboard')
Check "dashboard stays in front of the taskbar, also after Explorer restarts (in front: $first)" (@($first | Where-Object { $_ -ne 'dashboard' }).Count -eq 0)

# The sleep cover on a real screen. This PC has none of the Edge's size, so sleep.json is given the size of the one it
# has for a moment; the helper passes such an edit on by itself. The window is looked at too, not only what the cover says.
Add-Type -AssemblyName System.Windows.Forms
$screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
$sleepJson = "$app\edge-helper\sleep.json"; $sleepBefore = Get-Content $sleepJson -Raw
function Get-Reloads { @(Select-String -Path $systemLog -Pattern 'sleep: info reloaded' -ErrorAction SilentlyContinue).Count }
function Get-Cover { "$((Get-Api http://127.0.0.1:6792/sleep/status).sleeping) $([Win]::Shown('EdgeNativeSleepCover'))" }
$reloads = Get-Reloads
$sleepBefore -replace '"screenWidth":\s*\d+', "`"screenWidth`": $($screen.Width)" -replace '"screenHeight":\s*\d+', "`"screenHeight`": $($screen.Height)" | Set-Content $sleepJson
Check 'Sleep cover hears of an edit of sleep.json' (Wait-For { (Get-Reloads) -gt $reloads } 20)
$covers = @(Get-Cover)
$null = Get-Api http://127.0.0.1:6792/sleep; $null = Wait-For { (Get-Cover) -eq 'True True' } 10; $covers += Get-Cover
$null = Get-Api http://127.0.0.1:6792/wake; $null = Wait-For { (Get-Cover) -eq 'False False' } 10; $covers += Get-Cover
Check "Sleep cover goes on and off on a $($screen.Width)x$($screen.Height) screen (says so and is there: $($covers -join ', '))" (($covers -join ', ') -eq 'False False, True True, False False')
# And it stays there: the dashboard puts itself in front every half second, because of the taskbar, but not now. It may take
# the dashboard a moment to notice. Once the cover is off, the dashboard has to be back in front of the taskbar.
$null = Get-Api http://127.0.0.1:6792/sleep; $null = Wait-For { (Get-Cover) -eq 'True True' } 10; Start-Sleep 1
$front = @(1..30 | ForEach-Object { [Win]::Front('EdgeNativeSleepCover', 'Edge dashboard'); Start-Sleep -Milliseconds 100 } | Group-Object | ForEach-Object { "$($_.Name) $($_.Count)x" })
$null = Get-Api http://127.0.0.1:6792/wake; $null = Wait-For { (Get-Cover) -eq 'False False' } 10
[Win]::Focus([Win]::FindWindow('Shell_TrayWnd', $null)); Start-Sleep 2; $after = [Win]::First('Edge dashboard')
Check "Sleep cover stays in front of the dashboard (in front: $($front -join ', '); once it is off, of the taskbar: $after)" ("$front" -eq 'cover 30x' -and $after -eq 'dashboard')
# What Windows sends the window for its hotkey, a tap (WM_LBUTTONDOWN) and Escape (WM_KEYDOWN).
$covers = @()
foreach ($off in @(0x0201, 1), @(0x0100, 0x1B)) {
  [Win]::Post('EdgeNativeSleepCover', 0x0312, 1); $null = Wait-For { (Get-Cover) -eq 'True True' } 10; $covers += Get-Cover
  [Win]::Post('EdgeNativeSleepCover', $off[0], $off[1]); $null = Wait-For { (Get-Cover) -eq 'False False' } 10; $covers += Get-Cover
}
Check "Sleep cover goes on with its hotkey, and off with a tap and with Escape ($($covers -join ', '))" (($covers -join ', ') -eq 'True True, False False, True True, False False')
$sleepBefore | Set-Content $sleepJson -NoNewline

if ($UpdateDir) {
  # A click now installs it. Last, because the dashboard that comes back has no window here: it isn't told EDGE_DISPLAY.
  $null = Wait-For { (Get-Api http://127.0.0.1:6800/api/update).status -eq 'available' } 20
  Invoke-RestMethod http://127.0.0.1:6800/api/update -Method Post -Headers $h -Body '{}' -ContentType application/json | Out-Null
  Check "updated to $NewVersion and restarted" (Wait-For { (Get-Api http://127.0.0.1:6800/api/update).current -eq $NewVersion } 180)
  Check 'layout survived' ((Get-Api http://127.0.0.1:6800/layout.json).pages[0].name -eq 'Mine')
  Check 'helper restarted' ((Wait-For { Get-Api http://127.0.0.1:6795/state }) -and [int](Get-Content "$app\edge-helper\edge-helper.pid") -ne $helperId)
  Stop-Process -Id $web.Id
}

Get-Process 'Edge Dashboard' -ErrorAction SilentlyContinue | Stop-Process -Force
$un = Get-ChildItem (Split-Path $exe) -Filter 'Uninstall*.exe' | Select-Object -First 1
Start-Process $un.FullName -ArgumentList '/S' -Wait
Check 'uninstall removes the tasks' (Wait-For { -not (Get-ScheduledTask 'Edge Widget Helpers', 'Edge Dashboard' -ErrorAction SilentlyContinue) } 40)
Check 'uninstall stops the helper' (Wait-For { -not (Get-Api http://127.0.0.1:6795/state) } 20)
Check 'uninstall keeps your files' (Test-Path "$app\edge-dashboard\layout.json")

'--- setup.log'; Get-Content "$app\setup.log"; '--- dashboard.log'; Get-Content "$app\edge-dashboard\dashboard.log" -Tail 30
# For information only: what ran Apple Music's media and audio bridges, and what they said.
'--- media and audio bridge (apple-music-edge helper.log)'
try { if (Test-Path $musicLog) { Select-String -Path $musicLog -Pattern 'media bridge|audio bridge|bridge:|audio:' | Select-Object -First 60 | ForEach-Object { $_.Line } } else { 'no helper.log' } } catch { "could not read it: $_" }
# And what ran the Deck's key sender and the mouse lock, and what they said.
'--- deck key sender and mouse lock (dashboard.log)'
try { if (Test-Path $dashLog) { Select-String -Path $dashLog -Pattern 'deck key sender|Deck key|mouse lock' | Select-Object -First 60 | ForEach-Object { $_.Line } } else { 'no dashboard.log' } } catch { "could not read it: $_" }
# And what ran the App launcher's bridge, and what it said.
'--- app launcher bridge (launcher-edge helper.log)'
try { if (Test-Path $launcherLog) { Get-Content $launcherLog -TotalCount 60 } else { 'no helper.log' } } catch { "could not read it: $_" }
# And what ran the sleep cover, and what it said.
'--- sleep cover (edge-helper system.log)'
try { if (Test-Path $systemLog) { Get-Content $systemLog -TotalCount 60 } else { 'no system.log' } } catch { "could not read it: $_" }
if ($failed) { throw "$failed check(s) failed" }
