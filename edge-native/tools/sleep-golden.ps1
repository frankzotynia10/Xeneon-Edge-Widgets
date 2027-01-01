# Makes the test vectors for edge-native's sleep cover (src/sleep.rs and src/picture.rs) from the script it replaces: the
# C# inside edge-helper/sleep.ps1.
# Nothing of its logic is written out again here. The source is compiled as it is, inside a namespace where the names of
# what would touch the PC (Form, Screen, Console, Application, DateTime, Random and so on) are the harness's own
# stand-ins; only the two calls to user32.dll for the hotkey, its timer and its four text calls are changed to go to one.
# (The text is changed in memory; the file is not.) Each change must match the source exactly, or the harness stops: a
# source that changed has to be looked at.
# The parts:
#   settings  what the script reads from made-up sleep.json files
#   hotkey    which key it takes for which text
#   clock     what the clock reads, and where its two lines go for made-up text sizes
#   picture   the pixels it makes of small made-up wallpapers, without the clock (fonts are not the same on every PC)
#   session   all of it: lines, hotkeys, taps and screens that change, and what it then says and does with its window
# The Rust tests give the same to edge-native and expect the same.
# No window is made, no key is taken, and nothing of this PC is read.
# Run it with Windows PowerShell 5.1 (powershell.exe), which is what the helper runs sleep.ps1 with:
#   powershell.exe -NoProfile -ExecutionPolicy Bypass -File edge-native\tools\sleep-golden.ps1
# It writes edge-native\testdata\sleep-golden.txt. Run twice, it writes the same file.
# With -Frames <folder> it writes whole frames there instead, clock and all, and with -Languages <folder> the clock's texts
# in every language that Windows has. Two Rust tests call it that way and compare:
#   cargo test --release -- --ignored sleep_live
param(
  [string]$Script = (Join-Path $PSScriptRoot '..\..\edge-helper\sleep.ps1'),
  [string]$Out = (Join-Path $PSScriptRoot '..\testdata\sleep-golden.txt'),
  [string]$Frames,
  [string]$Languages
)
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -ne 5) { throw 'Run this with Windows PowerShell 5.1 (powershell.exe): that is what the helper runs sleep.ps1 with.' }
if (-not [Environment]::Is64BitProcess) { throw 'Run this with the 64-bit powershell.exe.' }
Add-Type -AssemblyName System.Windows.Forms, System.Drawing

# ---------- changing the source (as in deck-golden.ps1) ----------

# Replaces `find` (plain text), which must be there exactly `times` times.
function Swap([string]$source, [string]$find, [string]$with, [int]$times = 1) {
  $count = ($source.Length - $source.Replace($find, '').Length) / $find.Length
  if ($count -ne $times) { throw "Expected $times of [$find] in the source, found $count. The source changed: look at this harness again." }
  $source.Replace($find, $with)
}

$text = [IO.File]::ReadAllText($Script)
$found = [regex]::Match($text, "(?s)Add-Type -ReferencedAssemblies System\.Windows\.Forms, System\.Drawing -TypeDefinition @'\r?\n(.*?)\r?\n'@")
if (-not $found.Success) { throw "No C# source found in $Script" }
$source = $found.Groups[1].Value
$source = Swap $source '[DllImport("user32.dll")] static extern bool RegisterHotKey(IntPtr h, int id, uint mods, uint vk);' 'static bool RegisterHotKey(IntPtr h, int id, uint mods, uint vk) { return Fake.RegisterHotKey(h, id, mods, vk); }'
$source = Swap $source '[DllImport("user32.dll")] static extern bool UnregisterHotKey(IntPtr h, int id);' 'static bool UnregisterHotKey(IntPtr h, int id) { return Fake.UnregisterHotKey(h, id); }'
$source = Swap $source '[DllImport("user32.dll")] static extern bool SetProcessDPIAware();' 'static bool SetProcessDPIAware() { return true; }'
if ($source.Contains('DllImport')) { throw 'The source has a DllImport that this harness has no stand-in for.' }
$source = Swap $source 'System.Windows.Forms.Timer' 'Timer' 2
$source = Swap $source 'g.MeasureString(' 'Fake.Measure(g, ' 2
$source = Swap $source 'g.DrawString(' 'Fake.Draw(g, ' 2

# Inside the source's own class, where its private parts may be used.
$inside = @'
    public static class Ref {
      public static void At(System.DateTime now) { DateTime.Now = now; }
      public static string Said() { var s = string.Join("\n", Fake.Did.ToArray()); Fake.Did.Clear(); return s; }
      public static Settings Load(string path) { Fake.Did.Clear(); return LoadSettings(path); }
      // The script's window is made with this text for the hotkey: what it says and takes, or "throws".
      public static string Hotkey(string text) {
        Fake.Reset(); var c = new Cover(); c.S.Hotkey = text;
        try { var window = c.Handle; } catch (Exception) { Fake.Did.Add("throws"); }
        return Said();
      }
      static Cover Ready(Settings s, int w, int h, int dx, int dy) {
        Fake.Reset(); s.ScreenWidth = w; s.ScreenHeight = h;
        Screen.AllScreens = new[] { new Screen { Bounds = new Rectangle(0, 0, w, h) } };
        var c = new Cover(); c.S = s; c.Bounds = new Rectangle(0, 0, w, h); c.BuildArt(); c.clockPos = new Point(dx, dy); return c;
      }
      static byte[] Pixels(Bitmap b) {
        var d = b.LockBits(new Rectangle(0, 0, b.Width, b.Height), System.Drawing.Imaging.ImageLockMode.ReadOnly, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
        try { var p = new byte[b.Width * b.Height * 4]; Marshal.Copy(d.Scan0, p, 0, p.Length); return p; } finally { b.UnlockBits(d); }
      }
      // The dimmed wallpaper itself, blue, green and red of each pixel. It has to be opaque.
      public static byte[] Art(Settings s, int w, int h) {
        var p = Pixels(Ready(s, w, h, 0, 0).art); var three = new byte[w * h * 3];
        for (int i = 0; i < w * h; i++) { Fake.Must(p[i * 4 + 3] == 255, "a pixel that can be seen through"); Array.Copy(p, i * 4, three, i * 3, 3); }
        return three;
      }
      // A whole frame, drawn through the same kind of buffer as a double buffered form's.
      public static byte[] Frame(Settings s, int w, int h, int dx, int dy) {
        var c = Ready(s, w, h, dx, dy); var all = new Rectangle(0, 0, w, h);
        using (var b = new Bitmap(w, h, System.Drawing.Imaging.PixelFormat.Format32bppRgb)) {
          // A picture's HDC leaves out what has this very colour: GDI+ takes it for not drawn. A screen's doesn't.
          using (var g = Graphics.FromImage(b)) g.Clear(Color.FromArgb(13, 11, 12));
          using (var g = Graphics.FromImage(b)) using (var buffer = BufferedGraphicsManager.Current.Allocate(g, all)) {
            buffer.Graphics.Clear(c.BackColor); c.OnPaint(new PaintEventArgs(buffer.Graphics, all)); buffer.Render(g);
          }
          c.art.Dispose(); var p = Pixels(b); for (int i = 3; i < p.Length; i += 4) p[i] = 0; return p;
        }
      }
      // The clock with text sizes that are made up.
      public static string Clock(int w, int h, SizeF one, SizeF two, int dx, int dy) {
        var c = Ready(new Settings(), w, h, dx, dy); Fake.Did.Clear(); Fake.Sizes = new System.Collections.Generic.Queue<SizeF>(new[] { one, two });
        using (var b = new Bitmap(1, 1)) using (var g = Graphics.FromImage(b)) c.OnPaint(new PaintEventArgs(g, new Rectangle(0, 0, 1, 1)));
        Fake.Sizes = null; return Said();
      }
      public static string[] Nudge() { Fake.Reset(); var c = new Cover(); Fake.Did.Clear(); Random.Say = true; c.MoveClock(); Random.Say = false; return Fake.Did.ToArray(); }
      public static string[] Play(string path, string[] steps) { Fake.Reset(); Fake.Todo = new System.Collections.Generic.Queue<string>(steps); Fake.Config = path; Fake.World(); Run(path); return Fake.Did.ToArray(); }
    }
'@

# In the source's namespace: these go before the real ones of the same names.
$standIns = @'
  // ---------- the harness's stand-ins ----------
  static class Fake {
    public static System.Collections.Generic.List<string> Did = new System.Collections.Generic.List<string>();
    public static System.Collections.Generic.Queue<string> Todo;
    public static System.Collections.Generic.Queue<SizeF> Sizes;
    public static string Config; public static bool Taken, Over; public static Form Window;
    public static void Must(bool ok, string what) { if (!ok) throw new Exception("harness: " + what); }
    public static void Reset() { Did.Clear(); Todo = null; Sizes = null; Taken = Over = false; Window = null; Screen.AllScreens = new Screen[0]; Microsoft.Win32.SystemEvents.Forget(); }
    public static string At(Rectangle r) { return r.X + "," + r.Y + "," + r.Right + "," + r.Bottom; }
    public static bool RegisterHotKey(IntPtr h, int id, uint mods, uint vk) { Must(h == new IntPtr(1), "a hotkey for another window"); Did.Add("take " + mods + " " + vk); return !Taken; }
    public static bool UnregisterHotKey(IntPtr h, int id) { Must(h == new IntPtr(1), "a hotkey of another window"); Did.Add("drop"); return true; }
    public static SizeF Measure(Graphics g, string s, Font f, PointF at, StringFormat format) { return Sizes == null ? g.MeasureString(s, f, at, format) : Sizes.Dequeue(); }
    public static void Draw(Graphics g, string s, Font f, Brush b, float x, float y, StringFormat format) {
      if (Sizes == null) { g.DrawString(s, f, b, x, y, format); return; }
      Must(g.TextRenderingHint == System.Drawing.Text.TextRenderingHint.AntiAliasGridFit && f.Unit == GraphicsUnit.Pixel && f.Style == FontStyle.Regular, "another way of drawing text");
      Did.Add(string.Join("\t", new[] { s, f.OriginalFontName, f.Size.ToString("R"), ((SolidBrush)b).Color.ToArgb().ToString("x8"), x.ToString("R"), y.ToString("R") }));
    }
    // What happens on the PC until the next line from the helper comes: null when there is none any more.
    public static string World() {
      while (Todo.Count > 0 && !Over) {
        string step = Todo.Dequeue(); Did.Add(step); string[] w = step.Split('\t');
        switch (w[0]) {
          case "config": if (w.Length == 1) System.IO.File.Delete(Config); else System.IO.File.WriteAllText(Config, w[1]); break;
          case "screens":
            var all = new System.Collections.Generic.List<Screen>();
            for (int i = 1; i < w.Length; i++) { var n = Array.ConvertAll(w[i].Split(','), int.Parse); all.Add(new Screen { Bounds = Rectangle.FromLTRB(n[0], n[1], n[2], n[3]) }); }
            Screen.AllScreens = all.ToArray(); break;
          case "taken": Taken = w[1] == "yes"; break;
          case "start": return null;
          case "line": return w[1];
          case "hotkey": Window.Press(); break;
          case "mouse": Window.Mouse((MouseButtons)Enum.Parse(typeof(MouseButtons), w[1])); break;
          case "key": Window.Key((Keys)int.Parse(w[1])); break;
          case "display": Microsoft.Win32.SystemEvents.Changed(); break;
          default: throw new Exception("harness: no such step: " + step);
        }
      }
      return null;
    }
  }
  public class Form {
    public FormBorderStyle FormBorderStyle; public FormStartPosition StartPosition; public Color BackColor;
    public bool ShowInTaskbar, TopMost, DoubleBuffered, KeyPreview;
    public event MouseEventHandler MouseDown; public event KeyEventHandler KeyDown;
    bool made; Rectangle bounds;
    public Form() { Fake.Window = this; }
    public bool IsHandleCreated { get { return made; } }
    public IntPtr Handle { get { if (!made) { made = true; OnHandleCreated(EventArgs.Empty); } return new IntPtr(1); } }
    public Rectangle Bounds { get { return bounds; } set { bounds = value; Fake.Did.Add("at " + Fake.At(value)); } }
    public Size ClientSize { get { return bounds.Size; } }
    public void Show() { Fake.Must(TopMost && ShowWithoutActivation && (CreateParams.ExStyle & 0x80) != 0 && !ShowInTaskbar, "a window of another kind"); Fake.Did.Add("show"); }
    public void Hide() { Fake.Did.Add("hide"); }
    public void Invalidate() { }
    public void BeginInvoke(Delegate what) { try { what.DynamicInvoke(); } catch (Exception) { Fake.Did.Add("throws"); } }
    protected virtual void OnHandleCreated(EventArgs e) { }
    protected virtual void OnPaint(PaintEventArgs e) { }
    protected virtual void WndProc(ref Message m) { throw new Exception("harness: a message that is not the hotkey's"); }
    protected virtual CreateParams CreateParams { get { return new CreateParams(); } }
    protected virtual bool ShowWithoutActivation { get { return false; } }
    public void Press() { var m = Message.Create(Handle, 0x0312, new IntPtr(0xED6E), IntPtr.Zero); WndProc(ref m); }
    public void Mouse(MouseButtons b) { MouseDown(this, new MouseEventArgs(b, 1, 5, 5, 0)); }
    public void Key(Keys k) { KeyDown(this, new KeyEventArgs(k)); }
  }
  public class Screen { public Rectangle Bounds; public static Screen[] AllScreens = new Screen[0]; }
  class Timer { public int Interval; public event EventHandler Tick { add { } remove { } } public void Start() { } public void Stop() { } }
  static class DateTime { public static System.DateTime Now = new System.DateTime(2026, 3, 14, 15, 9, 26); }
  // No desktop wallpaper: that would be this PC's.
  static class Environment { public enum SpecialFolder { ApplicationData } public static string GetFolderPath(SpecialFolder folder) { return @"?:\"; } }
  class Random { public static bool Say; public int Next(int from, int to) { if (Say) Fake.Did.Add(from + " " + to); return 0; } }
  static class Application { public static void EnableVisualStyles() { } public static void Run() { Thread.Body(); } public static void Exit() { Fake.Over = true; } }
  class Thread { public static Action Body; public bool IsBackground; public Thread(Action body) { Body = body; } public void Start() { } }
  class StreamReader { public StreamReader(object stream, Encoding encoding) { } public string ReadLine() { return Fake.World(); } }
  static class Console {
    public static object OpenStandardInput() { return null; }
    public static class Out { public static void WriteLine(string s) { Fake.Did.Add("out " + s); } public static void Flush() { } }
  }
  namespace Microsoft.Win32 {
    static class SystemEvents {
      public static event EventHandler DisplaySettingsChanged;
      public static void Changed() { DisplaySettingsChanged(null, EventArgs.Empty); }
      public static void Forget() { DisplaySettingsChanged = null; }
    }
    static class Registry {
      public class Key : IDisposable { public object GetValue(string name) { return null; } public Key OpenSubKey(string name) { return this; } public void Dispose() { } }
      public static readonly Key CurrentUser = new Key();
    }
  }
'@
$end = [regex]::Match($source, '\}\s*\}\s*$')   # of the class, and of the namespace
if (-not $end.Success) { throw 'The source ends in another way.' }
$source = $source.Substring(0, $end.Index) + $inside + "`n  }`n" + $standIns + "`n}`n"
Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing -TypeDefinition $source
$cover = [EdgeSleep.Cover+Ref]
$invariant = [Globalization.CultureInfo]::InvariantCulture
[Threading.Thread]::CurrentThread.CurrentCulture = New-Object Globalization.CultureInfo 'en-US', $false

# ---------- made-up wallpapers ----------

# The same generator as in audio-golden.ps1 and deck-golden.ps1.
$lcg = [uint32]0
function Next-Random { $script:lcg = [uint32](([uint64]$script:lcg * 1664525 + 1013904223) % 4294967296); $script:lcg }
function Below([int]$n) { [int](((Next-Random) -shr 8) % $n) }

# Stripes, blocks and noise. $see: some of it can be seen through.
function New-Picture([int]$w, [int]$h, [switch]$See) {
  $b = New-Object Drawing.Bitmap $w, $h, ([Drawing.Imaging.PixelFormat]$(if ($See) { 'Format32bppArgb' } else { 'Format24bppRgb' }))
  for ($y = 0; $y -lt $h; $y++) { for ($x = 0; $x -lt $w; $x++) {
    $a = if ($See) { (255, 255, 128, 0)[($x + $y) % 4] } else { 255 }
    $c = if (($x -shr 2) % 2 -eq 0) { 250, ($y * 255 / $h), 40 } else { (Below 256), 60, ($x * 255 / $w) }
    $b.SetPixel($x, $y, [Drawing.Color]::FromArgb($a, [int]$c[0], [int]$c[1], [int]$c[2]))
  } }
  , $b
}
function Save-Picture([Drawing.Bitmap]$picture, [string]$format) { $s = New-Object IO.MemoryStream; $picture.Save($s, [Drawing.Imaging.ImageFormat]::$format); $picture.Dispose(); , $s.ToArray() }

function New-Settings([string]$wallpaper, [double]$dim = 0.88, [bool]$clock = $false) { $s = New-Object EdgeSleep.Settings; $s.Wallpaper = $wallpaper; $s.Dim = $dim; $s.Clock = $clock; $s }

# ---------- whole frames, for the tests that compare on this PC ----------

if ($Frames) {
  $dir = (Resolve-Path $Frames).Path
  $cases = New-Object Collections.Generic.List[string]
  # A large photo-like picture, and one of every kind that GDI+ reads.
  $lcg = [uint32]7
  $large = New-Object Drawing.Bitmap 3840, 2160, ([Drawing.Imaging.PixelFormat]::Format24bppRgb)
  $g = [Drawing.Graphics]::FromImage($large)
  $g.FillRectangle((New-Object Drawing.Drawing2D.LinearGradientBrush (New-Object Drawing.Rectangle 0, 0, 3840, 2160), ([Drawing.Color]::Orange), ([Drawing.Color]::Navy), 33), 0, 0, 3840, 2160)
  for ($i = 0; $i -lt 1500; $i++) { $g.FillEllipse((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb((Below 255), (Below 256), (Below 256), (Below 256)))), (Below 3840), (Below 2160), (5 + (Below 300)), (5 + (Below 300))) }
  $g.Dispose()
  [IO.File]::WriteAllBytes("$dir\large.jpg", (Save-Picture $large 'Jpeg'))
  foreach ($kind in @('tall.png', 60, 180, 'Png'), @('wide.bmp', 180, 20, 'Bmp'), @('small.gif', 64, 48, 'Gif'), @('photo.tif', 120, 90, 'Tiff'), @('one.png', 1, 1, 'Png')) {
    [IO.File]::WriteAllBytes("$dir\$($kind[0])", (Save-Picture (New-Picture $kind[1] $kind[2]) $kind[3]))
  }
  [IO.File]::WriteAllBytes("$dir\exact.png", (Save-Picture (New-Object Drawing.Bitmap (New-Picture 64 48), 1024, 768) 'Png'))
  [IO.File]::WriteAllBytes("$dir\glass.png", (Save-Picture (New-Picture 80 50 -See) 'Png'))
  $icon = [Drawing.SystemIcons]::Shield; $s = [IO.File]::Create("$dir\shield.ico"); $icon.Save($s); $s.Dispose()
  $b = New-Object Drawing.Bitmap 1, 1; $g = [Drawing.Graphics]::FromImage($b); $hdc = $g.GetHdc()
  $emf = New-Object Drawing.Imaging.Metafile "$dir\drawing.emf", $hdc; $g.ReleaseHdc($hdc); $on = [Drawing.Graphics]::FromImage($emf)
  $on.FillRectangle([Drawing.Brushes]::SeaGreen, 0, 0, 400, 300); $on.FillEllipse([Drawing.Brushes]::Gold, 50, 20, 300, 260); $on.Dispose(); $emf.Dispose(); $g.Dispose(); $b.Dispose()
  [IO.File]::WriteAllText("$dir\broken.jpg", 'this is no picture')
  $whole = [IO.File]::ReadAllBytes("$dir\large.jpg"); [IO.File]::WriteAllBytes("$dir\half.jpg", $whole[0..[int]($whole.Length / 2)])

  function Add-Frame([string]$wallpaper, [int]$w, [int]$h, [double]$dim, [string]$when, [int]$dx, [int]$dy, [bool]$clock = $true) {
    $path = if ($wallpaper) { "$dir\$wallpaper" } else { "$dir\none" }
    $cover::At([DateTime]::ParseExact($when, 'yyyy-MM-dd HH:mm', $invariant))
    $file = "$($cases.Count).raw"
    $pixels = $cover::Frame((New-Settings $path $dim $clock), $w, $h, $dx, $dy)
    $said = $cover::Said() -split "`n" | Where-Object { $_ -like 'out *' }
    [IO.File]::WriteAllBytes("$dir\$file", $pixels)
    $cases.Add((@($file, $path, $w, $h, $dim.ToString('R', $invariant), $when, $dx, $dy, $clock, $(if ($said) { $said } else { '-' })) -join "`t"))
  }
  foreach ($size in @(2560, 720), @(1024, 768)) {
    $w, $h = $size
    Add-Frame 'large.jpg' $w $h 0.88 '2026-03-14 15:09' 0 0
    Add-Frame 'large.jpg' $w $h 0.5 '2026-12-30 00:05' -30 16
    Add-Frame 'large.jpg' $w $h 0 '2026-09-02 12:34' 30 -16
    Add-Frame 'large.jpg' $w $h 0.3 '2026-09-02 12:34' 0 0 $false
    Add-Frame 'half.jpg' $w $h 0.2 '2026-09-02 12:34' 1 1
    Add-Frame '' $w $h 0.88 '2027-01-01 10:00' 7 -3
    Add-Frame '' $w $h 0 '2027-01-01 23:59' -11 5
    Add-Frame 'broken.jpg' $w $h 0.1 '2026-05-17 07:01' 2 3
    foreach ($kind in 'tall.png', 'wide.bmp', 'small.gif', 'photo.tif', 'one.png', 'exact.png', 'glass.png', 'shield.ico', 'drawing.emf') { Add-Frame $kind $w $h 0.1 '2026-11-25 21:48' 13 -8 }
  }
  Add-Frame 'large.jpg' 1999 451 0.25 '2026-07-04 11:11' -17 9
  Add-Frame 'photo.tif' 33 17 0.25 '2026-07-04 11:11' -17 9
  [IO.File]::WriteAllLines("$dir\frames.txt", $cases)

  "Wrote $($cases.Count) frames to $dir"
  return
}

# ---------- the clock in every language, as .NET has it on this PC ----------

if ($Languages) {
  $texts = New-Object Collections.Generic.List[string]
  foreach ($culture in [Globalization.CultureInfo]::GetCultures('SpecificCultures')) {
    for ($month = 1; $month -le 12; $month++) {
      $when = New-Object DateTime 2026, $month, (1 + $month * 2), ($month * 2 - 1), ($month * 4), 0
      $texts.Add((@($culture.Name, $when.ToString('yyyy-MM-dd HH:mm', $invariant), $when.ToString('h:mm', $culture), $when.ToString('dddd, MMM d', $culture)) -join "`t"))
    }
  }
  [IO.File]::WriteAllLines((Join-Path (Resolve-Path $Languages).Path 'languages.txt'), $texts)
  "Wrote $($texts.Count) texts to $Languages"
  return
}

# ---------- the file ----------

$lines = New-Object System.Collections.Generic.List[string]
function Say([object[]]$parts) { $lines.Add($parts -join "`t") }
# A text as one field: \ before a \, a line break or a tab, and the rest that is not plain ASCII as \u and four digits.
function Field([string]$text) { ($text.ToCharArray() | ForEach-Object { $n = [int]$_; if ($n -eq 92) { '\\' } elseif ($n -lt 32 -or $n -gt 126) { '\u{0:x4}' -f $n } else { $_ } }) -join '' }
function Hex([byte[]]$bytes) { [BitConverter]::ToString($bytes).Replace('-', '').ToLowerInvariant() }

Say '# Test vectors for edge-native''s sleep cover, made by edge-native/tools/sleep-golden.ps1 from the C# source inside'
Say '# edge-helper/sleep.ps1. Do not edit: run the harness again. It explains how they are made.'
Say '# The parts of a line are separated by tabs. A text has \\ for a \ and \u.... for what is not plain ASCII.'
Say '#'
Say '# settings <how the file is written> <its text> <hotkey> <wallpaper> <dim> <clock> <tapToWake> <width> <height> <what it says or ->'
Say '# hotkey <text> <modifiers and key it takes, "-" for none, "throws" when the script ends on it> <what it says or ->'
Say '# time <date and time> <what the clock reads> <the line below it>'
Say '# font <name> <size> <colour>        of the first line, and of the second'
Say '# gradient <from> <to> <angle>     what stands in for a wallpaper, as it is written in the source'
Say '# clock <w> <h> <width and height of the first line> <of the second> <offset> <where the first goes> <where the second goes>'
Say '# nudge <from> <to, not included>    the offset to the side, and then up or down'
Say '# wallpaper <name> <the file, in hex>'
Say '# dim <dim> <what is left of white>'
Say '# picture <wallpaper> <w> <h> <dim> <what it says or -> <blue, green and red of every pixel, in hex>'
Say '# session <name>, and then what happens (config, screens, taken, start, line, hotkey, mouse, key, display), each followed by'
Say '#   what the script then does: out <line>, drop and take <modifiers> <key> (the hotkey), at <l,t,r,b>, show, hide'

$temp = Join-Path ([IO.Path]::GetTempPath()) "sleep-golden-$PID"
[void](New-Item -ItemType Directory $temp)
try {
  $config = Join-Path $temp 'sleep.json'

  # ---- settings ----
  function Settings([string]$json, [string]$encoding = 'utf-8') {
    $how = @{ 'utf-8' = (New-Object Text.UTF8Encoding $false); 'utf-8-bom' = (New-Object Text.UTF8Encoding $true); 'utf-16le' = [Text.Encoding]::Unicode; 'utf-16be' = [Text.Encoding]::BigEndianUnicode }[$encoding]
    [IO.File]::WriteAllText($config, $json, $how)
    $s = $cover::Load($config); $said = $cover::Said()
    Say @('settings', $encoding, (Field $json), (Field $s.Hotkey), (Field $s.Wallpaper), $s.Dim.ToString('R', $invariant), $s.Clock, $s.TapToWake, $s.ScreenWidth, $s.ScreenHeight, $(if ($said) { Field ($said -replace '^out ', '') } else { '-' }))
  }
  $usual = "{`r`n  `"hotkey`": `"ctrl+alt+shift+f10`",`r`n  `"wallpaper`": `"C:\\Pictures\\night sky.jpg`",`r`n  `"dim`": 0.75,`r`n  `"clock`": false,`r`n  `"tapToWake`": false,`r`n  `"screenWidth`": 1920,`r`n  `"screenHeight`": 480`r`n}`r`n"
  foreach ($encoding in 'utf-8', 'utf-8-bom', 'utf-16le', 'utf-16be') { Settings $usual $encoding; Settings "{ `"wallpaper`": `"C:\\B$([char]0xFC)cher\\$([char]0x6587).png`", `"dim`": 0.1 }" $encoding }
  foreach ($json in '', '{}', 'null', 'not json at all', '{"hotkey":""}', '{"hotkey":"  "}', '{"hotkey":null}', '{"hotkey":5}', '{"hotkey":"ctrl+k","dim":1}', '{"Hotkey":"ctrl+k","HOTKEY":"ctrl+j"}',
    '{"native":false,"dim":0.5}', '{"hotkey" : "a+b" , "dim" : 0.5 }', "{`"hotkey`"`n:`n`"win+1`",`t`"dim`"`t:`t0.25}", '{ hotkey: "x", dim: 0.5 }', "{'hotkey':'x'}", '{"hotkey":"x" "dim":0.5 "clock":false',
    '{"hotkey":"x","hotkey":"y"}', '{"hotkey":7,"hotkey":"y"}', '{"dim":"0.5","dim":0.6}', '{"dim":0.6,"dim":0.7}', "// `"dim`": 0.1`n{`"dim`": 0.2}", '{"old":{"dim":0.3},"dim":0.4}', '{"my dim":0.3,"dimmer":0.2}',
    '{"wallpaper":"C:/Pictures/a.jpg"}', '{"wallpaper":"\\\\server\\share\\a.jpg"}', '{"wallpaper":"C:\/Pictures\/a.jpg"}', '{"wallpaper":"C:\\a \"b\" c.jpg"}', '{"wallpaper":"\u0043:\\\u00fc\u6587.jpg"}', '{"wallpaper":"\ud83c\udf19.png"}',
    '{"wallpaper":"C:\Pictures\a.jpg","dim":0.3}', '{"wallpaper":"C:\temp\new.jpg","dim":0.3}', '{"wallpaper":"C:\Users\x.jpg","hotkey":"k","dim":0.3,"clock":false,"screenWidth":5}', '{"hotkey":"\q","wallpaper":"C:\\a.jpg","dim":0.3}',
    '{"wallpaper":"D:\art\x.jpg"}', '{"wallpaper":"\x41\x4a\x4G"}', '{"wallpaper":"\x41\x4a"}', '{"wallpaper":"\u12"}', '{"wallpaper":"\u12g4"}', '{"wallpaper":"\x4"}', '{"wallpaper":"\uABCD\uabcd"}', '{"wallpaper":"\101\0\7\60a\18\777\400\1234"}',
    '{"wallpaper":"\a\b\e\f\n\r\t\v"}', '{"wallpaper":"\cA\cz\c[\c@"}', '{"wallpaper":"\c1"}', '{"wallpaper":"\c"}', '{"wallpaper":"\_"}', '{"wallpaper":"\-\.\ \+\{"}', "{`"wallpaper`":`"a\$([char]0xE9)b`"}", "{`"wallpaper`":`"a\$([char]0x20AC)b`"}", "{`"wallpaper`":`"a\`nb`",`"dim`":0.3}", "{`"wallpaper`":`"a`nb`",`"dim`":0.3}",
    '{"wallpaper":"never closed, "dim":0.3', '{"wallpaper":"ends in \', '{"wallpaper":"a\\"}', '{"wallpaper":"a\"}', '{"wallpaper":""}',
    '{"dim":0}', '{"dim":1}', '{"dim":-0.5}', '{"dim":-.5}', '{"dim":.5}', '{"dim":5.}', '{"dim":.}', '{"dim":-}', '{"dim":--1}', '{"dim":+1}', '{"dim":0.5.5}', '{"dim":00.5}', '{"dim":1e-1}', '{"dim":5e3}', '{"dim":0,5}', '{"dim":0x1}', '{"dim":NaN}', '{"dim":Infinity}', '{"dim":true}', '{"dim": 99999999999999999999}', "{`"dim`":1$('0' * 400)}", '{"dim":0.1234567890123}', '{"dim":-0}',
    '{"clock":true}', '{"clock":false}', '{"clock":False}', '{"clock":"false"}', '{"clock":0}', '{"clock":falsely}', '{"clock":null,"clock":false}', '{"tapToWake":false}', '{"taptowake":false}', '{"tapToWake" :  false }',
    '{"screenWidth":1920.9,"screenHeight":-480.9}', '{"screenWidth":0,"screenHeight":-1}', '{"screenWidth":2147483647,"screenHeight":2147483648}', '{"screenWidth":-2147483648,"screenHeight":-2147483649}', '{"screenWidth":99999999999,"screenHeight":1e9}', '{"screenWidth":"1920","screenHeight":480}',
    "{`"dim`":$([char]0xA0)0.5,$([char]0x3000)`"clock`"$([char]0x2003):false}") { Settings $json }

  # ---- hotkey ----
  foreach ($hotkey in 'ctrl+alt+shift+f10', 'CTRL+Alt+SHIFT+F10', ' ctrl + alt + k ', 'control+k', 'win+5', 'f1', 'F12', 'f13', 'f24', 'f01', 'f010', 'a', 'Z', '0', '9', 'ctrl+a+b', 'ctrl+ctrl+a', 'a+ctrl', 'alt+f4', 'ctrl++a', '+a', 'a+', 'ctrl+foo+a', 'strg+a', 'ctrl+f', 'f+f5', 'f5+f',
    'ctrl', 'ctrl+alt', '+', '-', 'ctrl+-', 'ctrl+;', 'esc', 'space', 'ctrl a', 'ctrl-a', 'fn', 'ff1', '10', 'ctrl+10', '', ' ', "`t", '  ctrl+x', "ctrl+$([char]0x3000)x",
    'f0', 'f25', 'f99', 'f144', 'f145', 'f1x', 'f1 2', 'f9999999999', "ctrl+$([char]0xE9)", "$([char]0x44F)", "ctrl+$([char]0xDF)") {
    $did = $cover::Hotkey($hotkey) -split "`n"
    $take = @($did | Where-Object { $_ -match '^take |^throws$' } | ForEach-Object { $_ -replace '^take ', '' }); $said = @($did | Where-Object { $_ -like 'out *' } | ForEach-Object { $_.Substring(4) })
    if ($take.Count -gt 1 -or $said.Count -gt 1 -or ($did[0] -ne 'drop')) { throw "harness: hotkey $hotkey gives $did" }
    Say @('hotkey', (Field $hotkey), $(if ($take) { $take[0] } else { '-' }), $(if ($said) { Field $said[0] } else { '-' }))
  }

  # ---- clock ----
  foreach ($when in '2026-03-14 15:09:26', '2026-01-01 00:00:00', '2026-12-31 23:59:59', '2026-05-05 12:05:07', '2026-08-30 09:30:00', '2024-02-29 10:10:10', '2026-09-16 01:01:01', '2026-06-06 11:45:00', '2026-07-22 21:07:30', '2026-10-13 13:00:59', '2026-04-27 18:18:18', '2026-11-20 22:22:22') {
    $cover::At([DateTime]::ParseExact($when, 'yyyy-MM-dd HH:mm:ss', $invariant))
    $drawn = ($cover::Clock(100, 50, (New-Object Drawing.SizeF 1, 1), (New-Object Drawing.SizeF 1, 1), 0, 0) -split "`n") | ForEach-Object { , ($_ -split "`t") }
    Say @('time', $when, $drawn[0][0], $drawn[1][0])
    $fonts = $drawn | ForEach-Object { , $_[1..3] }
  }
  foreach ($font in $fonts) { Say (@('font') + $font) }
  # Its angle hardly shows in pictures as small as the ones below.
  $gradient = [regex]::Matches($source, 'new LinearGradientBrush\(new Rectangle\(0, 0, w, h\), Color\.FromArgb\((\d+), (\d+), (\d+)\), Color\.FromArgb\((\d+), (\d+), (\d+)\), (\d+)f\)')
  if ($gradient.Count -ne 1) { throw 'harness: the source has another gradient' }
  $n = $gradient[0].Groups[1..7] | ForEach-Object { [int]$_.Value }
  Say @('gradient', ('ff{0:x2}{1:x2}{2:x2}' -f $n[0..2]), ('ff{0:x2}{1:x2}{2:x2}' -f $n[3..5]), $n[6])
  foreach ($c in @(2560, 720, 220.5, 127.69, 251.25, 37.24, 0, 0), @(2560, 720, 220.5, 127.69, 251.25, 37.24, -30, 16), @(2560, 720, 171.109375, 127.6875, 199.0625, 37.2421875, 30, -16), @(1024, 768, 220.5, 127.69, 251.25, 37.24, 7, -3),
    @(1999, 451, 0.1, 0.3, 0.7, 0.9, -1, 1), @(33, 17, 220.5, 127.69, 251.25, 37.24, 5, 5), @(3840, 2160, 333.3333, 111.1111, 12345.678, 99.99999, 29, 15), @(1, 1, 0, 0, 0, 0, 0, 0)) {
    $drawn = ($cover::Clock($c[0], $c[1], (New-Object Drawing.SizeF $c[2], $c[3]), (New-Object Drawing.SizeF $c[4], $c[5]), $c[6], $c[7]) -split "`n") | ForEach-Object { , ($_ -split "`t") }
    Say (@('clock', $c[0], $c[1]) + @($c[2..5] | ForEach-Object { ([single]$_).ToString('R', $invariant) }) + @($c[6], $c[7]) + $drawn[0][4..5] + $drawn[1][4..5])
  }
  foreach ($range in $cover::Nudge()) { Say (@('nudge') + ($range -split ' ')) }

  # ---- picture ----
  $wallpapers = [ordered]@{}
  function Wallpaper([string]$name, [byte[]]$bytes) { $wallpapers[$name] = Join-Path $temp $name; [IO.File]::WriteAllBytes($wallpapers[$name], $bytes); Say @('wallpaper', $name, (Hex $bytes)) }
  $lcg = [uint32]720
  Wallpaper 'wide.bmp' (Save-Picture (New-Picture 40 9) 'Bmp')
  Wallpaper 'tall.png' (Save-Picture (New-Picture 11 31) 'Png')
  Wallpaper 'glass.png' (Save-Picture (New-Picture 16 12 -See) 'Png')
  Wallpaper 'photo.jpg' (Save-Picture (New-Picture 32 18) 'Jpeg')
  Wallpaper 'small.gif' (Save-Picture (New-Picture 6 5) 'Gif')
  $white = New-Object Drawing.Bitmap 4, 4; $g = [Drawing.Graphics]::FromImage($white); $g.Clear([Drawing.Color]::White); $g.Dispose()
  Wallpaper 'white.png' (Save-Picture $white 'Png')
  Wallpaper 'broken.png' ([Text.Encoding]::ASCII.GetBytes('this is no picture'))
  Wallpaper 'empty.jpg' (New-Object byte[] 0)
  foreach ($dim in 0, 1, 0.5, 0.88, 0.1, 0.3, 0.7, 0.9, 0.002, 0.00196, 0.998, 0.9981, 2, -1, 1e300, -1e300, 0.25, 0.75, 0.33333) {
    $white = $cover::Art((New-Settings $wallpapers['white.png'] $dim), 4, 4)
    Say @('dim', ([double]$dim).ToString('R', $invariant), $white[18])
  }
  foreach ($c in @('wide.bmp', 32, 9, 0), @('wide.bmp', 32, 9, 0.88), @('wide.bmp', 9, 32, 0.25), @('tall.png', 32, 9, 0.1), @('tall.png', 11, 31, 0), @('glass.png', 32, 9, 0.1), @('photo.jpg', 32, 9, 0.1), @('photo.jpg', 7, 7, 0.5),
    @('small.gif', 33, 8, 0), @('broken.png', 32, 9, 0), @('empty.jpg', 16, 9, 0), @('none', 32, 9, 0), @('none', 32, 9, 0.88), @('none', 9, 24, 0.5), @('none', 1, 1, 0)) {
    $file = if ($c[0] -eq 'none') { Join-Path $temp 'none' } else { $wallpapers[$c[0]] }
    $pixels = $cover::Art((New-Settings $file $c[3]), $c[1], $c[2]); $said = @($cover::Said() -split "`n" | Where-Object { $_ -like 'out *' } | ForEach-Object { $_.Substring(4) })
    Say @('picture', $c[0], $c[1], $c[2], ([double]$c[3]).ToString('R', $invariant), $(if ($said) { $said[0] } else { '-' }), (Hex $pixels))
  }

  # ---- session ----
  function Session([string]$name, [string[]]$steps) {
    Say @('session', $name)
    foreach ($line in $cover::Play($config, $steps)) { Say ($line -split "`t" | ForEach-Object { Field $_ }) }
  }
  $cover::At([DateTime]'2026-03-14')
  $main = '0,0,800,600'; $edge = '800,0,1056,72'; $moved = '-256,100,0,172'
  $size = '"screenWidth":256,"screenHeight":72'
  $plain = "config`t{$size}"
  Session 'on-and-off'      @($plain, "screens`t$main`t$edge", 'start', "line`tsleep", "line`tsleep", "line`twake", "line`twake", "line`ttoggle", "line`ttoggle", "line`tquit", "line`tsleep")
  Session 'lines'           @($plain, "screens`t$edge", 'start', "line`t sleep  ", "line`tSleep", "line`tWAKE", "line`t", "line`twake now", "line`tstate", "line`t  wake", "line`ttoggle;", "line`ttoggle ", "line`treload ", "line`t quit ", "line`twake")
  Session 'closed-while-on' @($plain, "screens`t$edge", 'start', "line`tsleep")
  Session 'no-file'         @('config', "screens`t$main`t0,600,2560,1320", 'start', "line`tsleep", "line`treload", "line`twake")
  Session 'no-screen'       @($plain, "screens`t$main", 'start', "line`tsleep", 'hotkey', "line`ttoggle", 'display', "screens`t$main`t$edge", 'display', 'hotkey', 'hotkey')
  Session 'almost'          @($plain, "screens`t0,0,255,72`t0,0,256,73`t0,0,72,256", 'start', "line`tsleep")
  Session 'first-of-two'    @($plain, "screens`t$main`t$moved`t$edge", 'start', "line`tsleep", "screens`t$edge`t$moved", 'display', "line`twake")
  Session 'hotkey'          @($plain, "screens`t$edge", 'start', 'hotkey', 'hotkey', 'hotkey', "line`twake", 'hotkey', "line`tsleep", 'hotkey')
  Session 'hotkey-taken'    @("config`t{$size,`"hotkey`":`"ctrl+k`"}", "screens`t$edge", "taken`tyes", 'start', "line`ttoggle", "line`treload", "taken`tno", "line`treload", 'hotkey')
  Session 'hotkey-changes'  @($plain, "screens`t$edge", 'start', "config`t{$size,`"hotkey`":`"`"}", "line`treload", "config`t{$size,`"hotkey`":`"win+5`"}", "line`treload", "config`t{$size,`"hotkey`":`"what`"}", "line`treload", 'config', "line`treload")
  Session 'taps'            @($plain, "screens`t$edge", 'start', "mouse`tLeft", "line`tsleep", "mouse`tLeft", "mouse`tLeft", "line`tsleep", "mouse`tRight", "line`tsleep", "mouse`tMiddle", "line`tsleep", "mouse`tXButton1", "line`tsleep", "mouse`tXButton2")
  Session 'keys'            @($plain, "screens`t$edge", 'start', "key`t27", "line`tsleep", "key`t32", "key`t13", "key`t27", "key`t27")
  Session 'no-tap-to-wake'  @("config`t{$size,`"tapToWake`":false}", "screens`t$edge", 'start', "line`tsleep", "mouse`tLeft", "mouse`tRight", "key`t27", "line`tsleep", "config`t{$size}", "mouse`tLeft", "line`treload", "mouse`tLeft")
  Session 'screen-moves'    @($plain, "screens`t$main`t$edge", 'start', 'display', "line`tsleep", 'display', "screens`t$moved`t$main", 'display', "screens`t$main", 'display', 'display', "screens`t$main`t$edge", 'display', "line`twake", 'display')
  Session 'gone-and-woken'  @($plain, "screens`t$main`t$edge", 'start', "line`tsleep", "screens`t$main", 'display', "line`twake", "line`tsleep", "line`ttoggle")
  Session 'reload-while-on' @($plain, "screens`t$main`t$edge", 'start', "line`tsleep", "line`treload", "config`t{`"screenWidth`":800,`"screenHeight`":600,`"clock`":false}", "line`treload", "config`t{`"screenWidth`":300,`"screenHeight`":60}", "line`treload", "line`ttoggle", "line`ttoggle")
  Session 'bad-settings'    @("config`t{`"hotkey`":`"ctrl+k`",`"wallpaper`":`"C:\Pictures\a.jpg`",$size}", "screens`t$edge`t0,72,2560,792", 'start', "line`tsleep", $plain, "line`treload", "line`twake")
} finally { Remove-Item -Recurse -Force $temp }

$outPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
[IO.File]::WriteAllText($outPath, ($lines -join "`n") + "`n", (New-Object Text.UTF8Encoding $false))
"Wrote $($lines.Count) lines to $outPath"
