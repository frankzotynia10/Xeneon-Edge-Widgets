# Makes the test vectors for edge-native's Teams bridge (src/teams.rs) from the script it replaces:
# teams-edge/helper/teams-uia.ps1.
# Nothing of its logic is written out again here. The script's own text runs as it is, except that the names of what
# would touch the PC go to the harness's stand-ins: the UI Automation element and its condition, the clock, the
# stopwatch, stdin and stdout, and `exit`. (The text is changed in memory; the file is not.) Each change must match the
# source exactly, or the harness stops: a source that changed has to be looked at. Get-Process and Start-Sleep are the
# harness's own functions of those names.
# Then the script runs on a made-up PC: processes, windows and their buttons, which change when they are pressed or when
# the harness says so, and a clock that only moves when the script sleeps. What the script says, which windows it
# searches and what it presses is written down. The Rust tests give the same to edge-native and expect the same.
# The made-up elements fail the way Teams' own were seen to: one that is gone answers nothing when it is read (PowerShell
# then reads an empty text, and no error), and has no pattern to press it with.
# One that can be expanded is open after it was expanded and closed after it was collapsed, as a page in Edge was seen to
# be once it had changed its aria-expanded. Teams' own Share, Chat and React buttons can only be pressed that way.
# A window's name comes without the first "&" of its title ("Q&A" is "QA"): that is how .NET's UI Automation was
# seen to hand the script the title of a window of Edge, which shows its pages with the engine of Teams.
# No window is looked at, nothing is pressed, and nothing of this PC is read.
# Run it with Windows PowerShell 5.1 (powershell.exe), which is what the helper runs teams-uia.ps1 with:
#   powershell.exe -NoProfile -ExecutionPolicy Bypass -File edge-native\tools\teams-golden.ps1
# It writes edge-native\testdata\teams-golden.txt. Run twice, it writes the same file.
param(
  [string]$Script = (Join-Path $PSScriptRoot '..\..\teams-edge\helper\teams-uia.ps1'),
  [string]$Out = (Join-Path $PSScriptRoot '..\testdata\teams-golden.txt')
)
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -ne 5) { throw 'Run this with Windows PowerShell 5.1 (powershell.exe): that is what the helper runs teams-uia.ps1 with.' }
if (-not [Environment]::Is64BitProcess) { throw 'Run this with the 64-bit powershell.exe.' }
# For the names of its types only (the tree scopes, the control types, the patterns and its errors).
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

# ---------- the made-up PC ----------

Add-Type -ReferencedAssemblies ([System.Windows.Automation.AutomationElement].Assembly.Location), ([System.Windows.Automation.ControlType].Assembly.Location), ([psobject].Assembly.Location) -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Management.Automation;
using System.Text;
using System.Windows.Automation;

public static class World {
  public class Win { public int Hwnd, Pid; public string Title; public bool Gone; public FakeElement Element; }
  public class El { public int Id; public Win Window; public string Kind, Aid, Name, Open = ""; public bool Enabled, Invoke, Toggle, Hidden, Gone, Fails; public FakeElement Element; }
  public class Me { public long PrivateMemorySize64 = 100L << 20; public void Refresh() { } }

  public static long Clock;
  static readonly DateTime Start = new DateTime(2001, 1, 1, 12, 0, 0);
  public static DateTime Now { get { return Start.AddMilliseconds(Clock); } }
  public static readonly List<int> Pids = new List<int>();
  public static readonly List<Win> Windows = new List<Win>();   // in the order Windows lists them: the one in front first
  public static readonly List<El> Elements = new List<El>();    // in the order they are in their windows
  public static readonly List<string> Did = new List<string>();
  public static readonly Queue<string> Lines = new Queue<string>();
  public static bool Eof, Exited;
  public static readonly Me Self = new Me();
  static readonly List<KeyValuePair<long, string>> Due = new List<KeyValuePair<long, string>>();
  static readonly Dictionary<int, List<KeyValuePair<long, string>>> Rules = new Dictionary<int, List<KeyValuePair<long, string>>>();
  // Tells which of the script's functions is calling.
  public static ScriptBlock Caller;

  public static void Must(bool ok, string what) { if (!ok) throw new Exception("harness: " + what); }
  static int N(string s) { return int.Parse(s, CultureInfo.InvariantCulture); }
  public static object Base(object o) { PSObject p = o as PSObject; return p != null ? p.BaseObject : o; }

  public static void Reset() {
    Clock = 0; Pids.Clear(); Windows.Clear(); Elements.Clear(); Did.Clear(); Lines.Clear(); Eof = false; Exited = false; Due.Clear(); Rules.Clear();
    FakeElement.RootElement = new FakeElement();
  }
  public static void Say(string line) { Did.Add("out\t" + Field(line)); }
  public static void Exit() { Exited = true; Did.Add("exit"); }

  // The clock moves on, and what was to happen by then happens, each at its time.
  public static void Advance(long ms) {
    Must(ms >= 0, "the clock goes back");
    long to = Clock + ms;
    for (;;) {
      int next = -1;
      for (int i = 0; i < Due.Count; i++) if (Due[i].Key <= to && (next < 0 || Due[i].Key < Due[next].Key)) next = i;
      if (next < 0) break;
      KeyValuePair<long, string> due = Due[next]; Due.RemoveAt(next);
      Clock = due.Key; Do(due.Value);
    }
    Clock = to;
  }

  static Win W(string hwnd) { Win w = Windows.Find(delegate (Win x) { return x.Hwnd == N(hwnd); }); Must(w != null, "no window " + hwnd); return w; }
  static El E(string id) { El e = Elements.Find(delegate (El x) { return x.Id == N(id); }); Must(e != null, "no element " + id); return e; }

  // One thing that happens on the made-up PC. The parts of `line` are separated by tabs, and are texts as Field writes them.
  public static void Do(string line) {
    string[] f = line.Split('\t');
    for (int i = 0; i < f.Length; i++) f[i] = Unfield(f[i]);
    switch (f[0]) {
      case "procs": Pids.Clear(); for (int i = 1; i < f.Length; i++) Pids.Add(N(f[i])); break;
      case "window": {
        Must(!Windows.Exists(delegate (Win x) { return x.Hwnd == N(f[1]); }), "window " + f[1] + " twice");
        Win w = new Win(); w.Hwnd = N(f[1]); w.Pid = N(f[2]); w.Title = f[3]; w.Element = new FakeElement(); w.Element.Win = w; Windows.Add(w); break;
      }
      case "front": { Win w = W(f[1]); Windows.Remove(w); Windows.Insert(0, w); break; }
      case "close": { Win w = W(f[1]); w.Gone = true; Windows.Remove(w); foreach (El e in Elements) if (e.Window == w) e.Gone = true; break; }
      case "title": W(f[1]).Title = f[2]; break;
      case "element": {
        Must(!Elements.Exists(delegate (El x) { return x.Id == N(f[1]); }), "element " + f[1] + " twice");
        Must(f[3] == "button" || f[3] == "menuitem" || f[3] == "text", "no such kind: " + f[3]);
        El e = new El(); e.Id = N(f[1]); e.Window = W(f[2]); e.Kind = f[3]; e.Aid = f[4] == "-" ? "" : f[4];
        foreach (char c in f[5]) { Must("eithcxpl-".IndexOf(c) >= 0, "no such flag: " + c); if ("cxpl".IndexOf(c) >= 0) { Must(e.Open == "", "open in two ways: " + f[5]); e.Open = c.ToString(); } }
        e.Enabled = f[5].Contains("e"); e.Invoke = f[5].Contains("i"); e.Toggle = f[5].Contains("t"); e.Hidden = f[5].Contains("h"); e.Name = f[6];
        e.Element = new FakeElement(); e.Element.El = e; Elements.Add(e); break;
      }
      case "name": E(f[1]).Name = f[2]; break;
      case "flip": { El e = E(f[1]); e.Name = e.Name == f[2] ? f[3] : f[2]; break; }
      case "enabled": E(f[1]).Enabled = f[2] == "1"; break;
      case "fails": E(f[1]).Fails = f[2] == "1"; break;
      case "open": Must(f[2].Length == 1 && "cxpl".IndexOf(f[2]) >= 0, "no such way to be open: " + f[2]); E(f[1]).Open = f[2]; break;
      case "shown": for (int i = 2; i < f.Length; i++) { El e = E(f[i]); e.Hidden = f[1] == "x" ? !e.Hidden : f[1] == "0"; } break;
      case "gone": for (int i = 1; i < f.Length; i++) E(f[i]).Gone = true; break;
      case "on": {
        int id = E(f[1]).Id;
        if (!Rules.ContainsKey(id)) Rules[id] = new List<KeyValuePair<long, string>>();
        Rules[id].Add(new KeyValuePair<long, string>(long.Parse(f[2], CultureInfo.InvariantCulture), string.Join("\t", line.Split('\t'), 3, f.Length - 3)));
        break;
      }
      default: Must(false, "no such line: " + f[0]); break;
    }
  }

  public static void Pressed(El e, string how) {
    Did.Add("press\t" + e.Id + "\t" + how);
    if (how == "expand") e.Open = "x"; else if (how == "collapse") e.Open = "c";
    List<KeyValuePair<long, string>> rules;
    if (!Rules.TryGetValue(e.Id, out rules)) return;
    foreach (KeyValuePair<long, string> rule in rules.ToArray()) { if (rule.Key == 0) Do(rule.Value); else Due.Add(new KeyValuePair<long, string>(Clock + rule.Key, rule.Value)); }
  }

  // A text as one part of a line of the file: \\ for a \, and \u.... for what is not plain ASCII.
  public static string Field(string s) {
    StringBuilder b = new StringBuilder();
    foreach (char c in s) { if (c == '\\') b.Append("\\\\"); else if (c < ' ' || c > '~') b.Append("\\u").Append(((int)c).ToString("x4")); else b.Append(c); }
    return b.ToString();
  }
  public static string Unfield(string s) {
    StringBuilder b = new StringBuilder();
    for (int i = 0; i < s.Length; i++) {
      if (s[i] != '\\') { b.Append(s[i]); continue; }
      Must(i + 1 < s.Length, "a \\ at the end of " + s);
      if (s[i + 1] == '\\') { b.Append('\\'); i++; continue; }
      Must(s[i + 1] == 'u' && i + 5 < s.Length, "a \\ that means nothing in " + s);
      b.Append((char)int.Parse(s.Substring(i + 2, 4), NumberStyles.HexNumber, CultureInfo.InvariantCulture)); i += 5;
    }
    return b.ToString();
  }
  // FNV-1a over the text as UTF-8.
  public static string Hash(string s) {
    ulong hash = 0xcbf29ce484222325;
    foreach (byte b in new UTF8Encoding(false).GetBytes(s)) { hash ^= b; unchecked { hash *= 0x100000001b3; } }
    return hash.ToString("x16");
  }
}

// What the script reads of an element. One that is gone answers none of it.
public class FakeInfo {
  readonly FakeElement e;
  public FakeInfo(FakeElement e) { this.e = e; }
  void Alive() { if (e.Win != null ? e.Win.Gone : e.El.Gone) throw new ElementNotAvailableException(); }
  public string AutomationId { get { Alive(); return e.Win != null ? "" : e.El.Aid; } }
  public string Name { get { Alive(); if (e.Win == null) return e.El.Name; int at = e.Win.Title.IndexOf('&'); return at < 0 ? e.Win.Title : e.Win.Title.Remove(at, 1); } }
  public bool IsEnabled { get { Alive(); return e.Win != null || e.El.Enabled; } }
  public int ProcessId { get { Alive(); return e.Win != null ? e.Win.Pid : e.El.Window.Pid; } }
  public int NativeWindowHandle { get { Alive(); return e.Win != null ? e.Win.Hwnd : 0; } }
}

public class FakeCond {
  public readonly object P, V;
  public FakeCond(object p, object v) { P = World.Base(p); V = World.Base(v); }
}

public class FakePattern {
  readonly World.El e; readonly string how;
  public FakePattern(World.El e, string how) { this.e = e; this.how = how; }
  void Press(string asked, string pressed) {
    World.Must(asked == how, "a pattern pressed as another one");
    if (e.Gone) throw new ElementNotAvailableException();
    if (!e.Enabled || e.Fails) throw new ElementNotEnabledException();
    World.Pressed(e, pressed);
  }
  public void Invoke() { Press("invoke", "invoke"); }
  public void Toggle() { Press("toggle", "toggle"); }
  // UI Automation refuses to open what is open, to close what is closed, and either for what does neither.
  public void Expand() { if (e.Open == "x" || e.Open == "l") throw new InvalidOperationException(); Press("open", "expand"); }
  public void Collapse() { if (e.Open == "c" || e.Open == "l") throw new InvalidOperationException(); Press("open", "collapse"); }
  public FakePattern Current { get { World.Must(how == "open", "how far open a pattern is that does not open"); return this; } }
  public ExpandCollapseState ExpandCollapseState { get {
    if (e.Gone) throw new ElementNotAvailableException();
    switch (e.Open) { case "c": return ExpandCollapseState.Collapsed; case "x": return ExpandCollapseState.Expanded; case "p": return ExpandCollapseState.PartiallyExpanded; default: return ExpandCollapseState.LeafNode; }
  } }
}

// The desktop (neither Win nor El), a window or something in one.
public class FakeElement {
  public static FakeElement RootElement;
  public static readonly string AutomationIdProperty = "AutomationId", ControlTypeProperty = "ControlType";
  public World.Win Win; public World.El El;
  public FakeInfo Current { get { return new FakeInfo(this); } }

  public FakeElement[] FindAll(object scope, object cond) {
    scope = World.Base(scope); cond = World.Base(cond);
    List<FakeElement> found = new List<FakeElement>();
    if (Win == null) {
      World.Must(El == null && (TreeScope)scope == TreeScope.Children && cond == Condition.TrueCondition, "another search of the desktop");
      foreach (World.Win w in World.Windows) found.Add(w.Element);
      return found.ToArray();
    }
    World.Must((TreeScope)scope == TreeScope.Descendants, "another scope");
    if (Win.Gone) throw new ElementNotAvailableException();
    FakeCond c = (FakeCond)cond;
    World.Must((string)c.P == ControlTypeProperty && (c.V == ControlType.Button || c.V == ControlType.MenuItem), "another search for all");
    string kind = c.V == ControlType.Button ? "button" : "menuitem";
    foreach (World.El e in World.Elements) if (e.Window == Win && !e.Gone && !e.Hidden && e.Kind == kind) found.Add(e.Element);
    return found.ToArray();
  }

  public FakeElement FindFirst(object scope, object cond) {
    scope = World.Base(scope); FakeCond c = (FakeCond)World.Base(cond);
    World.Must(Win != null && (TreeScope)scope == TreeScope.Descendants && (string)c.P == AutomationIdProperty, "another search for one");
    if (Win.Gone) throw new ElementNotAvailableException();
    string id = (string)c.V, who = World.Caller.Invoke()[0].ToString();
    if (who == "Find-MeetingWindow") { World.Must(id == "hangup-button", "the window is told by " + id); World.Did.Add("search\t" + Win.Hwnd); }
    else { World.Must(who == "Refresh-Buttons", "a search by " + who); if (id == "hangup-button") World.Did.Add("buttons\t" + Win.Hwnd); }
    foreach (World.El e in World.Elements) if (e.Window == Win && !e.Gone && !e.Hidden && string.Equals(e.Aid, id, StringComparison.Ordinal)) return e.Element;
    return null;
  }

  public FakePattern GetCurrentPattern(object pattern) {
    pattern = World.Base(pattern);
    World.Must(El != null && (pattern == InvokePattern.Pattern || pattern == TogglePattern.Pattern || pattern == ExpandCollapsePattern.Pattern), "another pattern");
    string how = pattern == InvokePattern.Pattern ? "invoke" : pattern == TogglePattern.Pattern ? "toggle" : "open";
    if (El.Gone || !(how == "invoke" ? El.Invoke : how == "toggle" ? El.Toggle : El.Open != "")) throw new InvalidOperationException("Unsupported Pattern.");
    return new FakePattern(El, how);
  }
}

public class FakeWatch {
  long from = World.Clock;
  public static FakeWatch StartNew() { return new FakeWatch(); }
  public long ElapsedMilliseconds { get { return World.Clock - from; } }
  public TimeSpan Elapsed { get { return TimeSpan.FromMilliseconds(World.Clock - from); } }
  public void Restart() { from = World.Clock; }
}

public class FakeTask {
  public bool IsCompleted { get { return World.Lines.Count > 0 || World.Eof; } }
  public string Result { get { return World.Lines.Count > 0 ? World.Lines.Dequeue() : null; } }
}
public class FakeStdin { public FakeTask ReadLineAsync() { return new FakeTask(); } }
'@
[World]::Caller = { (Get-PSCallStack)[1].FunctionName }

function Get-Process {
  param($Name, $Id, $ErrorAction)
  if ($null -ne $Id) { return [World]::Self }
  if ($Name -ne 'ms-teams') { throw "harness: Get-Process $Name" }
  foreach ($p in [World]::Pids) { [pscustomobject]@{ Id = [int]$p } }
}
function Start-Sleep { param($Milliseconds) [World]::Advance([long]$Milliseconds) }

# ---------- changing the source (as in deck-golden.ps1) ----------

# Replaces `find` (plain text), which must be there exactly `times` times.
function Swap([string]$source, [string]$find, [string]$with, [int]$times = 1) {
  $count = ($source.Length - $source.Replace($find, '').Length) / $find.Length
  if ($count -ne $times) { throw "Expected $times of [$find] in the source, found $count. The source changed: look at this harness again." }
  $source.Replace($find, $with)
}

$source = [IO.File]::ReadAllText($Script).Replace("`r`n", "`n")
$source = Swap $source '[Console]::OutputEncoding = [Text.Encoding]::UTF8' ''
$source = Swap $source 'Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes' ''
$source = Swap $source '[System.Windows.Automation.AutomationElement]' '[FakeElement]'
$source = Swap $source 'System.Windows.Automation.PropertyCondition' 'FakeCond'
$source = Swap $source '[DateTime]::Now' '[World]::Now' 3
$source = Swap $source '[Diagnostics.Stopwatch]::StartNew()' '[FakeWatch]::StartNew()' 2
$source = Swap $source '[Console]::Out.WriteLine(' '[World]::Say(' 2
$source = Swap $source '[Console]::Out.Flush()' '' 2
$source = Swap $source 'IO.StreamReader([Console]::OpenStandardInput(), [Text.Encoding]::UTF8)' 'FakeStdin'
$source = Swap $source 'exit 0' '[World]::Exit(); return' 2
if ($source.Contains('[Console]')) { throw 'The source uses the console in a way that this harness has no stand-in for.' }
# The script's functions and its start, and what it does over and over.
$loop = "`nwhile (`$true) {`n"
$null = Swap $source $loop ''
$at = $source.IndexOf($loop); $end = $source.TrimEnd().LastIndexOf('}')
$start = [scriptblock]::Create($source.Substring(0, $at))
$pass = [scriptblock]::Create($source.Substring($at + $loop.Length, $end - $at - $loop.Length))

# ---------- the file ----------

$lines = New-Object System.Collections.Generic.List[string]
function Say([string[]]$text) { foreach ($t in $text) { $lines.Add($t) } }
# What the script did since this was last asked.
function Did { $did = [World]::Did.ToArray(); [World]::Did.Clear(); , $did }

# The parts of a line as they are written in this harness: separated by two spaces or more, '' for an empty text.
function Parts([string]$line) { (($line.Trim() -split '\s{2,}') | ForEach-Object { if ($_ -eq "''") { '' } else { $_ } }) -join "`t" }

# A meeting: the window, its seven buttons, and the reactions, which are there once "React" is pressed. Chat, React and
# Share can only be opened and closed, as in Teams. The rest is not as Teams was last seen to be, so that more is in most
# sessions: the microphone is a switch (in Teams it is pressed as a button), the hand is a button of the window (in Teams
# it is in the reactions menu) and the reactions go by their names alone (in Teams they have ids). The sessions further
# down that say so have a meeting as it was seen.
$TEMPLATE = @(
  'procs  100'
  'window  501  100  {title}'
  'element  11  501  button  chat-button  ec  {chat}'
  'element  12  501  button  raisehands-button  ei  {hand}'
  'element  13  501  button  reaction-menu-button  ec  React'
  'element  14  501  button  video-button  ei  {cam}'
  'element  15  501  button  microphone-button  et  {mic}'
  'element  16  501  button  share-button  ec  {share}'
  'element  17  501  button  hangup-button  ei  Leave (Ctrl+Shift+H)'
) | ForEach-Object { Parts $_ }
$USUAL = @{ title = 'Weekly sync | Microsoft Teams'; chat = 'Chat'; hand = 'Raise'; cam = 'Turn camera on (Ctrl+Shift+O)'; mic = 'Mute mic (Ctrl+Shift+M)'; share = 'Share (Ctrl+Shift+E)' }
function Meeting([hashtable]$with = @{}) {
  foreach ($line in $TEMPLATE) {
    foreach ($key in $USUAL.Keys) { $text = if ($with.ContainsKey($key)) { $with[$key] } else { $USUAL[$key] }; $line = $line.Replace("{$key}", $text) }
    $line
  }
}
# The buttons change their names when they are pressed, and the reactions come and go: their menu closes when one of
# them is pressed. The window closes when the meeting is left.
$LIVELY = @(
  'element  21  501  button  -  eih  Like'
  'element  22  501  button  -  eih  Heart'
  'element  23  501  menuitem  -  eih  Applause'
  'element  24  501  menuitem  -  eih  Surprised'
  'element  25  501  button  -  eih  Laugh'
  'on  11  0  flip  11  Chat  Chat, 2 unread messages'
  'on  12  0  flip  12  Raise  Lower hand'
  'on  13  250  shown  x  21  22  23  24  25'
  'on  14  0  flip  14  Turn camera on (Ctrl+Shift+O)  Turn camera off (Ctrl+Shift+O)'
  'on  15  0  flip  15  Mute mic (Ctrl+Shift+M)  Unmute mic (Ctrl+Shift+M)'
  'on  16  0  flip  16  Share (Ctrl+Shift+E)  Stop sharing'
  'on  17  0  close  501'
  'on  21  0  shown  0  21  22  23  24  25'
  'on  21  0  open  13  c'
  'on  22  0  shown  0  21  22  23  24  25'
  'on  22  0  open  13  c'
  'on  23  0  shown  0  21  22  23  24  25'
  'on  23  0  open  13  c'
  'on  24  0  shown  0  21  22  23  24  25'
  'on  24  0  open  13  c'
  'on  25  0  shown  0  21  22  23  24  25'
  'on  25  0  open  13  c'
) | ForEach-Object { Parts $_ }

# Runs the script from its start. `steps` are lines of the file: what happens on the PC, or
#   pass         the script goes round once: the lines that came, its look at the meeting, and its 400 ms of sleep
#   line <text>  a line comes from the helper
#   eof          the helper closes the pipe
#   tick <ms>    time passes
# `then` is called with what the script did after each.
function Play([string[]]$steps, [scriptblock]$then) {
  [World]::Reset()
  $begun = $false
  foreach ($step in $steps) {
    $f = $step -split "`t"
    if (-not $begun -and $f[0] -in 'pass', 'line', 'eof', 'tick') { $begun = $true; . $start; & $then 'begin' (Did) }
    switch ($f[0]) {
      'pass' { if ([World]::Exited) { throw 'harness: a pass after the script ended' }; . $pass }
      'line' { [World]::Lines.Enqueue([World]::Unfield($f[1])) }
      'eof' { [World]::Eof = $true }
      'tick' { [World]::Advance([long]$f[1]) }
      default { [World]::Do($step) }
    }
    & $then $step (Did)
  }
}

Say '# Test vectors for edge-native''s Teams bridge, made by edge-native/tools/teams-golden.ps1 from'
Say '# teams-edge/helper/teams-uia.ps1. Do not edit: run the harness again. It explains how they are made.'
Say '# The parts of a line are separated by tabs. A text has \\ for a \ and \u.... for what is not plain ASCII.'
Say '#'
Say '# What is on the made-up PC:'
Say '#   procs <pid> ...                    the processes called ms-teams'
Say '#   window <hwnd> <pid> <title>        a window, behind the others'
Say '#   front <hwnd>                       it comes to the front'
Say '#   close <hwnd>                       it is gone, with all that is in it'
Say '#   title <hwnd> <title>'
Say '#   element <id> <hwnd> <button|menuitem|text> <automation id or -> <flags> <name>   something in a window, after what'
Say '#                                      is there. Flags: e enabled, i can be invoked, t can be toggled, h not there yet,'
Say '#                                      and for what can be expanded and collapsed how far open it is: c collapsed,'
Say '#                                      x expanded, p partly expanded, l a leaf, which takes neither'
Say '#   name <id> <name>, flip <id> <name> <name>, enabled <id> <0|1>'
Say '#   fails <id> <0|1>                   pressing it fails'
Say '#   open <id> <c|x|p|l>                how far open it is now. Expanding it makes it x, collapsing it c'
Say '#   shown <0|1|x> <id> ...             they are there or not (x: the other way round)'
Say '#   gone <id> ...                      they are gone for good'
Say '#   on <id> <ms> <what>                when it is pressed, that happens so much later'
Say '# What the bridge is given:'
Say '#   begin                              it starts'
Say '#   pass                               it goes round once: the lines that came, its look at the meeting, and 400 ms of sleep'
Say '#   line <text>                        a line from the helper'
Say '#   eof                                the helper closes the pipe'
Say '#   tick <ms>                          time passes'
Say '# And what the script then did:'
Say '#   out <line>                         a line to the helper'
Say '#   search <hwnd>                      it looked through a window for the hang-up button'
Say '#   buttons <hwnd>                     it looked through it for all seven buttons'
Say '#   press <id> <invoke|toggle|expand|collapse>'
Say '#   exit'
Say '#'
Say '# template <what is on the PC>         a meeting, for the lines that follow. {title} and so on are given by each'
Say '# state <title> <mic> <cam> <hand> <share> <chat> <line>   what the script says of such a meeting'
Say '# reaction <word> <button|menuitem> <name> <0|1>   whether "react <word>" presses one of that name, in a meeting'
Say '# log <text> <line>                    a text for the helper''s log, as the script writes it'
Say '# every <first> <last> <hash>          the same for all characters from the first to the last in one text: FNV-1a of the line'
Say '# session <name>, then what happens and what the script did'

foreach ($line in $TEMPLATE) { Say "template`t$line" }

# ---------- what it says of a meeting ----------

function State([string]$title, [string]$mic, [string]$cam, [string]$hand, [string]$share, [string]$chat) {
  $said = New-Object System.Collections.Generic.List[string]
  Play (@(Meeting @{ title = $title; mic = $mic; cam = $cam; hand = $hand; share = $share; chat = $chat }) + 'pass') { param($step, $did) if ($step -eq 'pass') { $said.AddRange([string[]]@($did | Where-Object { $_ -like "out`t*" })) } }
  if ($said.Count -ne 1) { throw "harness: $($said.Count) lines for one meeting" }
  Say "state`t$title`t$mic`t$cam`t$hand`t$share`t$chat`t$($said[0].Substring(4))"
}
# Each of these is the name of every button in turn, so that it shows which words count for which.
$texts = @(
  'Mute mic (Ctrl+Shift+M)', 'Unmute mic (Ctrl+Shift+M)', 'Mute mic', 'Unmute mic', 'Unmute', 'unmute', 'UNMUTE', 'UnMuTe mic', ' Unmute', 'Mic unmute', 'Please unmute', 'Unmut', 'Unmuted', '\u000aUnmute', 'Un mute', 'Mute'
  'Turn camera on (Ctrl+Shift+O)', 'Turn camera off (Ctrl+Shift+O)', 'Turn camera off', 'TURN CAMERA OFF', 'turn  camera off', 'Stop video', 'stop VIDEO now', 'Camera off', 'Camera off ', 'camera OFF', 'Camera off\u000a', 'Camera off\u000a\u000a', 'Camera off\u000d\u000a', 'Camera off\u000d', 'Camera offline', 'Turn camera on', 'Camera', 'Start video', 'Stop vid', 'stop v\u0130deo', 'stop v\u0131deo', 'STOP V\u0130DEO'
  'Raise', 'Lower hand', 'lower', 'LOWER YOUR HAND', 'Raise your hand', 'Flower', 'Low', 'L\u00f6wer', 'lo\u00adwer', '\u212aower', 'Lower\u0000'
  'Share (Ctrl+Shift+E)', 'Stop sharing', 'STOP', 'stop', 'Unstoppable', 'St op', 'Share', '\u017ftop', 'Non-stop'
  'Chat', 'Chat, 2 unread messages', 'UNREAD', 'Unread', 'New message', 'new messages', 'NEW MESSAGE', 'New  message', 'Newmessage', 'Chat (1 new message)', 'Read', 'unrea d'
  '', ' ', 'x', '"quoted" \\ and <b>&''</b>', '\u00e9\u00e8 \u65e5\u672c\u8a9e \ud83c\udfb5', '\u0009tab and\u000anew line'
)
foreach ($text in $texts) { State $USUAL.title $text $text $text $text $text }
$titles = @(
  'Weekly sync | Microsoft Teams', 'Weekly sync', 'Weekly sync|Microsoft Teams', 'Weekly sync  |  Microsoft Teams  ', 'Weekly sync | microsoft teams', 'Weekly sync | MICROSOFT TEAMS',
  'Weekly sync | Microsoft Teams | Microsoft Teams', 'Weekly sync | Microsoft Teams | More', 'Microsoft Teams', '| Microsoft Teams', ' | Microsoft Teams', 'Microsoft Teams | Microsoft Teams',
  'A | B | Microsoft Teams', 'A || Microsoft Teams', 'A | | Microsoft Teams', 'A - Microsoft Teams', 'A | Microsoft  Teams', 'A | MicrosoftTeams', 'A | Microsoft Teams.', 'A | Microsoft Teams (2)',
  'A | Microsoft Teams\u000a', 'A | Microsoft Teams\u000a\u000a', 'A | Microsoft Teams\u000d\u000a', 'A\u000a| Microsoft Teams', 'A\u0009|\u0009Microsoft Teams\u0009', 'A | Microsoft\u00a0Teams', 'A | Microsoft\u0009Teams',
  'A | M\u0131crosoft Teams', 'A | M\u0130crosoft Teams', 'A | Micro\u017foft Teams', 'A | Microsoft Team\u017f', 'A | Microsoft Teams\u200b', 'A \uff5c Microsoft Teams',
  'Q&A session | Microsoft Teams', 'R&D & Sales | Microsoft Teams', 'A && B | Microsoft Teams', '&Start | Microsoft Teams',
  '', ' ', '|', 'Meeting with "quotes" \\ <tags> & ''more'' | Microsoft Teams', 'R\u00e9union \u65e5\u672c\u8a9e \ud83c\udfb5 | Microsoft Teams', '  Spaces around   | Microsoft Teams'
)
# And what counts as the white space around the "|", one character at a time.
foreach ($space in 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x1c, 0x1d, 0x1e, 0x1f, 0x20, 0x85, 0xa0, 0x1680, 0x180e, 0x2000, 0x2001, 0x2002, 0x2003, 0x2004, 0x2005, 0x2006, 0x2007, 0x2008, 0x2009, 0x200a, 0x200b, 0x200c, 0x200d, 0x2028, 0x2029, 0x202f, 0x205f, 0x2060, 0x3000, 0xfeff) {
  $s = '\u' + $space.ToString('x4'); $titles += "A$s|$($s)Microsoft Teams$s"
}
foreach ($title in $titles) { State $title $USUAL.mic $USUAL.cam $USUAL.hand $USUAL.share $USUAL.chat }

# ---------- which button is a reaction ----------

# The one with the name is there once "React" is pressed: what is in the window before that is no reaction.
function Reaction([string]$word, [string]$kind, [string]$name) {
  $pressed = @{ it = $false }
  $steps = @(Meeting) + "element`t21`t501`t$kind`t-`teih`t$name" + "on`t13`t0`tshown`t1`t21" + 'pass' + "line`treact $word" + 'pass'
  Play $steps { param($step, $did) if ($did -contains "press`t21`tinvoke") { $pressed.it = $true } }
  Say "reaction`t$word`t$kind`t$name`t$([int]$pressed.it)"
}
$words = 'like', 'love', 'applause', 'wow', 'laugh'
$wanted = @{ like = @('Like'); love = 'Love', 'Heart'; applause = @('Applause'); wow = @('Surprised'); laugh = @('Laugh') }
foreach ($word in $words) { foreach ($want in $wanted[$word]) {
  foreach ($name in @(
      $want, $want.ToUpper(), $want.ToLower(), " $want", "$want ", "$want reaction", "$want reactions", "$want reaction, 3 people", "$want reaction, 12 people reacted", "$($want.ToUpper()) REACTION",
      "$want  reaction", "${want}reaction", "Send $want", "Dis$($want.ToLower())", "React with $want", "A button that ends in $want", "A button that ends with $want", "$want!", "$want (1)", "${want}s", '', 'React', "$want\u000a"
    )) { Reaction $word 'button' $name }
  foreach ($name in $want, "$want reaction", "Send a $want", "Not it") { Reaction $word 'menuitem' $name }
} }
foreach ($pair in @('like', 'Heart'), @('love', 'Love'), @('love', 'Heart'), @('wow', 'Wow'), @('wow', 'Surprised'), @('laugh', 'Laughing'), @('LIKE', 'Like'), @('Wow', 'surprised'), @('heart', 'Heart'), @('surprised', 'Surprised'), @('like!', 'Like'),
    @('like', 'L\u0130KE'), @('like', 'l\u0131ke'), @('like', 'Li\u212ae'), @('like', 'LI\u212aE'), @('like', 'Li\u00adke'), @('like', 'Dis-li\u212ae'), @('like', 'li\u212ae reaction'), @('applause', 'APPLAU\u017fE'), @('like', 'Like\u200b'), @('like', 'Like\u0000'), @('applause', 'Applause \ud83d\udc4f reaction'), @('applause', '\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f Applause'),
    @('applause', '\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4f\ud83d\udc4fApplause')) {
  Reaction $pair[0] 'button' $pair[1]
}

# ---------- how it writes a line ----------

function Logged([string]$text) {
  [World]::Did.Clear()
  Log ([World]::Unfield($text))
  $did = Did
  if ($did.Length -ne 1) { throw "harness: $($did.Count) lines for one text" }
  $did[0].Substring(4)
}
[World]::Reset()
. $start
$null = Did
foreach ($text in 'Teams UI Automation bridge started', '', 'plain', '"quoted"', 'back\\slash', "it's <b>bold</b> & more", 'tab\u0009new\u000aline\u000dreturn', '\u0000\u0001\u0008\u000c\u001f\u007f', '\u0080\u0085\u009f\u00a0', '\u2028\u2029\ufeff\ufffd', 'na\u00efve \u2013 \u65e5\u672c\u8a9e \ud83c\udfb5', '/ = + % ` ~', '\ud83c alone') {
  Say "log`t$text`t$(Logged $text)"
}
# Every character there is, but for the halves of the ones that take two.
for ($first = 0; $first -lt 0x10000; $first += 0x800) {
  if ($first -eq 0xd800) { continue }
  $text = -join ($first..($first + 0x7ff) | ForEach-Object { [char]$_ })
  [World]::Did.Clear(); Log $text; $did = Did
  Say "every`t$($first.ToString('x4'))`t$(($first + 0x7ff).ToString('x4'))`t$([World]::Hash([World]::Unfield($did[0].Substring(4))))"
}

# ---------- whole sessions ----------

# `steps` as they are written here: see Parts. "meeting" and "lively" stand for the lines above.
function Session([string]$name, [string]$steps) {
  Say "session`t$name"
  $all = foreach ($line in ($steps -split "`n")) {
    $line = $line.Trim()
    if (-not $line) { continue }
    if ($line -eq 'meeting') { Meeting } elseif ($line -eq 'lively') { $LIVELY } else { Parts $line }
  }
  Play $all { param($step, $did) Say $step; Say $did }
}

Session 'no-teams' @'
  pass
  pass
  pass
  tick  5000
  pass
'@

Session 'teams-starts-later' @'
  pass
  procs  100
  pass
  window  401  100  Chat | Microsoft Teams
  pass
  pass
  procs
  pass
  procs  100  200
  pass
'@

# A window without a hang-up button is searched when it is new, when its title changed, and 30 seconds later.
Session 'a-window-without-a-meeting' @'
  procs  100
  window  401  100  Chat | Microsoft Teams
  element  41  401  button  new-chat-button  ei  New chat
  pass
  pass
  pass
  tick  27000
  pass
  pass
  pass
  pass
  pass
  pass
  pass
  pass
  title  401  Calendar | Microsoft Teams
  pass
  pass
  title  401  CALENDAR | Microsoft Teams
  pass
  title  401  Calendar | Microsoft Teams
  pass
  window  402  100  Settings
  pass
  pass
  tick  29000
  pass
  pass
  pass
  close  402
  pass
  window  402  100  Settings
  pass
  window  403  300  Somebody else's window
  element  43  403  button  hangup-button  ei  Leave
  pass
'@

# While there is no meeting it looks with every pass, so a meeting is found within one.
Session 'a-meeting-starts-and-ends' @'
  procs  100
  window  401  100  Chat | Microsoft Teams
  pass
  pass
  meeting
  lively
  pass
  pass
  pass
  pass
  pass
  pass
  pass
  pass
  pass
  pass
  pass
  line  leave
  pass
  pass
  pass
  tick  30000
  pass
  pass
'@

# The window is there before the meeting is: the hang-up button is only found at the next search of the window.
Session 'joining-in-a-window-that-was-searched' @'
  procs  100
  window  501  100  Weekly sync | Microsoft Teams
  element  51  501  button  prejoin-join-button  ei  Join now
  pass
  pass
  gone  51
  element  11  501  button  chat-button  ei  Chat
  element  15  501  button  microphone-button  et  Mute mic (Ctrl+Shift+M)
  element  17  501  button  hangup-button  ei  Leave (Ctrl+Shift+H)
  pass
  pass
  tick  25000
  pass
  tick  3000
  pass
  pass
  pass
  pass
  pass
'@

Session 'joining-in-a-window-that-is-renamed' @'
  procs  100
  window  501  100  Weekly sync | Microsoft Teams
  pass
  pass
  element  17  501  button  hangup-button  ei  Leave (Ctrl+Shift+H)
  element  15  501  button  microphone-button  et  Unmute mic (Ctrl+Shift+M)
  pass
  title  501  Meeting in "Weekly sync" | Microsoft Teams
  pass
  pass
'@

# In a meeting it looks for the window every 2 seconds, and reads the buttons it has with every pass.
Session 'a-meeting-as-it-goes' @'
  meeting
  lively
  pass
  pass
  name  15  Unmute mic (Ctrl+Shift+M)
  pass
  pass
  pass
  pass
  name  14  Turn camera off (Ctrl+Shift+O)
  enabled  16  0
  pass
  pass
  title  501  Another name | Microsoft Teams
  pass
  pass
  pass
  pass
  enabled  16  1
  name  11  Chat, 1 unread message
  name  12  Lower hand
  name  16  Stop sharing
  pass
  pass
  tick  1700
  pass
  tick  1599
  pass
  pass
  tick  10000
  pass
  pass
'@

Session 'every-command' @'
  meeting
  lively
  pass
  line  mute
  pass
  pass
  line  video
  pass
  line  hand
  pass
  line  chat
  pass
  line  share
  pass
  line  mute
  line  video
  line  hand
  pass
  pass
  line  MUTE
  pass
  line  Video
  pass
  line  \u0020\u0020hand\u0020
  pass
  line  \u0009share\u0009
  pass
  line  mute now
  pass
  line  mute\u0020\u0020
  pass
  line  chat\u0009x
  pass
  line  \u00a0mute
  pass
  line  mute\u3000
  pass
  line  \u180emute
  pass
  line  \u200bmute
  pass
  line  \u0085mute\u2028
  pass
  line  mutE\u000b\u000c
  pass
  line  \u001cmute
  pass
  line  ''
  pass
  line  \u0020
  pass
  line  bogus
  pass
  line  mut
  pass
  line  mutes
  pass
  line  microphone-button
  pass
  line  toggleMute
  pass
  line  m\u0131c
  pass
  line  v\u0130deo
  pass
  line  V\u0130DEO
  pass
  line  v\u0131deo
  pass
  line  leave
  pass
  pass
'@

Session 'reactions' @'
  meeting
  lively
  pass
  line  react like
  pass
  pass
  line  react love
  pass
  line  react applause
  pass
  line  react wow
  pass
  line  react laugh
  pass
  line  REACT LIKE
  pass
  line  React Wow
  pass
  line  react like and more
  pass
  line  \u0020react\u0020love\u0020
  pass
  line  react
  pass
  line  react\u0020
  pass
  line  react\u0020\u0020like
  pass
  line  react bogus
  pass
  line  react Like!
  pass
  line  react heart
  pass
  line  react\u0009like
  pass
  line  reactlike
  pass
  line  react l\u0131ke
  pass
  line  react L\u0130KE
  pass
  line  react li\u212ae
  pass
  line  \u017fhare
  pass
  pass
'@

# The menu takes its time, or the reaction is not in it: the script looks every 150 ms for 2.5 seconds, then closes the
# menu. A reaction that has only its name is pressed at the last of these looks.
Session 'a-reaction-that-comes-late-or-never' @'
  meeting
  element  21  501  button  -  eih  Like
  element  22  501  button  -  eih  Heart
  on  13  2300  shown  1  21
  on  21  0  open  13  c
  pass
  line  react like
  pass
  pass
  shown  0  21
  on  21  0  shown  0  21
  line  react love
  pass
  pass
  shown  0  21
  line  react like
  line  mute
  pass
  pass
'@

# Of the things with the reaction's name that come when the menu is asked for, the first that takes a press gets it:
# the buttons before the menu items.
Session 'a-reaction-among-other-buttons' @'
  meeting
  element  31  501  button  -  eih  Like this message
  element  32  501  button  -  eih  Unlike
  element  33  501  menuitem  -  eih  Like
  element  34  501  button  -  eih  Like
  element  35  501  button  -  eih  Like reaction
  on  13  0  shown  x  31  32  33  34  35
  on  32  0  shown  0  31  32  33  34  35
  on  32  0  open  13  c
  on  33  0  shown  0  31  32  33  34  35
  on  33  0  open  13  c
  on  34  0  shown  0  31  32  33  34  35
  on  34  0  open  13  c
  on  35  0  shown  0  31  32  33  34  35
  on  35  0  open  13  c
  pass
  line  react like
  pass
  gone  32
  line  react like
  pass
  fails  34  1
  line  react like
  pass
  fails  35  1
  line  react like
  pass
  gone  33
  line  react like
  pass
  pass
'@

# A reaction is pressed like a button of the meeting: Invoke, else Toggle, else it is opened or closed.
Session 'a-reaction-that-can-not-be-pressed' @'
  meeting
  element  31  501  button  -  eh  Like
  element  32  501  button  -  elh  Like
  element  33  501  menuitem  -  ih  Like
  element  34  501  text  -  eih  Like
  element  35  501  menuitem  -  ch  Like
  on  13  0  shown  x  31  32  33  34  35
  on  33  0  shown  0  31  32  33  34  35
  on  33  0  open  13  c
  on  35  0  shown  0  31  32  33  34  35
  on  35  0  open  13  c
  pass
  line  react like
  pass
  enabled  35  1
  line  react like
  pass
  line  react like
  pass
  enabled  33  1
  line  react like
  pass
  element  36  501  button  -  etxh  Like
  on  13  0  shown  x  36
  line  react like
  pass
  pass
'@

Session 'reacting-without-the-button' @'
  meeting
  gone  13
  pass
  line  react like
  pass
  pass
'@

Session 'reacting-when-the-menu-button-fails' @'
  meeting
  lively
  pass
  fails  13  1
  line  react like
  pass
  fails  13  0
  line  react like
  pass
  enabled  13  0
  line  react like
  pass
  pass
'@

Session 'the-window-closes-in-the-middle-of-a-reaction' @'
  meeting
  on  13  400  close  501
  pass
  line  react like
  pass
  pass
  pass
'@

# Invoke where there is such a pattern, else Toggle, else ExpandCollapse, and what it says when none works.
Session 'buttons-that-take-no-press' @'
  meeting
  lively
  element  61  501  button  -  ei  Something else
  pass
  enabled  14  0
  line  video
  pass
  pass
  enabled  14  1
  line  video
  pass
  fails  15  1
  line  mute
  pass
  fails  15  0
  line  mute
  pass
  pass
'@

Session 'buttons-with-other-patterns' @'
  procs  100
  window  501  100  Call | Microsoft Teams
  element  11  501  button  chat-button  -  Chat
  element  12  501  button  raisehands-button  e  Raise
  element  13  501  button  reaction-menu-button  eit  React
  element  14  501  button  video-button  it  Turn camera on
  element  15  501  button  microphone-button  et  Mute
  element  16  501  button  share-button  t  Share
  element  17  501  button  hangup-button  ei  Leave
  pass
  line  chat
  pass
  line  hand
  pass
  line  react bogus
  line  react like
  pass
  line  video
  pass
  line  mute
  pass
  line  share
  pass
  pass
'@

# A button that takes neither Invoke nor Toggle is opened when it is closed or partly open, and closed when it is open.
# A leaf can be neither. Invoke comes first and Toggle second where a button takes more than one.
Session 'buttons-that-open-and-close' @'
  procs  100
  window  501  100  Call | Microsoft Teams
  element  11  501  button  chat-button  ec  Chat
  element  12  501  button  raisehands-button  el  Raise
  element  13  501  button  reaction-menu-button  ep  React
  element  14  501  button  video-button  eic  Turn camera on
  element  15  501  button  microphone-button  etc  Mute
  element  16  501  button  share-button  ex  Share
  element  17  501  button  hangup-button  eitx  Leave
  pass
  line  chat
  pass
  line  chat
  pass
  line  chat
  line  share
  pass
  line  share
  pass
  line  hand
  pass
  line  react like
  pass
  line  video
  line  mute
  pass
  open  11  p
  line  chat
  pass
  open  11  l
  line  chat
  pass
  open  11  x
  enabled  11  0
  line  chat
  pass
  enabled  11  1
  fails  11  1
  line  chat
  pass
  fails  11  0
  line  chat
  pass
  gone  11
  line  chat
  pass
  line  leave
  pass
  pass
'@

# A button that is not there is looked for when it is asked for.
Session 'a-button-that-comes-later' @'
  meeting
  lively
  gone  12
  shown  0  16
  pass
  pass
  line  hand
  pass
  line  share
  pass
  shown  1  16
  pass
  pass
  pass
  pass
  pass
  pass
  line  share
  pass
  pass
  line  share
  pass
  element  62  501  button  raisehands-button  ei  Raise
  pass
  line  hand
  pass
  pass
'@

Session 'buttons-with-the-same-id-and-ids-in-other-letters' @'
  procs  100
  window  501  100  Call | Microsoft Teams
  element  10  501  button  Microphone-Button  ei  Not this one
  element  11  501  text  microphone-button  et  Unmute mic
  element  12  501  button  microphone-button  et  Mute mic
  element  13  501  menuitem  video-button  ei  Turn camera off
  element  14  501  button  video-button  ei  Turn camera on
  element  15  501  button  HANGUP-BUTTON  ei  Not this one either
  element  16  501  button  hangup-button\u0020  ei  Nor this
  pass
  element  17  501  button  hangup-button  ei  Leave
  tick  30000
  pass
  line  mute
  line  video
  pass
  pass
'@

Session 'commands-without-a-meeting' @'
  pass
  line  mute
  pass
  line  hand
  pass
  line  react like
  pass
  line  leave
  pass
  procs  100
  window  401  100  Chat | Microsoft Teams
  pass
  line  mute
  pass
  line  video
  pass
  pass
'@

# A command makes it look for the window at once.
Session 'a-command-makes-it-look-again' @'
  meeting
  lively
  pass
  pass
  line  bogus
  pass
  pass
  line  ''
  pass
  pass
  pass
  pass
  pass
  pass
'@

Session 'the-meeting-ends-in-its-window' @'
  meeting
  lively
  pass
  pass
  gone  11  12  13  14  15  16  17
  pass
  pass
  pass
  pass
  pass
  pass
  element  71  501  button  hangup-button  ei  Leave (Ctrl+Shift+H)
  element  72  501  button  microphone-button  et  Mute mic (Ctrl+Shift+M)
  pass
  tick  30000
  pass
  pass
'@

Session 'two-meeting-windows' @'
  meeting
  lively
  window  502  100  Other call | Microsoft Teams
  element  81  502  button  hangup-button  ei  Leave
  element  82  502  button  microphone-button  ei  Unmute
  pass
  pass
  front  502
  pass
  pass
  pass
  pass
  pass
  line  mute
  pass
  front  501
  pass
  pass
  line  mute
  pass
  pass
'@

Session 'the-other-process-has-the-meeting' @'
  procs  100  200
  window  401  100  Chat | Microsoft Teams
  window  601  300  Not Teams
  element  91  601  button  hangup-button  ei  Leave
  window  501  200  Call | Microsoft Teams
  element  17  501  button  hangup-button  ei  Leave
  element  15  501  button  microphone-button  et  Mute
  pass
  pass
  procs  100
  pass
  pass
  pass
  pass
  pass
'@

Session 'the-helper-closes-the-pipe' @'
  meeting
  lively
  pass
  line  mute
  line  video
  eof
  pass
'@

Session 'the-pipe-closes-at-once' @'
  eof
  pass
'@

# ----- a meeting as Teams was seen to have it -----

# The reactions have ids: one with the id is the reaction, whatever its name. Where a reaction is in the window by its
# id, none is pressed for its name. In these the buttons of the meeting stay while the menu is open.
Session 'reactions-by-their-ids' @'
  meeting
  element  20  501  button  -  eih  Like
  element  21  501  button  like-button  eih  Thumbs up
  element  22  501  menuitem  heart-button  eih  Love
  element  23  501  button  heart-button  ih  Heart
  element  24  501  button  -  eih  Applause
  element  25  501  button  Like-Button  eih  Surprised
  on  13  100  shown  x  20  21  22  23  24  25
  on  20  0  shown  0  20  21  22  23  24  25
  on  20  0  open  13  c
  on  21  0  shown  0  20  21  22  23  24  25
  on  21  0  open  13  c
  on  22  0  shown  0  20  21  22  23  24  25
  on  22  0  open  13  c
  on  24  0  shown  0  20  21  22  23  24  25
  on  24  0  open  13  c
  on  25  0  shown  0  20  21  22  23  24  25
  on  25  0  open  13  c
  pass
  line  react like
  pass
  line  react love
  pass
  line  react applause
  pass
  line  react wow
  pass
  enabled  21  0
  line  react like
  pass
  gone  21
  line  react like
  pass
  pass
'@

# The menu is open already, by Teams' doing or because the last press left it open: the reaction is in the window and
# is pressed there, without the React button.
Session 'a-reaction-while-the-menu-is-open' @'
  procs  100
  window  501  100  Meeting with someone | Microsoft Teams
  element  13  501  button  reaction-menu-button  ec  React
  element  15  501  button  microphone-button  ei  Unmute mic
  element  17  501  button  hangup-button  ei  Leave
  element  21  501  button  like-button  eih  Like
  element  22  501  button  heart-button  eih  Love
  on  13  800  shown  x  21  22
  on  21  0  shown  0  21  22
  on  21  0  open  13  c
  pass
  shown  1  21  22
  open  13  x
  line  react like
  pass
  pass
  line  react love
  pass
  line  react like
  pass
  pass
'@

# Other things in the meeting window have the name of a reaction, as the "Like" on a message of the chat has. They are
# there before the menu shows, and are never pressed: not while the menu is awaited, not when the reaction is not in
# a menu that has its reactions by their ids, and not when the menu comes too late or not at all. Only in a window
# that never has such an id the name counts, at the last look, and only of what came after the menu was asked for.
Session 'things-named-like-a-reaction' @'
  procs  100
  window  501  100  Meeting with someone | Microsoft Teams
  element  13  501  button  reaction-menu-button  ec  React
  element  15  501  button  microphone-button  ei  Unmute mic
  element  17  501  button  hangup-button  ei  Leave
  element  31  501  button  -  ei  Like
  element  32  501  button  -  ei  Love
  element  33  501  menuitem  -  ei  Applause
  element  21  501  button  like-button  eih  Like
  element  22  501  button  heart-button  eih  Love
  on  13  800  shown  x  21  22
  on  21  0  shown  0  21  22
  on  21  0  open  13  c
  pass
  line  react like
  pass
  line  react applause
  pass
  pass
  pass
  pass
  gone  21  22
  line  react love
  pass
  pass
  pass
  pass
  element  34  501  button  -  eih  Love
  on  13  800  shown  x  34
  line  react love
  pass
  pass
'@

# The menu shows 2.6 seconds after it was asked for, which is after the last look: nothing is pressed, not the "Like"
# that was in the window all along either.
Session 'a-menu-that-comes-too-late' @'
  procs  100
  window  501  100  Meeting with someone | Microsoft Teams
  element  13  501  button  reaction-menu-button  ec  React
  element  15  501  button  microphone-button  ei  Unmute mic
  element  17  501  button  hangup-button  ei  Leave
  element  31  501  button  -  ei  Like
  element  21  501  button  like-button  eih  Like
  element  22  501  button  -  eih  Like
  on  13  2600  shown  x  21  22
  pass
  line  react like
  pass
  pass
'@

# The button for the hand that was found while the menu was open is gone when the menu is closed: the hand is looked
# for again, and pressed in the menu.
Session 'the-hand-that-was-found-is-gone' @'
  procs  100
  window  501  100  Meeting with someone | Microsoft Teams
  element  13  501  button  reaction-menu-button  ec  React
  element  15  501  button  microphone-button  ei  Unmute mic
  element  17  501  button  hangup-button  ei  Leave
  element  26  501  button  raisehands-button  eih  Raise
  element  126  501  button  raisehands-button  eih  Lower
  on  26  0  flip  26  Raise  Lower
  on  13  800  shown  1  126
  on  126  0  flip  126  Lower  Raise
  pass
  shown  1  26
  open  13  x
  line  hand
  pass
  pass
  gone  26
  open  13  c
  line  hand
  pass
  pass
'@

# The hand is in the reactions menu: "hand" opens the menu and presses it there. Here the menu closes after that.
Session 'the-hand-is-in-the-reactions-menu' @'
  procs  100
  window  501  100  Meeting with someone | Microsoft Teams
  element  11  501  button  chat-button  ec  Chat
  element  13  501  button  reaction-menu-button  ec  React
  element  14  501  button  video-button  ei  Turn camera on
  element  15  501  button  microphone-button  ei  Unmute mic
  element  16  501  button  share-button  ec  Share
  element  17  501  button  hangup-button  ei  Leave
  element  21  501  button  like-button  eih  Like
  element  26  501  button  raisehands-button  eih  Raise
  on  13  800  shown  x  21  26
  on  26  0  flip  26  Raise  Lower
  on  26  0  shown  0  21  26
  on  26  0  open  13  c
  pass
  line  hand
  pass
  pass
  line  hand
  pass
  pass
'@

Session 'a-hand-that-is-not-in-the-menu-either' @'
  procs  100
  window  501  100  Meeting with someone | Microsoft Teams
  element  13  501  button  reaction-menu-button  ec  React
  element  15  501  button  microphone-button  ei  Unmute mic
  element  17  501  button  hangup-button  ei  Leave
  element  21  501  button  like-button  eih  Like
  element  26  501  button  Raisehands-Button  eih  Raise
  on  13  800  shown  x  21  26
  pass
  line  hand
  pass
  pass
  enabled  13  0
  pass
  line  hand
  pass
  gone  13
  line  hand
  pass
  pass
'@

# While the screen is shared the hang-up button can only be opened and closed, and two more windows of Teams are there:
# an empty one, and a bar that has a share button of its own but no hang-up button, and so is no meeting.
Session 'sharing-the-screen' @'
  procs  100
  window  503  100  ''
  window  502  100  Sharing control bar | Microsoft Teams
  element  91  502  button  share-button  ec  Stop sharing
  window  501  100  Meeting with someone | Microsoft Teams
  element  11  501  button  chat-button  ec  Chat
  element  13  501  button  reaction-menu-button  ec  React
  element  14  501  button  video-button  ei  Turn camera on
  element  15  501  button  microphone-button  ei  Unmute mic
  element  16  501  button  share-button  ec  Stop sharing
  element  17  501  button  hangup-button  ec  Leave
  on  16  0  flip  16  Stop sharing  Share
  on  17  0  close  501
  pass
  pass
  line  share
  pass
  line  share
  pass
  line  leave
  pass
  line  share
  pass
  tick  30000
  line  share
  pass
  pass
'@

# ----- in these edge-native does better on purpose: its tests say how (NOT_AS_THE_SCRIPT in src/teams.rs) -----

# The window is gone: the script goes on with an empty title and no buttons until its next look at the windows.
Session 'the-meeting-window-closes' @'
  meeting
  lively
  pass
  pass
  close  501
  pass
  pass
  pass
  pass
  pass
'@

# The buttons are made anew (Teams draws its toolbar again): the script holds on to the ones that are gone.
Session 'the-buttons-are-made-anew' @'
  meeting
  lively
  pass
  pass
  gone  11  12  13  14  15  16  17
  element  111  501  button  chat-button  ec  Chat
  element  112  501  button  raisehands-button  ei  Raise
  element  113  501  button  reaction-menu-button  ec  React
  element  114  501  button  video-button  ei  Turn camera off (Ctrl+Shift+O)
  element  115  501  button  microphone-button  et  Unmute mic (Ctrl+Shift+M)
  element  116  501  button  share-button  ec  Share (Ctrl+Shift+E)
  element  117  501  button  hangup-button  ei  Leave (Ctrl+Shift+H)
  pass
  pass
  pass
  pass
  pass
  pass
  line  mute
  pass
  line  mute
  pass
  pass
'@

Session 'one-button-is-gone' @'
  meeting
  lively
  pass
  gone  14
  pass
  pass
  pass
  pass
  pass
  pass
  line  video
  pass
  pass
'@

# When the meeting window closes while another one is open.
Session 'one-of-two-meetings-closes' @'
  meeting
  lively
  window  502  100  Other call | Microsoft Teams
  element  81  502  button  hangup-button  ei  Leave
  element  82  502  button  microphone-button  ei  Unmute
  pass
  pass
  close  501
  pass
  pass
  pass
  pass
  pass
  pass
'@

# A state is compared with the last one said the way PowerShell compares texts: upper and lower case alike.
Session 'a-name-changes-only-the-case-of-its-letters' @'
  meeting
  lively
  pass
  name  15  MUTE MIC (CTRL+SHIFT+M)
  pass
  title  501  WEEKLY SYNC | Microsoft Teams
  pass
  name  15  Mute mic (Ctrl+Shift+M)
  pass
  name  15  Unmute mic (Ctrl+Shift+M)
  pass
'@

# And whole words by the rules of the PC's language, which take no notice of some characters.
Session 'words-with-letters-that-do-not-show' @'
  meeting
  lively
  pass
  line  \ufeffmute
  pass
  line  vi\u00addeo
  pass
  line  react li\u00adke
  pass
  line  REACT\u00ad LIKE\ufeff
  pass
  pass
'@

# A meeting as Teams was seen to have it: while the reactions menu or the share tray is open, the window has nothing
# but what is in those. The script says "not in a meeting" then, and searches the window again 30 seconds later.
Session 'the-buttons-leave-while-a-menu-is-open' @'
  procs  100
  window  501  100  Meeting with someone | Microsoft Teams
  element  11  501  button  chat-button  ec  Chat
  element  13  501  button  reaction-menu-button  ec  React
  element  18  501  button  callingButtons-showMoreBtn  ec  More
  element  14  501  button  video-button  ei  Turn camera on
  element  15  501  button  microphone-button  ei  Unmute mic
  element  16  501  button  share-button  ec  Share
  element  17  501  button  hangup-button  ei  Leave
  element  19  501  button  hangup-button-more-options  ec  More options
  element  21  501  button  like-button  eih  Like
  element  22  501  button  heart-button  eih  Love
  element  26  501  button  raisehands-button  eih  Raise
  element  31  501  button  -  eih  Screen
  on  13  800  shown  0  11  13  18  14  15  16  17  19
  on  13  800  shown  1  21  22  26
  on  21  0  shown  0  21  22  26
  on  21  0  open  13  c
  on  21  600  shown  1  11  13  18  14  15  16  17  19
  on  22  0  shown  0  21  22  26
  on  22  0  open  13  c
  on  22  600  shown  1  11  13  18  14  15  16  17  19
  on  26  0  flip  26  Raise  Lower
  on  26  0  shown  0  21  22  26
  on  26  0  open  13  c
  on  26  600  shown  1  11  13  18  14  15  16  17  19
  on  16  800  shown  0  11  13  18  14  15  16  17  19
  on  16  800  shown  1  31
  pass
  line  react love
  pass
  pass
  pass
  pass
  line  hand
  pass
  pass
  pass
  pass
  line  share
  pass
  pass
  pass
  line  mute
  pass
  shown  0  31
  shown  1  11  13  18  14  15  16  17  19
  open  16  c
  pass
  pass
  tick  30000
  pass
  line  mute
  pass
  pass
'@

$outPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
[IO.File]::WriteAllText($outPath, ($lines -join "`n") + "`n", (New-Object Text.UTF8Encoding $false))
"Wrote $($lines.Count) lines to $outPath"
