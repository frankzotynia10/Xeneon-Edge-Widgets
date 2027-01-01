# Makes the test vectors for edge-native's App launcher bridge (src/launcher.rs) from the script it replaces:
# launcher-edge/helper/launcher.ps1.
# Nothing of its logic is written out again here. Its C# is compiled as it is, except that every call to Windows goes to
# a stand-in of the same name, and its PowerShell runs as it is, except that the Start menu is a made-up one. (The text is
# changed in memory; the file is not.) Each change must match the source exactly once, or the harness stops: a source
# that changed has to be looked at.
# Three parts:
#   find     the script's Find-Window, on made-up apps and windows
#   icon     its SaveIcon, on made-up bitmaps
#   session  all of it, main loop included: made-up lines come in, and what it says and does is written down
# The Rust tests give the same to edge-native and expect the same.
# Nothing here looks at a window, opens an app or writes an icon: none of those calls is left.
# Run it with Windows PowerShell 5.1 (powershell.exe), which is what the helper runs launcher.ps1 with:
#   powershell.exe -NoProfile -ExecutionPolicy Bypass -File edge-native\tools\launcher-golden.ps1
# It writes edge-native\testdata\launcher-golden.txt. Run twice, it writes the same file.
param(
  [string]$Script = (Join-Path $PSScriptRoot '..\..\launcher-edge\helper\launcher.ps1'),
  [string]$Out = (Join-Path $PSScriptRoot '..\testdata\launcher-golden.txt')
)
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -ne 5) { throw 'Run this with Windows PowerShell 5.1 (powershell.exe): that is what the helper runs launcher.ps1 with.' }
if (-not [Environment]::Is64BitProcess) { throw 'Run this with the 64-bit powershell.exe.' }

# ---------- changing the source (as in deck-golden.ps1) ----------

# Replaces `find` (plain text), which must be there exactly once.
function Swap([string]$source, [string]$find, [string]$with) {
  $count = ($source.Length - $source.Replace($find, '').Length) / $find.Length
  if ($count -ne 1) { throw "Expected one [$find] in the source, found $count. The source changed: look at this harness again." }
  $source.Replace($find, $with)
}

# Turns the DllImports of these functions into plain methods that call the stand-in of the same name.
function Use-Fakes([string]$source, [string[]]$names) {
  foreach ($name in $names) {
    $found = [regex]::Matches($source, '\[DllImport\("[\w.]+"[^\]]*\)\]\s*static extern (?<ret>[\w.\[\]]+) ' + $name + '\((?<params>[^;]*)\);')
    if ($found.Count -ne 1) { throw "Expected one DllImport of $name in the source, found $($found.Count)." }
    $m = $found[0]
    $params = $m.Groups['params'].Value -replace '\[MarshalAs\([\w.]+\)\]\s*', ''
    $passed = ($params -split ',' | ForEach-Object {
      $words = $_.Trim() -split '\s+'
      if ($words[0] -eq 'out' -or $words[0] -eq 'ref') { "$($words[0]) $($words[-1])" } else { $words[-1] }
    }) -join ', '
    $return = if ($m.Groups['ret'].Value -eq 'void') { '' } else { 'return ' }
    $source = $source.Remove($m.Index, $m.Length).Insert($m.Index, "static $($m.Groups['ret'].Value) $name($params) { ${return}Fake.$name($passed); }")
  }
  $source
}

$text = [IO.File]::ReadAllText($Script)
$found = [regex]::Match($text, "(?s)Add-Type -ReferencedAssemblies System\.Drawing -TypeDefinition @'\r?\n(.*?)\r?\n'@")
if (-not $found.Success) { throw "No C# source found in $Script" }
$source = Use-Fakes $found.Groups[1].Value @('SHCreateItemFromParsingName', 'DeleteObject', 'GetObject', 'CreateCompatibleDC', 'DeleteDC', 'GetDIBits',
  'EnumWindows', 'IsWindowVisible', 'GetWindow', 'GetWindowLong', 'GetWindowTextLength', 'GetWindowThreadProcessId', 'IsIconic', 'ShowWindow',
  'SetForegroundWindow', 'keybd_event', 'DwmGetWindowAttribute', 'OpenProcess', 'CloseHandle', 'QueryFullProcessImageName', 'GetApplicationUserModelId',
  'SHGetPropertyStoreForWindow', 'PropVariantClear')
if ($source.Contains('DllImport')) { throw 'The source has a DllImport that this harness has no stand-in for.' }
$source = Swap $source 'public static System.Collections.Concurrent.BlockingCollection<string> Lines = new System.Collections.Concurrent.BlockingCollection<string>();' 'public static FakeLines Lines = new FakeLines();'
$source = Swap $source 't.IsBackground = true; t.Start();' 't.IsBackground = true;'
$source = Swap $source 'Marshal.ReleaseComObject(ps);' 'Fake.Release(ps);'
$source = Swap $source 'Process.Start(' 'Fake.Start('
$source = Swap $source 'Directory.CreateDirectory(' 'Fake.CreateDirectory('
$source = Swap $source 'bmp.Save(' 'Fake.Save(bmp, '

$inside = @'
  // ---------- the harness's made-up PC ----------
  // Stands in for the lines from the helper. What happens on the PC in the meantime comes between them.
  public class FakeLines {
    public void Add(string line) { throw new Exception("harness: the script reads its real stdin"); }
    public void CompleteAdding() { }
    public bool IsCompleted { get { return Fake.Todo.Count == 0; } }
    public bool TryTake(out string line, int ms) {
      Fake.Must(ms == 1500, "a wait of " + ms);
      while (true) {
        string step = Fake.Todo.Dequeue(); Fake.Did.Add(step); string[] w = step.Split('\t');
        if (w[0] == "line") { line = w[1]; return true; }
        if (w[0] == "tick") { line = null; return false; }
        Fake.World(w);
      }
    }
  }
  static class Fake {
    class Window { public int Handle, Owner, Style, Title, Pid; public bool Visible, Iconic; public string Cloaked, Aumid; }
    class Image : IShellItemImageFactory {
      public int W, H, Answer; public byte[] Bits;
      public int GetImage(SIZE size, int flags, out IntPtr phbm) {
        Must(size.cx == 256 && size.cy == 256 && flags == 5, "another image: " + size.cx + "x" + size.cy + " flags " + flags);
        current = this; phbm = Answer == 0 ? new IntPtr(77) : IntPtr.Zero; return Answer;
      }
    }
    class Store : IPropertyStore {
      public string Aumid;
      public int GetCount(out uint c) { throw new NotImplementedException(); }
      public int GetAt(uint i, out PROPERTYKEY k) { throw new NotImplementedException(); }
      public int SetValue(ref PROPERTYKEY k, ref PROPVARIANT v) { throw new NotImplementedException(); }
      public int Commit() { throw new NotImplementedException(); }
      public int GetValue(ref PROPERTYKEY k, out PROPVARIANT v) {
        Must(k.pid == 5 && k.fmtid == new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), "another property");
        v = new PROPVARIANT(); if (Aumid != "") { v.vt = 31; v.p = Marshal.StringToHGlobalUni(Aumid); } return 0;
      }
    }
    public static Queue<string> Todo = new Queue<string>();
    public static List<string> Did = new List<string>();
    static List<Window> windows = new List<Window>();                                // in Windows' order
    static Dictionary<int, string[]> processes = new Dictionary<int, string[]>();
    static Dictionary<string, Image> images = new Dictionary<string, Image>();
    static Image current;
    public static byte[] Saved; public static int SavedW, SavedH;

    public static void Must(bool ok, string what) { if (!ok) throw new Exception("harness: " + what); }
    static byte[] Bytes(string hex) { var b = new byte[hex.Length / 2]; for (int i = 0; i < b.Length; i++) b[i] = Convert.ToByte(hex.Substring(2 * i, 2), 16); return b; }
    public static string Hex(byte[] b) { return BitConverter.ToString(b).Replace("-", "").ToLowerInvariant(); }
    public static void Clear() { Todo.Clear(); Did = new List<string>(); windows.Clear(); processes.Clear(); images.Clear(); }
    public static void World(string[] w) {
      if (w[0] == "windows") { windows.Clear(); return; }
      if (w[0] == "window") { windows.Add(new Window { Handle = int.Parse(w[1]), Visible = w[2] == "1", Owner = int.Parse(w[3]), Style = Convert.ToInt32(w[4], 16), Title = int.Parse(w[5]), Cloaked = w[6], Iconic = w[7] == "1", Pid = int.Parse(w[8]), Aumid = w[9] }); return; }
      if (w[0] == "process") { processes[int.Parse(w[1])] = new[] { w[2], w[3] }; return; }
      if (w[0] == "image") { images[w[1]] = new Image { Answer = Convert.ToInt32(w[2], 16), W = int.Parse(w[3]), H = int.Parse(w[4]), Bits = Bytes(w[5]) }; return; }
      if (w[0] == "app" || w[0] == "apps") return;                                   // the Start menu: see New-Object below
      throw new Exception("harness: no such line: " + w[0]);
    }
    static Window Of(IntPtr h) { Window w = windows.Find(x => x.Handle == h.ToInt64()); Must(w != null, "no window " + h); return w; }

    // ---- what the script calls ----
    public static void SHCreateItemFromParsingName(string path, IntPtr pbc, Guid riid, out object ppv) {
      Must(path.StartsWith("shell:AppsFolder\\") && riid == new Guid("bcc18b79-ba16-442f-80c4-8a59c30c463b"), "another item: " + path);
      Image image; if (!images.TryGetValue(path.Substring(17), out image)) throw new FileNotFoundException("made up: no such app");
      ppv = image;
    }
    public static int GetObject(IntPtr h, int size, ref BITMAP bm) { Must(h.ToInt64() == 77 && size == 32, "another bitmap"); bm.bmWidth = current.W; bm.bmHeight = current.H; return size; }
    public static IntPtr CreateCompatibleDC(IntPtr hdc) { return new IntPtr(78); }
    public static bool DeleteDC(IntPtr hdc) { Must(hdc.ToInt64() == 78, "another DC"); return true; }
    public static bool DeleteObject(IntPtr h) { Must(h.ToInt64() == 77, "another object"); return true; }
    public static int GetDIBits(IntPtr hdc, IntPtr hbm, uint start, uint lines, byte[] bits, ref BITMAPINFOHEADER bi, uint usage) {
      Must(hdc.ToInt64() == 78 && hbm.ToInt64() == 77 && start == 0 && lines == current.H && usage == 0, "other rows");
      Must(bi.biSize == 40 && bi.biWidth == current.W && bi.biHeight == -current.H && bi.biPlanes == 1 && bi.biBitCount == 32 && bi.biCompression == 0, "another format");
      Must(bits.Length == current.Bits.Length, "another size"); current.Bits.CopyTo(bits, 0); return current.H;
    }
    public static void CreateDirectory(string folder) { Did.Add("did\tfolder\t" + folder); }
    // Really saved, in memory, and read back: what the file would show.
    public static void Save(Bitmap bmp, string path, ImageFormat format) {
      Must(format.Equals(ImageFormat.Png), "not a PNG");
      using (var file = new MemoryStream()) {
        bmp.Save(file, format); file.Position = 0;
        using (var read = new Bitmap(file)) {
          Must(read.PixelFormat == PixelFormat.Format32bppArgb, "a PNG without alpha"); SavedW = read.Width; SavedH = read.Height;
          var data = read.LockBits(new Rectangle(0, 0, SavedW, SavedH), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
          Saved = new byte[SavedW * SavedH * 4]; Must(data.Stride == SavedW * 4, "rows with room between them"); Marshal.Copy(data.Scan0, Saved, 0, Saved.Length); read.UnlockBits(data);
        }
      }
      Did.Add("did\tsave\t" + path + "\t" + SavedW + "\t" + SavedH + "\t" + Hex(Saved));
    }
    public static bool EnumWindows(EnumProc cb, IntPtr l) { foreach (Window w in windows.ToArray()) if (!cb(new IntPtr(w.Handle), l)) break; return true; }
    public static bool IsWindowVisible(IntPtr h) { return Of(h).Visible; }
    public static IntPtr GetWindow(IntPtr h, uint cmd) { Must(cmd == 4, "not the owner"); return new IntPtr(Of(h).Owner); }
    public static int GetWindowLong(IntPtr h, int idx) { Must(idx == -20, "not the extended style"); return Of(h).Style; }
    public static int GetWindowTextLength(IntPtr h) { return Of(h).Title; }
    public static uint GetWindowThreadProcessId(IntPtr h, out uint pid) { pid = (uint)Of(h).Pid; return 1; }
    public static int DwmGetWindowAttribute(IntPtr h, int attr, out int val, int size) { Must(attr == 14 && size == 4, "another attribute"); string c = Of(h).Cloaked; val = c == "-" ? 1 : int.Parse(c); return c == "-" ? -1 : 0; }
    public static IntPtr OpenProcess(uint access, bool inherit, uint pid) { Must(access == 0x1000 && !inherit, "another access"); return processes.ContainsKey((int)pid) ? new IntPtr(pid) : IntPtr.Zero; }
    public static bool CloseHandle(IntPtr h) { return true; }
    public static bool QueryFullProcessImageName(IntPtr h, int flags, StringBuilder sb, ref int size) { string exe = processes[h.ToInt32()][0]; if (exe == "") return false; sb.Append(exe); return true; }
    public static int GetApplicationUserModelId(IntPtr h, ref int len, StringBuilder sb) { string aumid = processes[h.ToInt32()][1]; if (aumid == "") return 15700; sb.Append(aumid); return 0; }
    public static int SHGetPropertyStoreForWindow(IntPtr h, ref Guid riid, out IPropertyStore ps) { string aumid = Of(h).Aumid; ps = aumid == "-" ? null : new Store { Aumid = aumid }; return aumid == "-" ? -1 : 0; }
    public static int PropVariantClear(ref PROPVARIANT pv) { if (pv.p != IntPtr.Zero) Marshal.FreeHGlobal(pv.p); pv = new PROPVARIANT(); return 0; }
    public static void Release(object ps) { Must(ps is Store, "another object let go of"); }
    public static bool IsIconic(IntPtr h) { return Of(h).Iconic; }
    public static bool ShowWindow(IntPtr h, int cmd) { Must(cmd == 9, "not restored"); Of(h).Iconic = false; Did.Add("did\trestore\t" + h); return true; }
    public static void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra) { Must(vk == 0x12 && scan == 0 && (flags == 0 || flags == 2) && extra == UIntPtr.Zero, "another key"); Did.Add("did\talt\t" + (flags == 0 ? "down" : "up")); }
    public static bool SetForegroundWindow(IntPtr h) { Did.Add("did\tfront\t" + h); return true; }
    public static void Start(ProcessStartInfo info) { Must(!info.UseShellExecute && info.WorkingDirectory == "", "started another way"); Did.Add("did\tstart\t\"" + info.FileName + "\" " + info.Arguments); }
  }
  // For the PowerShell below.
  public static class Ref {
    public static Queue<string> Todo { get { return Fake.Todo; } }
    public static List<string> Did { get { return Fake.Did; } }
    public static byte[] Saved { get { return Fake.Saved; } }
    public static int SavedW { get { return Fake.SavedW; } }
    public static int SavedH { get { return Fake.SavedH; } }
    public static string Hex(byte[] b) { return Fake.Hex(b); }
    public static void Clear() { Fake.Clear(); }
    public static void World(string[] w) { Fake.World(w); }
  }
'@
$at = $source.LastIndexOf('}')   # inside the source's own class, where its private parts may be used
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition $source.Insert($at, $inside + "`n")
$fake = [EdgeLauncher+Ref]

# The script without the C# (compiled above) and without the console's encoding (its lines are caught as text).
$body = Swap $text $found.Value ''
$body = Swap $body '[Console]::OutputEncoding = [Text.Encoding]::UTF8' ''
$body = [scriptblock]::Create($body)
# Two parts of it on their own, for the first part of the file.
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseInput($text, [ref]$null, [ref]$errors)
function One-Of([string]$what, [scriptblock]$is) {
  $hits = @($ast.FindAll($is, $false))
  if ($hits.Count -ne 1) { throw "Expected one $what in the script, found $($hits.Count)." }
  [scriptblock]::Create($hits[0].Extent.Text)
}
$findWindow = One-Of 'Find-Window' { param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Find-Window' }
$setBroad = One-Of 'list of broad folders' { param($n) $n -is [Management.Automation.Language.AssignmentStatementAst] -and $n.Left.Extent.Text -eq '$broad' }

# ---------- the file ----------

$lines = New-Object System.Collections.Generic.List[string]
function Say([string[]]$text) { foreach ($t in $text) { $lines.Add($t) } }
function Row { $args -join "`t" }
# The same generator as in audio-golden.ps1 and deck-golden.ps1.
$script:lcg = [uint32]0
function Next-Random { $script:lcg = [uint32](([uint64]$script:lcg * 1664525 + 1013904223) % 4294967296); $script:lcg }
function Below([int]$n) { [int](((Next-Random) -shr 8) % $n) }
function Pick($from) { $from[(Below $from.Count)] }

# The folders of a made-up PC, for as long as the script's own code runs.
$places = [ordered]@{ 'windir' = 'C:\Windows'; 'ProgramFiles' = 'C:\Program Files'; 'ProgramFiles(x86)' = 'C:\Program Files (x86)'
  'LOCALAPPDATA' = 'C:\Users\me\AppData\Local'; 'APPDATA' = 'C:\Users\me\AppData\Roaming\' }
function With-Places($places, [scriptblock]$do) {
  $before = @{}
  foreach ($name in $places.Keys) { $before[$name] = [Environment]::GetEnvironmentVariable($name); [Environment]::SetEnvironmentVariable($name, $places[$name]) }
  try { & $do } finally { foreach ($name in $before.Keys) { [Environment]::SetEnvironmentVariable($name, $before[$name]) } }
}

Say '# Test vectors for edge-native''s App launcher bridge, made by edge-native/tools/launcher-golden.ps1 from'
Say '# launcher-edge/helper/launcher.ps1. Do not edit: run the harness again. It explains how they are made.'
Say '# The parts of a line have a tab between them.'
Say '#'
Say '# place <variable> <folder>     the environment for all that follows, until the next "places"'
Say '# broad <folder>                a folder that the script then takes as too broad to tell an app by'
Say '# desk                          a new list of windows, for the lines below it'
Say '# win <handle> <app id> <exe>   a window on it'
Say '# find <id> <target> <handle>   the window Find-Window finds for an app with that id and target, or "-"'
Say '# icon <width> <height> <pixels> <pixels>   what Windows hands over, and what SaveIcon puts in the PNG: blue, green,'
Say '#                               red, alpha, in hex'
Say '# every <hash>                  the same for an icon with every alpha (one to a row) and every colour: the FNV-1a hash'
Say '#                               of what goes in the PNG'
Say '# session <name>                a new start of the script'
Say '# apps | app <id> <name> <target>      a new Start menu, and an app in it. Target "!": Windows can''t be asked for it'
Say '# windows | window <handle> <visible> <owner> <extended style, hex> <length of its title> <cloaked> <minimised>'
Say '#   <process> <app id>          no windows, and one more window. "-": Windows can''t be asked for it'
Say '# process <number> <exe> <app id>      a process that can be opened'
Say '# image <id> <error, hex> <width> <height> <pixels>    the icon Windows has for an app'
Say '# line <text>                   a line from the helper'
Say '# tick                          1.5 seconds without one'
Say '# say <json>                    what the script then said'
Say '# did <what> ...                and what it did'

# ---------- find ----------

function Tell-Broad($places) {
  Say 'places'
  foreach ($name in $places.Keys) { Say (Row place $name $places[$name]) }
  With-Places $places { . $setBroad; $broad | ForEach-Object { Say (Row broad $_) } }
}
Tell-Broad ([ordered]@{ 'windir' = 'D:\WINNT\'; 'ProgramFiles' = 'D:\Programme'; 'ProgramFiles(x86)' = ''; 'LOCALAPPDATA' = "D:\Us$([char]0xC9)r\Local\\"; 'APPDATA' = '' })
Tell-Broad $places

. $findWindow
function Find-All($windows, $apps) {
  Say 'desk'
  $at = 0
  $wins = @(foreach ($w in $windows) { $at++; $win = New-Object 'EdgeLauncher+Win'; $win.Hwnd = [IntPtr]$at; $win.Aumid = $w[0]; $win.Exe = $w[1]; Say (Row win $at $w[0] $w[1]); $win })
  With-Places $places {
    . $setBroad
    foreach ($a in $apps) {
      $w = Find-Window ([pscustomobject]@{ id = $a[0]; name = 'x'; target = $a[1] }) $wins
      Say (Row find $a[0] $a[1] $(if ($w) { $w.Hwnd } else { '-' }))
    }
  }
}
$u = [string][char]0xDC; $ul = [string][char]0xFC; $nihon = -join [char[]](0x65E5, 0x672C)
$local = 'C:\Users\me\AppData\Local'
Find-All @(@('Maker.Player_abc!App', 'C:\Apps\Player\player.exe'), @('', 'C:\Apps\Player\bin\host.exe'), @('maker.editor', 'C:\Windows\System32\host.exe'),
    @('', 'C:\WINDOWS\system32\notes.exe'), @('', ''), @('', "$local\Programs\Chat\app-1.2\chat.exe"), @('', 'C:\tool.exe'), @('', "C:\Apps\$($u)ber\$nihon.exe"),
    @('C:\Apps\Odd\odd.exe', 'C:\Other\odd.exe'), @('', 'C:\Program Files\single.exe'), @('', 'C:\Program Files\Suite\two.exe'), @('', 'D:\Games\One\game.exe')) @(
  @('Maker.Player_abc!App', ''), @('MAKER.PLAYER_ABC!app', 'C:\nowhere\x.exe'), @('Maker.Player_abc', 'C:\Apps\Player\other.exe'), @('x', 'C:\Apps\Player\PLAYER.EXE'),
  @('x', 'C:\Apps\Play\player.exe'), @('x', 'C:\Apps\Player\bin\x.exe'), @('x', 'C:\Apps\x.exe'), @('x', 'C:\Windows\System32\x.exe'), @('x', 'C:\Windows\System32\NOTES.exe'),
  @('x', 'C:\Windows\x.exe'), @('x', "$local\Programs\x.exe"), @('x', "$local\Programs\Chat\update.exe"), @('x', "$local\x.exe"), @('x', "$local\Programs\Chat\app-1.1\chat.exe"),
  @('x', 'C:\tool.exe'), @('x', 'C:\other.exe'), @('x', 'C:\'), @('x', "c:\apps\$($ul)BER\$nihon.EXE"), @('x', "C:\Apps\$($u)BER\x.exe"), @('C:\Apps\Odd\odd.exe', 'C:\Apps\Odd\odd.exe'),
  @('x', 'C:\Program Files\x.exe'), @('x', 'C:\Program Files\Suite\x.exe'), @('x', 'C:\Program Files\single.exe'), @('x', 'D:\Games\x.exe'), @('x', 'D:\x.exe'), @('x', ''),
  @('{6D809377-6AF0-444B-8957-A3773F02200E}\Suite\x.exe', '{6D809377-6AF0-444B-8957-A3773F02200E}\Suite\x.exe'), @('https://example.com/', 'https://example.com/'),
  @('x', 'Apps\Player\x.exe'), @('x', '\\server\share\x.exe'), @('x', 'C:/Apps/Player/x.exe'), @('x', 'C:\Apps/Player/x.exe'), @('x', 'C:\Apps\\Player\\x.exe'), @('x', 'C:\\Apps\Player\x.exe'),
  @('x', 'C:\Apps\Player\'), @('x', 'C:\Apps\Player\bin\..\x.exe'), @('x', 'C:\Apps\Player\x.exe --flag'), @('x', 'C:\Apps\Player \x.exe'), @('x', 'C:\Windows\\System32\x.exe'), @('x', ' C:\Apps\Player\x.exe'),
  @('x', 'CC:\Apps\Player\x.exe'), @('x', "$([char]0xE9):\Apps\x.exe"), @('', 'C:\Apps\Player\player.exe'), @('', '')).Where({ $_[1] -ne 'C:\' })   # a bare drive ends the script

$script:lcg = [uint32]2027
$ids = 'A.One!App', 'a.one!APP', 'B.Two', 'b.two', 'C.Three_x!App', "D.$u", "d.$ul", 'E.Five', 'F'
$folders = 'C:\Apps\One', 'C:\Apps\One\bin', 'c:\apps\ONE', 'C:\Apps\OneTwo', 'C:\Apps', 'C:\Windows\System32', 'C:\Windows', 'C:\Windows\Sub', $local, "$local\Programs", "$local\Programs\Two",
  "$local\Microsoft\WindowsApps", 'C:\Program Files', 'C:\Program Files (x86)\Two', 'C:\Program Files (x86)', 'C:\Users\me\AppData\Roaming', 'C:\Users\me\AppData\Roaming\Two', "C:\$u", 'D:'
$files = 'one.exe', 'ONE.EXE', 'two.exe', 'three.exe', "$ul.exe", 'update.exe'
foreach ($round in 1..25) {
  $wins = foreach ($n in 0..(1 + (Below 7))) { , @($(if (Below 3) { '' } else { Pick $ids }), $(if (Below 9) { "$(Pick $folders)\$(Pick $files)" } else { '' })) }
  $apps = foreach ($n in 1..16) { , @((Pick $ids), $(if (Below 8) { "$(Pick $folders)\$(Pick $files)" } else { '' })) }
  Find-All $wins $apps
}

# ---------- icon ----------

function Save-Icon([int]$w, [int]$h, [byte[]]$bits) {
  $fake::Clear()
  $fake::World(@('image', 'x', '0', "$w", "$h", $fake::Hex($bits)))
  if (-not [EdgeLauncher]::SaveIcon('x', 'C:\icons\x.png', 256)) { throw 'The script saved no icon.' }
  if ($fake::SavedW -ne $w -or $fake::SavedH -ne $h) { throw 'The script saved another size.' }
  , $fake::Saved
}
function Icon([int]$w, [int]$h, [int[]]$bits) { Say (Row icon $w $h $fake::Hex([byte[]]$bits) $fake::Hex((Save-Icon $w $h ([byte[]]$bits)))) }

# Around the limits of what counts as a dark glyph: how bright, how colourful, how much of it can be seen.
foreach ($grey in 0, 1, 30, 58, 59, 60, 61, 62, 128, 255) { Icon 1 1 @($grey, $grey, $grey, 255) }
foreach ($more in 28, 29, 30, 31, 32) { Icon 1 1 @(10, 10, (10 + $more), 255); Icon 1 1 @((10 + $more), 10, 10, 255); Icon 1 1 @(10, (10 + $more), 10, 255) }
foreach ($alpha in 0, 1, 2, 127, 128, 129, 254, 255) { Icon 1 1 @(0, 0, 0, $alpha); Icon 2 1 @(9, 8, 7, $alpha, 200, 220, 240, 255); Icon 2 1 @(200, 190, 180, $alpha, 5, 5, 5, 255) }
Icon 2 1 @(59, 59, 59, 255, 61, 61, 61, 255)
Icon 3 1 @(0, 0, 0, 255, 90, 90, 90, 255, 90, 90, 90, 255)
Icon 2 2 @(0, 0, 0, 255, 0, 0, 90, 255, 0, 0, 0, 255, 0, 0, 29, 255)
Icon 1 1 @(0, 0, 0, 0)
Icon 2 1 @(20, 20, 20, 0, 30, 30, 30, 0)      # no alpha at all, and dark
Icon 2 1 @(20, 120, 220, 0, 250, 240, 230, 0) # no alpha at all, and not
$script:lcg = [uint32]77
foreach ($round in 1..60) {
  $w = 1 + (Below 6); $h = 1 + (Below 6); $kind = Below 5
  Icon $w $h @(for ($i = 0; $i -lt $w * $h; $i++) {
    $a = switch (Below 4) { 0 { 0 } 1 { 255 } default { Below 256 } }
    switch ($kind) {
      0 { Below 256; Below 256; Below 256; $a }                                        # anything, also more colour than there can be
      1 { Below ($a + 1); Below ($a + 1); Below ($a + 1); $a }                         # as Windows makes them
      2 { $g = [int][Math]::Floor((Below 60) * $a / 255); $g; $g; $g; $a }             # a dark glyph
      3 { Below 256; Below 256; Below 256; 0 }                                         # no alpha
      4 { $g = 40 + (Below 40); $g; $g + (Below 30); $g + (Below 30); 200 + (Below 56) } # close to the limits
    }
  })
}
$all = New-Object byte[] 262144
for ($i = 0; $i -lt 65536; $i++) { $c = $i -band 255; $all[4 * $i] = $c; $all[4 * $i + 1] = 255 - $c; $all[4 * $i + 2] = ($c * 7) -band 255; $all[4 * $i + 3] = $i -shr 8 }
$hash = [Numerics.BigInteger]::Parse('14695981039346656037'); $prime = [Numerics.BigInteger]1099511628211; $mask = [Numerics.BigInteger]::Pow(2, 64) - 1
foreach ($b in (Save-Icon 256 256 $all)) { $hash = (($hash -bxor [Numerics.BigInteger]$b) * $prime) -band $mask }
Say (Row every ([uint64]$hash).ToString('x16'))

# ---------- session ----------

# The script's Start menu. It hides the real New-Object from the script, which makes nothing else with it.
$shell = {
  function New-Object([string]$ComObject) {
    if ($ComObject -ne 'Shell.Application') { throw "harness: another object: $ComObject" }
    $menu = @(); foreach ($line in $fake::Did) { $w = $line -split "`t"; if ($w[0] -eq 'apps') { $menu = @() } elseif ($w[0] -eq 'app') { $menu += , $w } }
    $items = @(foreach ($w in $menu) {
      $item = [pscustomobject]@{ Path = $w[1]; Name = $w[2]; Target = $w[3] }
      $item | Add-Member ScriptMethod ExtendedProperty { param($name)
        if ($name -ne 'System.Link.TargetParsingPath') { throw "harness: another property: $name" }
        if ($this.Target -eq '!') { throw 'made up: it can''t be asked' }
        if ($this.Target -eq '') { return $null }
        $this.Target
      }
      $item
    })
    $folder = [pscustomobject]@{ List = $items } | Add-Member ScriptMethod Items { , $this.List } -PassThru
    [pscustomobject]@{ Folder = $folder } | Add-Member ScriptMethod NameSpace { param($name) if ($name -ne 'shell:AppsFolder') { throw "harness: another folder: $name" }; $this.Folder } -PassThru
  }
}
# What the script writes goes in between what it was given and what it did.
Add-Type -TypeDefinition @'
public class Catcher : System.IO.StringWriter {
  readonly System.Collections.Generic.List<string> to;
  public Catcher(System.Collections.Generic.List<string> to) { this.to = to; }
  public override void WriteLine(string line) { to.Add("say\t" + line); }
}
'@
function Session([string]$name, [string[]]$steps) {
  Say (Row session $name)
  $fake::Clear()
  foreach ($step in $steps) { $fake::Todo.Enqueue($step) }
  $console = [Console]::Out
  [Console]::SetOut((New-Object Catcher (, $fake::Did)))
  try { With-Places $places { . $shell; & $body } } finally { [Console]::SetOut($console) }
  Say $fake::Did
}
function Line($command) { Row line ($command | ConvertTo-Json -Compress) }
function Raw([string]$text) { Row line $text }
function Window([int]$handle, [int]$process, [string]$aumid = '', [int]$visible = 1, [int]$owner = 0, [string]$style = '0', [int]$title = 5, [string]$cloaked = '0', [int]$minimised = 0) {
  Row window $handle $visible $owner $style $title $cloaked $minimised $process $aumid
}
$menu = @('apps', (Row app 'Maker.Notes_x!App' 'Notes' ''), (Row app 'Player' "M$($ul)sik $nihon" 'C:\Apps\Player\player.exe'), (Row app '{6D809377-6AF0-444B-8957-A3773F02200E}\A B\tool.exe' 'A "B" <tool> & more' 'C:\Program Files\A B\tool.exe'),
  (Row app 'https://example.com/help' 'Help' 'https://example.com/help'), (Row app 'Microsoft.AutoGenerated.{0A1B}' 'Odd' '!'), (Row app 'Chat' 'Chat' "$local\Chat\Update.exe"), (Row app '' 'No id' 'C:\x.exe'))
$pc = @((Row process 10 'C:\Apps\Player\player.exe' ''), (Row process 11 'C:\Windows\System32\host.exe' 'Maker.Notes_x!App'), (Row process 12 "$local\Chat\app-2\chat.exe" ''), (Row process 13 'C:\Program Files\A B\TOOL.exe' ''), (Row process 14 '' ''))
$watchAll = Line @{ cmd = 'watch'; ids = @('player', 'MAKER.NOTES_X!APP', 'Chat', 'gone', 'https://example.com/help', '{6D809377-6AF0-444B-8957-A3773F02200E}\a b\tool.exe') }

Session 'apps' ($menu + @((Line @{ cmd = 'apps' }), 'tick', 'apps', (Row app 'Only' 'Only one' ''), (Line @{ cmd = 'apps' }), 'apps', (Line @{ cmd = 'apps' })))
Session 'running' ($menu + $pc + @('tick', $watchAll, 'tick', (Window 1 10), 'tick', 'tick', (Window 2 11), (Window 3 12), (Window 4 13), 'tick', 'tick', $watchAll, (Line @{ cmd = 'nope' }), 'windows', (Window 4 13), (Window 3 12), (Window 2 11), (Window 1 10), 'tick',
  'windows', 'tick', 'tick', (Line @{ cmd = 'watch'; ids = @() }), (Window 1 10), 'tick', (Line @{ cmd = 'watch'; ids = @('Player') }), (Line @{ cmd = 'watch'; ids = @('Player', 'player', 'Player') }), (Line @{ cmd = 'watch'; ids = @('gone') }), 'tick', (Line @{ cmd = 'watch'; ids = 'Player' }), (Raw '{"cmd":"watch","ids":[""]}')))
Session 'menu-changes' ($menu + $pc + @((Window 1 10), (Line @{ cmd = 'watch'; ids = @('Player', 'New') }), 'apps', (Row app 'New' 'New' 'C:\Apps\Player\new.exe'), 'tick', (Line @{ cmd = 'apps' }), 'tick', 'apps', (Line @{ cmd = 'apps' }), 'tick',
  'apps', (Row app 'Player' 'First' 'C:\none\x.exe'), (Row app 'PLAYER' 'Second' 'C:\Apps\Player\player.exe'), 'tick', (Line @{ cmd = 'launch'; id = 'player' })))
Session 'which-windows-count' ($menu + $pc + @((Line @{ cmd = 'watch'; ids = @('Player', 'Maker.Notes_x!App', 'Chat') }),
  (Window 1 10 -visible 0), 'tick', 'windows', (Window 1 10 -owner 9), 'tick', 'windows', (Window 1 10 -style '80'), 'tick', 'windows', (Window 1 10 -style '40188'), 'tick', 'windows', (Window 1 10 -title 0), 'tick', 'windows', (Window 1 10 -cloaked '2'), 'tick',
  'windows', (Window 1 10 -cloaked '-'), 'tick', 'windows', (Window 1 10 -style '40100'), 'tick', 'windows', (Window 1 10 -minimised 1), 'tick',
  'windows', (Window 1 99), 'tick', 'windows', (Window 1 99 'player'), 'tick', 'windows', (Window 1 14 '-'), 'tick', 'windows', (Window 1 11 '-'), 'tick', 'windows', (Window 1 11 'Chat'), 'tick', 'windows', (Window 1 10 'Maker.Notes_x!App'), (Window 2 10), 'tick'))
Session 'launch' ($menu + $pc + @((Line @{ cmd = 'launch'; id = 'PLAYER' }), (Window 1 10), (Line @{ cmd = 'launch'; id = 'Player' }), (Window 7 10 -minimised 1), 'windows', (Window 7 10 -minimised 1), (Window 1 10), (Line @{ cmd = 'launch'; id = 'Player' }), (Line @{ cmd = 'launch'; id = 'Player' }),
  (Line @{ cmd = 'launch'; id = '{6d809377-6af0-444b-8957-a3773f02200e}\A B\tool.exe' }), (Line @{ cmd = 'launch'; id = 'https://example.com/help' }), (Line @{ cmd = 'launch'; id = 'C:\Windows\System32\cmd.exe' }), (Line @{ cmd = 'launch'; id = '' }), (Line @{ cmd = 'launch'; id = 'Microsoft.AutoGenerated.{0A1B}' })))
Session 'launch-while-watching' ($menu + $pc + @($watchAll, (Line @{ cmd = 'launch'; id = 'Chat' }), 'tick', (Window 3 12), 'tick', (Line @{ cmd = 'launch'; id = 'Chat' }), (Line @{ cmd = 'launch'; id = 'gone' }), 'tick', (Raw '{"cmd":"launch"}'), 'tick'))
Session 'icon' (@((Row image 'Player' '0' 2 1 '0a0a0a80ffffffff'), (Row image 'dark one' '0' 1 2 '0000000014141480'), (Row image 'none' '80004005' 1 1 '00000000')) + $menu + @(
  (Line @{ cmd = 'icon'; id = 'Player'; out = 'C:\icons\a.png' }), (Line @{ cmd = 'icon'; id = 'dark one'; out = "C:\$u\$nihon\b.png" }), (Line @{ cmd = 'icon'; id = 'gone'; out = 'C:\icons\c.png' }), (Line @{ cmd = 'icon'; id = 'none'; out = 'C:\icons\d.png' }),
  (Line @{ cmd = 'watch'; ids = @('Player') }), (Line @{ cmd = 'icon'; id = 'Player'; out = 'C:\icons\a.png' })))
Session 'odd-lines' ($menu + @((Raw ''), (Raw '   '), (Raw 'hello'), (Raw '{"cmd":"apps"'), (Raw '{}'), (Raw '5'), (Raw 'null'), (Raw '"apps"'), (Raw '[]'), (Raw '{"cmd":null}'), (Raw '{"cmd":5}'), (Raw '{"cmd":"APPS"}'), (Raw '{"CMD":"Launch","Id":"GONE"}'),
  (Raw '{"cmd":"apps","cmd":"nope"}'), (Raw '{"cmd":"launch","id":7}'), (Raw ' { "x" : [ { "y" : 1.5e3 } , true ] , "cmd" : "launch" , "id" : "\u0050layer" } '), (Raw '{"cmd":"app"}'), (Raw '{"cmd":"apps "}')))

# Any order of events.
$script:lcg = [uint32]4242
foreach ($round in 1..30) {
  $steps = New-Object System.Collections.Generic.List[string]
  $steps.AddRange([string[]]($menu + $pc))
  foreach ($n in 1..30) {
    switch (Below 10) {
      { $_ -le 2 } { $steps.Add('windows'); foreach ($w in 0..(Below 4)) { if (Below 4) { $steps.Add((Window ($w + 1) (10 + (Below 6)) $(Pick @('', '', '', '-', 'chat', 'Maker.Notes_x!App')) -visible $(if (Below 8) { 1 } else { 0 }) -cloaked $(if (Below 8) { '0' } else { '1' }) -minimised $(if (Below 4) { 0 } else { 1 }))) } } }
      3 { $steps.Add((Line @{ cmd = 'watch'; ids = @(foreach ($i in 0..(Below 4)) { Pick @('Player', 'player', 'Chat', 'Maker.Notes_x!App', 'gone', '{6D809377-6AF0-444B-8957-A3773F02200E}\A B\tool.exe') }) })) }
      4 { $steps.Add((Line @{ cmd = 'launch'; id = (Pick @('Player', 'CHAT', 'Maker.Notes_x!App', 'gone')) })) }
      5 { if ((Below 3) -eq 0) { $steps.Add((Line @{ cmd = 'watch'; ids = @() })) } }
      6 { $steps.Add((Line @{ cmd = (Pick @('nope', 'icon')); id = 'gone'; out = 'C:\icons\x.png' })) }
      default { $steps.Add('tick') }
    }
  }
  $steps.Add('tick')
  Session "any-$round" $steps
}

if ($errors) { throw "The script has errors: $errors" }
$outPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
[IO.File]::WriteAllText($outPath, ($lines -join "`n") + "`n", (New-Object Text.UTF8Encoding $false))
"Wrote $($lines.Count) lines to $outPath"
