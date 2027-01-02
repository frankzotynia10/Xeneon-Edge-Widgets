# Teams meeting bridge via Windows UI Automation (the accessibility API screen readers use).
# Used because Teams' own local "third-party app API" isn't available on this PC.
# Reads the meeting window's buttons (stable ids like microphone-button / hangup-button) and
# invokes them directly: it sends no keystrokes and asks for no focus. (Whether Teams then brings its
# window to the front is up to Teams: a test page in Edge does.)
# Seen in Teams: Share, Chat and React can only be opened and closed (ExpandCollapse), and so can Leave while
# the screen is shared. The hand is inside the reactions menu, and only in the window while that is open. While
# that menu or the share tray is open the window has none of the other buttons, so "not in a meeting" is said
# until the window is searched again.
#
# stdout: {"type":"meeting", inMeeting, title, isMuted, isVideoOn, isHandRaised, isSharing, can...}
#         {"type":"log", msg}
# stdin:  mute | video | hand | chat | share | leave | react <like|love|applause|wow|laugh>
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

$AE = [System.Windows.Automation.AutomationElement]
$TS = [System.Windows.Automation.TreeScope]
$CT = [System.Windows.Automation.ControlType]
function Cond($p, $v) { New-Object System.Windows.Automation.PropertyCondition($p, $v) }
function Emit($o) { [Console]::Out.WriteLine(($o | ConvertTo-Json -Compress -Depth 4)); [Console]::Out.Flush() }
function Log($m) { Emit ([ordered]@{ type = 'log'; msg = $m }) }

$IDS = @{ mute = 'microphone-button'; video = 'video-button'; hand = 'raisehands-button'; react = 'reaction-menu-button';
          chat = 'chat-button'; share = 'share-button'; leave = 'hangup-button' }
# The reactions in Teams' menu: the id of each, and the names it goes by where none has that id (the first is Teams' own).
$REACT_IDS = @{ like = 'like-button'; love = 'heart-button'; applause = 'applause-button'; wow = 'surprised-button'; laugh = 'laugh-button' }
$REACT_NAMES = @{ like = 'Like'; love = 'Love', 'Heart'; applause = 'Applause'; wow = 'Surprised'; laugh = 'Laugh' }

$script:win = $null; $script:btn = @{}; $script:lastScan = [DateTime]::MinValue

$script:checked = @{}   # hwnd -> "title|time" of windows already searched with no hang-up button
function Find-MeetingWindow {
  $ids = @((Get-Process ms-teams -ErrorAction SilentlyContinue).Id)
  if (-not $ids.Count) { return $null }
  $now = [DateTime]::Now
  foreach ($w in $AE::RootElement.FindAll($TS::Children, [System.Windows.Automation.Condition]::TrueCondition)) {
    if ($ids -notcontains $w.Current.ProcessId) { continue }
    # Searching a Teams window's whole tree is the expensive (and leaky) part, so only do it when
    # the window is new, its title changed, or 30 s have passed since it was last searched.
    $hwnd = $w.Current.NativeWindowHandle; $title = [string]$w.Current.Name
    $seen = $script:checked[$hwnd]
    if ($seen -and $seen.Title -eq $title -and ($now - $seen.At).TotalSeconds -lt 30) { continue }
    $h = $w.FindFirst($TS::Descendants, (Cond $AE::AutomationIdProperty 'hangup-button'))
    if ($h) { $script:checked.Remove($hwnd); return $w }
    $script:checked[$hwnd] = @{ Title = $title; At = $now }
  }
  return $null
}

function Refresh-Buttons {
  $script:btn = @{}
  if (-not $script:win) { return }
  foreach ($k in $IDS.Keys) {
    $e = $script:win.FindFirst($TS::Descendants, (Cond $AE::AutomationIdProperty $IDS[$k]))
    if ($e) { $script:btn[$k] = $e }
  }
}

function Name-Of($k) { try { if ($script:btn[$k]) { return [string]$script:btn[$k].Current.Name } } catch { } return '' }
function Enabled-Of($k) { try { if ($script:btn[$k]) { return [bool]$script:btn[$k].Current.IsEnabled } } catch { } return $false }

# What is said of the hand: the name of its button and whether it can be pressed. Where the button is inside the
# reactions menu it can't be read while that menu is closed: the hand is then said to be down, and to be raisable
# when the menu can be opened.
function Hand-State {
  if ($script:btn['hand']) { return @{ Name = (Name-Of 'hand'); Can = (Enabled-Of 'hand') } }
  return @{ Name = ''; Can = (Enabled-Of 'react') }
}

function Read-State {
  # re-find the meeting window every couple of seconds (it appears/disappears with calls)
  if (-not $script:win -or ([DateTime]::Now - $script:lastScan).TotalSeconds -ge 2) {
    $script:lastScan = [DateTime]::Now
    $w = Find-MeetingWindow
    if (-not $w) { $script:win = $null; $script:btn = @{} }
    elseif (-not $script:win -or $w.Current.NativeWindowHandle -ne $script:win.Current.NativeWindowHandle -or -not $script:btn['leave']) { $script:win = $w; Refresh-Buttons }
  }
  if (-not $script:win) { return [ordered]@{ type = 'meeting'; inMeeting = $false } }
  try { $title = [string]$script:win.Current.Name } catch { $script:win = $null; return [ordered]@{ type = 'meeting'; inMeeting = $false } }
  $title = $title -replace '\s*\|\s*Microsoft Teams\s*$', ''
  $handState = Hand-State
  $mic = Name-Of 'mute'; $cam = Name-Of 'video'; $hand = $handState.Name; $share = Name-Of 'share'; $chat = Name-Of 'chat'
  return [ordered]@{
    type = 'meeting'; inMeeting = $true; title = $title
    isMuted = [bool]($mic -match '^(?i)unmute')
    isVideoOn = [bool]($cam -match '(?i)turn camera off|stop video|camera off$')
    isHandRaised = [bool]($hand -match '(?i)lower')
    isSharing = [bool]($share -match '(?i)stop')
    hasUnreadMessages = [bool]($chat -match '(?i)unread|new message')
    canToggleMute = (Enabled-Of 'mute'); canToggleVideo = (Enabled-Of 'video'); canToggleHand = $handState.Can
    canReact = (Enabled-Of 'react'); canToggleChat = (Enabled-Of 'chat'); canToggleShareTray = (Enabled-Of 'share'); canLeave = (Enabled-Of 'leave')
    raw = [ordered]@{ mic = $mic; cam = $cam; hand = $hand; share = $share; chat = $chat }
  }
}

# Presses a button or a menu item the first way it takes: as a button (Invoke), as a switch (Toggle), or by opening
# and closing it (ExpandCollapse). Teams' Share, Chat and React buttons take only the last: they are opened when they
# are closed or half open, and closed when they are open. Throws when it takes none of the three.
function Press-El($e) {
  $p = $null
  try { $p = $e.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern) } catch { }
  if ($p) { $p.Invoke(); return }
  try { $p = $e.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern) } catch { }
  if ($p) { $p.Toggle(); return }
  $p = $e.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
  $open = $p.Current.ExpandCollapseState
  if ($open -eq [System.Windows.Automation.ExpandCollapseState]::Expanded) { $p.Collapse() }
  elseif ($open -eq [System.Windows.Automation.ExpandCollapseState]::LeafNode) { throw 'Unsupported Pattern.' }
  else { $p.Expand() }
}

function Invoke-Btn($k) {
  $e = $script:btn[$k]
  if (-not $e) { Refresh-Buttons; $e = $script:btn[$k] }
  if (-not $e) { Log "no '$k' button in the meeting window"; return $false }
  try { Press-El $e; return $true }
  catch { Log "couldn't press '$k': $($_.Exception.Message)"; Refresh-Buttons; return $false }
}

# One look at the buttons and menu items of the meeting window for the one with this id, which is pressed.
# Whether it was. What the look found is kept in $script:seen, and that a reaction was there by its id in
# $script:menuSeen.
function Press-ById($id) {
  $script:seen = $script:win.FindAll($TS::Descendants, (Cond $AE::ControlTypeProperty $CT::Button)) + $script:win.FindAll($TS::Descendants, (Cond $AE::ControlTypeProperty $CT::MenuItem))
  $found = @()
  foreach ($c in $script:seen) {
    $its = [string]$c.Current.AutomationId
    if ($REACT_IDS.Values -ccontains $its) { $script:menuSeen = $true }
    if ($its -ceq $id) { $found += $c }
  }
  foreach ($c in $found) {
    try { Press-El $c; return $true } catch { }
  }
  return $false
}

# Looks for a button in the reactions menu, which was just asked for, and presses it: every 150 ms for 2.5 seconds.
# It is the button or menu item with this id. One with one of these names is only pressed when no reaction was in
# the window by its id in all that time, only at the last look, and only when it was not in the window before the
# menu was asked for ($before is what was): the meeting window can have other things with such a name (the chat has
# a "Like" on its messages). Whether one was pressed.
function Press-InMenu($id, $names, $before) {
  $sw = [Diagnostics.Stopwatch]::StartNew()
  while ($sw.ElapsedMilliseconds -lt 2500) {
    Start-Sleep -Milliseconds 150
    if (Press-ById $id) { return $true }
  }
  if ($script:menuSeen) { return $false }
  foreach ($c in $script:seen) {
    $n = [string]$c.Current.Name
    foreach ($want in $names) {
      if ($n -eq $want -or $n -like "$want reaction*" -or $n -like "*$want" -and $n.Length -lt 30) {
        $new = $true
        # What can't be compared counts as one that was there.
        foreach ($was in $before) { try { if ($c.Equals($was)) { $new = $false; break } } catch { $new = $false; break } }
        if ($new) { try { Press-El $c; return $true } catch { } }
        break
      }
    }
  }
  return $false
}

function Send-Reaction($type) {
  $names = $REACT_NAMES[$type]
  if (-not $names) { return }
  # The menu may be open already: it is not closed after a press of the hand, and it can be opened in Teams itself.
  # Then the reaction is in the window, and is pressed without the React button, which Teams does not have there
  # meanwhile.
  $script:menuSeen = $false
  $there = $false; $before = @()
  try { if ($script:win) { $there = Press-ById $REACT_IDS[$type]; $before = $script:seen } } catch { }
  if ($there) { return }
  if (-not (Invoke-Btn 'react')) { return }
  if (Press-InMenu $REACT_IDS[$type] $names $before) { return }
  Log "reaction '$(@($names)[0])' not found in the reactions menu"
  Invoke-Btn 'react' | Out-Null   # close the menu again
}

# The hand is a button of the meeting window, or one inside the reactions menu. It is looked for in the window
# first, where it also is while that menu is open. The one that was found before may be gone with the menu it was in
# (nothing can be read of it then): it is looked for again.
function Raise-Hand {
  if ($script:btn['hand']) {
    $alive = $null
    try { $alive = $script:btn['hand'].Current.IsEnabled } catch { }
    if ($null -eq $alive) { $script:btn['hand'] = $null }
  }
  if (-not $script:btn['hand']) { Refresh-Buttons }
  if ($script:btn['hand']) { [void](Invoke-Btn 'hand'); return }
  if (-not $script:btn['react']) { Log "no 'hand' button in the meeting window"; return }
  if (-not (Invoke-Btn 'react')) { return }
  if (Press-InMenu $IDS['hand'] @() @()) { return }
  Log "no 'hand' button in the reactions menu"
  Invoke-Btn 'react' | Out-Null   # close the menu again
}

$stdin = New-Object IO.StreamReader([Console]::OpenStandardInput(), [Text.Encoding]::UTF8)
$task = $stdin.ReadLineAsync()
$last = ''
Log 'Teams UI Automation bridge started'
# The managed UI Automation client leaks native memory on repeated tree searches (it reached 13 GB
# in two days). Collect regularly, and exit when it still grows; index.js restarts us in 3 s.
$me = Get-Process -Id $PID
$gcTimer = [Diagnostics.Stopwatch]::StartNew()
while ($true) {
  if ($gcTimer.Elapsed.TotalSeconds -ge 30) {
    $gcTimer.Restart()
    [GC]::Collect(); [GC]::WaitForPendingFinalizers(); [GC]::Collect()
    $me.Refresh(); $mb = [math]::Round($me.PrivateMemorySize64 / 1MB)
    if (($mb -gt 400 -and -not $script:win) -or $mb -gt 1500) { Log "recycling at $mb MB"; exit 0 }
  }
  while ($task.IsCompleted) {
    $line = $task.Result
    if ($null -eq $line) { exit 0 }
    $task = $stdin.ReadLineAsync()
    $parts = $line.Trim().Split(' ')
    try {
      switch ($parts[0]) {
        'react' { Send-Reaction $parts[1] }
        'hand' { Raise-Hand }
        default { if ($IDS.ContainsKey($parts[0])) { [void](Invoke-Btn $parts[0]) } }
      }
    } catch { Log "command '$line' failed: $($_.Exception.Message)" }
    $script:lastScan = [DateTime]::MinValue
  }
  try { $s = Read-State } catch { $script:win = $null; $s = [ordered]@{ type = 'meeting'; inMeeting = $false } }
  $j = $s | ConvertTo-Json -Compress -Depth 4
  if ($j -ne $last) { $last = $j; [Console]::Out.WriteLine($j); [Console]::Out.Flush() }
  Start-Sleep -Milliseconds 400
}
