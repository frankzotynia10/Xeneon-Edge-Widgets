# Makes the test vectors for edge-native's mouse lock (src/mouselock.rs) from the script it replaces: the C# inside
# edge-dashboard/mouse-lock.ps1.
# Nothing of its logic is written out again here. The source is compiled as it is, except that every call to Windows
# goes to a stand-in of the same name, and that it says its lines to the harness (the text is changed in memory; the
# file is not). Each change must match the source exactly once, or the harness stops: a source that changed has to be
# looked at.
# Then the script's own Run() runs on made-up screens: it looks for the Edge, sets its hook and waits in its message
# loop, and the stand-in for GetMessage calls the hook with made-up mouse events, as Windows does. What the hook
# answers and where it puts the cursor is written down. The Rust tests play the same to edge-native and expect the same.
# Nothing here sets a hook or moves the mouse: none of those calls is left.
# Run it with Windows PowerShell 5.1 (powershell.exe), which is what the dashboard runs mouse-lock.ps1 with:
#   powershell.exe -NoProfile -ExecutionPolicy Bypass -File edge-native\tools\mouselock-golden.ps1
# It writes edge-native\testdata\mouselock-golden.txt. Run twice, it writes the same file.
param(
  [string]$Script = (Join-Path $PSScriptRoot '..\..\edge-dashboard\mouse-lock.ps1'),
  [string]$Out = (Join-Path $PSScriptRoot '..\testdata\mouselock-golden.txt')
)
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -ne 5) { throw 'Run this with Windows PowerShell 5.1 (powershell.exe): that is what the dashboard runs mouse-lock.ps1 with.' }
if (-not [Environment]::Is64BitProcess) { throw 'Run this with the 64-bit powershell.exe.' }

# ---------- changing the source (as in deck-golden.ps1) ----------

# Replaces `find` (plain text), which must be there exactly `times` times.
function Swap([string]$source, [string]$find, [string]$with, [int]$times = 1) {
  $count = ($source.Length - $source.Replace($find, '').Length) / $find.Length
  if ($count -ne $times) { throw "Expected $times of [$find] in the source, found $count. The source changed: look at this harness again." }
  $source.Replace($find, $with)
}

# Turns the DllImports of these functions into plain methods that call the stand-in of the same name.
function Use-Fakes([string]$source, [string[]]$names) {
  foreach ($name in $names) {
    $found = [regex]::Matches($source, '\[DllImport\("[\w.]+"[^\]]*\)\]\s*static extern (?<ret>[\w.\[\]]+) ' + $name + '\((?<params>[^;]*)\);')
    if ($found.Count -ne 1) { throw "Expected one DllImport of $name in the source, found $($found.Count)." }
    $m = $found[0]
    $passed = ($m.Groups['params'].Value -split ',' | ForEach-Object {
      $words = $_.Trim() -split '\s+'
      if ($words[0] -eq 'out' -or $words[0] -eq 'ref') { "$($words[0]) $($words[-1])" } else { $words[-1] }
    }) -join ', '
    $source = $source.Remove($m.Index, $m.Length).Insert($m.Index, "static $($m.Groups['ret'].Value) $name($($m.Groups['params'].Value)) { return Fake.$name($passed); }")
  }
  $source
}

$text = [IO.File]::ReadAllText($Script)
$found = [regex]::Match($text, "(?s)Add-Type -TypeDefinition @'\r?\n(.*?)\r?\n'@")
if (-not $found.Success) { throw "No C# source found in $Script" }
$source = $found.Groups[1].Value
$source = Use-Fakes $source @('SetWindowsHookEx', 'CallNextHookEx', 'GetMessage', 'SetTimer', 'SetCursorPos', 'GetCursorPos', 'EnumDisplayMonitors', 'GetMonitorInfo',
  'SetProcessDpiAwarenessContext', 'GetModuleHandle', 'MonitorFromPoint')
if ($source.Contains('DllImport')) { throw 'The source has a DllImport that this harness has no stand-in for.' }
$source = Swap $source 'Console.WriteLine(' 'Fake.Say(' 2
$source = Swap $source 'using System;' "using System;`nusing System.Collections.Generic;`nusing System.Globalization;`nusing System.Reflection;"

$inside = @'
  // ---------- the harness's made-up screens ----------
  static class Fake {
    class Screen { public int Id; public RECT Area; public bool Told; }
    static readonly List<Screen> Screens = new List<Screen>();   // in the order Windows lists them
    static POINT cursor;
    static Queue<string> todo;
    static List<string> did;
    static bool realPixels, timer;
    static HookProc hook;
    static POINT? sentTo;
    static IntPtr[] passedOn;
    static readonly IntPtr NEXT = new IntPtr(4711);   // what the made-up next hook answers

    static void Must(bool ok, string what) { if (!ok) throw new Exception("harness: " + what); }
    static int N(string s) { return int.Parse(s, CultureInfo.InvariantCulture); }
    static POINT P(string s) { string[] n = s.Split(','); POINT p; p.X = N(n[0]); p.Y = N(n[1]); return p; }
    static string S(POINT? p) { return p == null ? "-" : p.Value.X + "," + p.Value.Y; }
    static bool On(RECT r, POINT p) { return p.X >= r.L && p.X < r.R && p.Y >= r.T && p.Y < r.B; }
    static POINT Closest(RECT r, POINT p) { POINT q; q.X = Math.Max(r.L, Math.Min(r.R - 1, p.X)); q.Y = Math.Max(r.T, Math.Min(r.B - 1, p.Y)); return q; }
    static Screen Nearest(POINT p) {
      Screen best = null; long least = long.MaxValue;
      foreach (Screen s in Screens) { POINT q = Closest(s.Area, p); long dx = (long)p.X - q.X, dy = (long)p.Y - q.Y, d = dx * dx + dy * dy; if (d < least) { least = d; best = s; } }
      return best;
    }
    // Windows keeps the cursor on a screen: a point that is off every one becomes the closest that is on one.
    static void PutCursor(POINT p) { cursor = Closest(Nearest(p).Area, p); }

    // ---- what the script calls ----
    public static void Say(string line) { did.Add("out " + line); }
    public static bool SetProcessDpiAwarenessContext(IntPtr ctx) { Must(ctx.ToInt64() == -4, "another DPI awareness"); realPixels = true; return true; }
    public static bool EnumDisplayMonitors(IntPtr hdc, IntPtr clip, MonitorEnumProc fn, IntPtr data) {
      Must(realPixels, "screens listed before the process asked for real pixels");
      Must(hdc == IntPtr.Zero && clip == IntPtr.Zero, "only some of the screens were asked for");
      foreach (Screen s in Screens.ToArray()) { RECT r = s.Area; if (!fn(new IntPtr(s.Id), IntPtr.Zero, ref r, data)) break; }
      return true;
    }
    public static bool GetMonitorInfo(IntPtr h, ref MONITORINFOEX mi) {
      Must(mi.cbSize == 104, "a MONITORINFOEX of " + mi.cbSize + " bytes");
      Screen s = Screens.Find(delegate (Screen x) { return x.Id == h.ToInt64(); });
      if (s == null || !s.Told) return false;
      // The work area is another one than the screen's, so that taking that one shows.
      mi.rcMonitor = s.Area; mi.rcWork = s.Area; mi.rcWork.B -= 48; mi.dwFlags = s == Nearest(new POINT()) ? 1u : 0u;
      return true;
    }
    public static IntPtr MonitorFromPoint(POINT p, uint flags) {
      Screen on = Screens.Find(delegate (Screen x) { return On(x.Area, p); });
      if (on != null) return new IntPtr(on.Id);
      Must(flags <= 2, "MonitorFromPoint with flags " + flags);
      if (flags == 0) return IntPtr.Zero;
      Must(flags == 2, "no screen at 0,0");   // the main screen is the one there, in every layout
      return new IntPtr(Nearest(p).Id);
    }
    public static bool GetCursorPos(out POINT p) { Must(realPixels, "the cursor was read before the process asked for real pixels"); p = cursor; return true; }
    public static bool SetCursorPos(int x, int y) { Must(sentTo == null, "the cursor was moved twice"); POINT p; p.X = x; p.Y = y; sentTo = p; PutCursor(p); return true; }
    public static IntPtr GetModuleHandle(string name) { Must(name == null, "another module"); return new IntPtr(1); }
    public static IntPtr SetWindowsHookEx(int id, HookProc proc, IntPtr mod, uint thread) {
      Must(id == 14 && mod == new IntPtr(1) && thread == 0 && hook == null, "another hook");
      hook = proc; return new IntPtr(2);
    }
    public static UIntPtr SetTimer(IntPtr h, UIntPtr id, uint ms, IntPtr fn) { Must(h == IntPtr.Zero && ms == 5000 && fn == IntPtr.Zero, "another timer"); timer = true; return new UIntPtr(3); }
    public static IntPtr CallNextHookEx(IntPtr h, int n, IntPtr w, IntPtr l) { Must(h == IntPtr.Zero && passedOn == null, "passed on twice, or with a hook"); passedOn = new[] { new IntPtr(n), w, l }; return NEXT; }

    // Windows' part: does what is next on the list until there is a message for the script, and ends its loop when
    // the list is done.
    public static int GetMessage(out MSG m, IntPtr h, uint min, uint max) {
      Must(hook != null && timer && h == IntPtr.Zero && min == 0 && max == 0, "the message loop runs without the hook or the timer");
      m = new MSG();
      while (todo.Count > 0) {
        string line = todo.Dequeue(); string[] w = line.Split(' ');
        if (w[0] == "event") { Event(line, w); continue; }
        did.Add(line);
        if (w[0] == "check") { m.message = 0x113; return 1; }
        World(w);
      }
      return 0;
    }
    static void World(string[] w) {
      if (w[0] == "cursor") { cursor = P(w[1]); return; }
      Must(w[0] == "screens", "no such line: " + w[0]);
      Screens.Clear();
      for (int i = 1; i < w.Length; i++) {
        string[] f = w[i].Split('='), n = f[1].Split(',');
        Screen s = new Screen(); s.Told = !f[0].EndsWith("!"); s.Id = N(f[0].TrimEnd('!'));
        s.Area.L = N(n[0]); s.Area.T = N(n[1]); s.Area.R = N(n[2]); s.Area.B = N(n[3]); Screens.Add(s);
      }
      Must(Screens.Exists(delegate (Screen x) { return On(x.Area, new POINT()); }), "no screen at 0,0");
      PutCursor(cursor);
    }
    static void Event(string line, string[] w) {
      int code = N(w[1]); IntPtr message = new IntPtr(Convert.ToInt64(w[2], 16));
      MSLLHOOKSTRUCT s = new MSLLHOOKSTRUCT(); s.pt = P(w[3]); s.mouseData = 0xAAAAAAAA; s.flags = 1; s.time = 12345; s.dwExtraInfo = new UIntPtr(Convert.ToUInt64(w[4], 16));
      IntPtr at = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(MSLLHOOKSTRUCT)));
      try {
        Marshal.StructureToPtr(s, at, false);
        sentTo = null; passedOn = null;
        IntPtr answer = hook(code, message, at);
        bool pass = passedOn != null;
        Must(pass ? answer == NEXT && passedOn[0] == new IntPtr(code) && passedOn[1] == message && passedOn[2] == at : answer == new IntPtr(1), "an answer that is neither: " + answer);
        Must(!(pass && sentTo != null), "the cursor was moved for an event that is passed on");
        if (pass) PutCursor(s.pt);   // what Windows then does with it
        did.Add(line + " " + (pass ? "pass" : "drop") + " " + S(sentTo) + " " + S(haveOutside ? lastOutside : (POINT?)null) + " " + S(cursor));
      } finally { Marshal.FreeHGlobal(at); }
    }

    public static string[] Play(string[] before, int w, int h, string[] lines) {
      // The script as it is when it starts: every field of its own back to nothing.
      foreach (FieldInfo f in typeof(EdgeMouseLock).GetFields(BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic))
        if (!f.IsLiteral && !f.Name.Contains("<")) f.SetValue(null, f.FieldType.IsValueType ? Activator.CreateInstance(f.FieldType) : null);
      did = new List<string>(); todo = new Queue<string>(lines); hook = null; timer = false; realPixels = false;
      foreach (string line in before) { did.Add(line); World(line.Split(' ')); }
      did.Add("run " + w + " " + h);
      EdgeMouseLock.Run(w, h);
      return did.ToArray();
    }
  }
  public static class Ref { public static string[] Play(string[] before, int w, int h, string[] lines) { return Fake.Play(before, w, h, lines); } }
'@
$at = $source.LastIndexOf('}')   # inside the source's own class, where its private parts may be used
Add-Type -TypeDefinition $source.Insert($at, $inside + "`n")
$lock = [EdgeMouseLock+Ref]

# ---------- the file ----------

$lines = New-Object System.Collections.Generic.List[string]
function Say([string[]]$text) { foreach ($t in $text) { $lines.Add($t) } }
# The same generator as in audio-golden.ps1 and deck-golden.ps1.
$script:lcg = [uint32]0
function Next-Random { $script:lcg = [uint32](([uint64]$script:lcg * 1664525 + 1013904223) % 4294967296); $script:lcg }
function Below([int]$n) { [int](((Next-Random) -shr 8) % $n) }
function Between([int]$from, [int]$to) { $from + (Below ($to - $from + 1)) }

Say '# Test vectors for edge-native''s mouse lock, made by edge-native/tools/mouselock-golden.ps1 from the C# source inside'
Say '# edge-dashboard/mouse-lock.ps1. Do not edit: run the harness again. It explains how they are made.'
Say '#'
Say '# layout <name>             a new start of the script'
Say '# screens <number>=<left>,<top>,<right>,<bottom> ...   the screens, in the order Windows lists them. "!" after a'
Say '#                           number: Windows can''t tell that screen''s area'
Say '# cursor <x>,<y>            where the cursor is'
Say '# run <width> <height>      the script is started with that size'
Say '# check                     its 5 second timer: it looks at the screens again'
Say '# out <line>                what it then said'
Say '# event <code> <message> <x>,<y> <extra info> <pass|drop> <cursor> <last> <after>'
Say '#                           a call of the hook (message and extra info in hex), and the answer: passed on or dropped,'
Say '#                           where the cursor was put ("-" = nowhere), where the mouse last was off the Edge ("-" = not'
Say '#                           seen there), and where the cursor then is'

$mouse = '0', '0', '0', '0', '0', '1', 'ff515600', 'ff515800', '515700', 'fe5157ff', 'ff51570000000000', 'ffffffffffffffff'
$touch = 'ff515700', 'ff515780', 'ff5157ff', 'ff515701', '1ff515700', 'ffffffffff515780'
function Mouse-To([int]$x, [int]$y, [string]$extra = '0') { "event 0 200 $x,$y $extra" }
function Sides([string]$screen) { [int[]](($screen -split '=')[1] -split ',') }

# Mouse events for these screens: along every border and corner of every screen, with a tap now and then, and then
# any points on and around them. $edge: a screen that is tapped.
function Events([string[]]$screens, [string]$edge, [int]$any) {
  $e = Sides $edge
  function Tap { Mouse-To (Between $e[0] ($e[2] - 1)) (Between $e[1] ($e[3] - 1)) $touch[(Below $touch.Count)] }
  foreach ($screen in $screens) {
    $l, $t, $r, $b = Sides $screen
    $mx = $l + (($r - $l) -shr 1); $my = $t + (($b - $t) -shr 1)
    Mouse-To $mx $my
    foreach ($p in @(($l - 1), $my), @($l, $my), @(($r - 1), $my), @($r, $my), @($mx, ($t - 1)), @($mx, $t), @($mx, ($b - 1)), @($mx, $b)) { Mouse-To $p[0] $p[1] }
    Tap
    foreach ($p in @($l, $t), @(($l - 1), ($t - 1)), @(($r - 1), ($b - 1)), @($r, $b), @(($r - 1), $t), @($r, ($t - 1)), @($l, ($b - 1)), @(($l - 1), $b)) { Mouse-To $p[0] $p[1]; if ((Below 4) -eq 0) { Tap } }
  }
  $left = ($screens | ForEach-Object { (Sides $_)[0] } | Measure-Object -Minimum).Minimum; $top = ($screens | ForEach-Object { (Sides $_)[1] } | Measure-Object -Minimum).Minimum
  $right = ($screens | ForEach-Object { (Sides $_)[2] } | Measure-Object -Maximum).Maximum; $bottom = ($screens | ForEach-Object { (Sides $_)[3] } | Measure-Object -Maximum).Maximum
  for ($i = 0; $i -lt $any; $i++) {
    $x = Between ($left - 400) ($right + 400); $y = Between ($top - 400) ($bottom + 400)
    switch (Below 10) {
      0 { Tap }
      1 { Tap }
      2 { Mouse-To $x $y $touch[(Below $touch.Count)] }
      3 { "event $(('0', '0', '0', '0', '-1', '-2147483648')[(Below 6)]) $(('201', '202', '204', '20a', '200', '113')[(Below 6)]) $x,$y 0" }
      4 { Mouse-To (Between $e[0] ($e[2] - 1)) (Between $e[1] ($e[3] - 1)) $mouse[(Below $mouse.Count)] }
      default { Mouse-To $x $y $mouse[(Below $mouse.Count)] }
    }
  }
}

function Layout([string]$name, [string[]]$screens, [string]$cursor, [string]$edge, [int]$w = 2560, [int]$h = 720, [int]$any = 30, [string[]]$then = @()) {
  $events = @(Events $screens $edge $any) + @('check') + $then
  Say "layout $name"
  Say ($lock::Play([string[]]@("screens $($screens -join ' ')", "cursor $cursor"), $w, $h, [string[]]$events))
}

$script:lcg = [uint32]1871
$main = '1=0,0,2560,1440'
Layout 'right'             @($main, '2=2560,0,5120,720')       '1000,700' '2=2560,0,5120,720'
Layout 'right-lower'       @($main, '2=2560,400,5120,1120')    '1000,700' '2=2560,400,5120,1120'
Layout 'right-sticks-out'  @($main, '2=2560,1000,5120,1720')   '1000,700' '2=2560,1000,5120,1720'
Layout 'left'              @('2=-2560,0,0,720', $main)         '1000,700' '2=-2560,0,0,720'
Layout 'left-higher'       @('2=-2560,-300,0,420', $main)      '0,0'      '2=-2560,-300,0,420'
Layout 'below'             @($main, '2=0,1440,2560,2160')      '2559,1439' '2=0,1440,2560,2160'
Layout 'below-shifted'     @('1=0,0,1920,1080', '2=-320,1080,2240,1800') '1000,700' '2=-320,1080,2240,1800'
Layout 'above'             @($main, '2=0,-720,2560,0')         '1000,700' '2=0,-720,2560,0'
Layout 'above-shifted'     @('2=500,-720,3060,0', $main)       '1000,700' '2=500,-720,3060,0'
Layout 'corner-to-corner'  @($main, '2=2560,1440,5120,2160')   '1000,700' '2=2560,1440,5120,2160'
Layout 'between-two'       @($main, '2=2560,300,5120,1020', '3=5120,0,7040,1080') '6000,500' '2=2560,300,5120,1020'
Layout 'below-two'         @('3=-1920,0,0,1080', $main, '2=-1280,1440,1280,2160') '-500,500' '2=-1280,1440,1280,2160'
Layout 'above-two-gap'     @($main, '3=2560,200,5120,1640', '2=1280,-720,3840,0') '1000,700' '2=1280,-720,3840,0'
Layout 'main-screen'       @('1=0,0,2560,720', '2=0,-1440,2560,0') '100,-700' '1=0,0,2560,720'
Layout 'main-screen-start-on-it' @('1=0,0,2560,720', '2=2560,0,4480,1080') '100,300' '1=0,0,2560,720'
Layout 'only-screen'       @('1=0,0,2560,720')                 '100,300'  '1=0,0,2560,720'
Layout 'start-on-it'       @($main, '2=2560,0,5120,720')       '3000,300' '2=2560,0,5120,720'
Layout 'start-on-it-uneven-main' @('1=-2560,0,0,720', '5=0,0,1367,767') '-5,5' '1=-2560,0,0,720'
Layout 'two-of-them'       @('2=2560,0,5120,720', $main, '3=-2560,0,0,720') '1000,700' '3=-2560,0,0,720'
Layout 'two-of-them-other-order' @('3=-2560,0,0,720', '2=2560,0,5120,720', $main) '1000,700' '2=2560,0,5120,720'
Layout 'none'              @($main, '2=2560,0,4480,1080')      '1000,700' '2=2560,0,4480,1080' -any 15
Layout 'on-its-side'       @($main, '2=2560,0,3280,2560')      '1000,700' '2=2560,0,3280,2560' -any 15
Layout 'almost'            @($main, '2=2560,0,5119,720', '3=-2560,0,0,721') '1000,700' '2=2560,0,5119,720' -any 15
Layout 'another-size'      @('1=0,0,1920,1080', '2=1920,0,3840,480') '100,100' '2=1920,0,3840,480' 1920 480
Layout 'small-only-screen' @('1=0,0,1024,768')                 '500,500'  '1=0,0,1024,768' 1024 768

# Screens whose area Windows can't tell: the one the cursor is on, the main one, and the Edge itself.
Layout 'main-not-told'     @('1!=0,0,2560,1440', '2=2560,0,5120,720') '1000,700' '2=2560,0,5120,720'
Layout 'main-not-told-start-on-it' @('1!=0,0,2560,1440', '2=2560,0,5120,720') '4000,100' '2=2560,0,5120,720' -any 10
Layout 'edge-not-told'     @($main, '2!=2560,0,5120,720')      '1000,700' '2=2560,0,5120,720' -any 10
Layout 'the-other-of-two-not-told' @($main, '2=2560,0,5120,720', '3!=-2560,0,0,720') '1000,700' '2=2560,0,5120,720'

# The screens change while it runs. Until the next look it goes by what it knew.
$right = '2=2560,0,5120,720'; $left = '2=-2560,0,0,720'
$probe = @((Mouse-To 3000 300), (Mouse-To 1500 900), (Mouse-To 2560 1000), (Mouse-To -40 300), (Mouse-To -3000 300), (Mouse-To 4000 800 'ff515780'), (Mouse-To 4001 801), (Mouse-To 1501 901), (Mouse-To -900 300 'ff515780'), (Mouse-To -901 301))
$changes = foreach ($screens in @($main), @($main, $left), @($main, $right), @($main, '9=2560,0,5120,720'), @($main, '9=2560,100,5120,820'), @('1=0,0,1920,1080', '9=1920,0,4480,720'), @($main, '9!=2560,0,5120,720'), @('5=0,0,2560,720'), @($main, $right)) {
  "screens $($screens -join ' ')"; $probe; 'check'; $probe; 'check'
}
Layout 'changes'           @($main, $right) '1000,700' $right -any 5 -then $changes
Layout 'plugged-in-later'  @($main) '1000,700' $right -any 5 -then (@("screens $main $right", 'cursor 3000,300', 'check') + $probe)
Layout 'plugged-in-under-the-cursor' @('1=0,0,2560,1440') '100,100' $main -any 0 -then (@('check', 'screens 1=0,0,2560,720 3=0,720,2560,2160', 'check') + $probe)

$outPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
[IO.File]::WriteAllText($outPath, ($lines -join "`n") + "`n", (New-Object Text.UTF8Encoding $false))
"Wrote $($lines.Count) lines to $outPath"
