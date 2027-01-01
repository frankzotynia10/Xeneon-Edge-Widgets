# Makes the test vectors for edge-native's Deck key sender (src/deck.rs, src/battery.rs) from the two files it replaces:
# edge-dashboard/battery.cs and the C# inside edge-dashboard/deck-keys.ps1.
# Nothing of their logic is written out again here. Both sources are compiled as they are, except that every place
# where they touch the PC is pointed at a stand-in (the text is changed in memory; the files are not):
#   battery.cs     the registry, CreateFile, the HID calls, the report channel (class Chan), the Bluetooth device list
#                  and the 60 ms sleep
#   deck-keys.ps1  SendInput, MapVirtualKey, the window calls, PostMessage, process names, Thread.Sleep, stdin, and the
#                  audio devices (its own COM interfaces, implemented by stand-ins)
# Each change must match the source exactly once, or the harness stops: a source that changed has to be looked at.
# Then the scripts' own code runs on made-up PCs: Batteries.Scan() with made-up mice, keyboards and receivers, and
# DeckKeys.Run()'s own command loop with made-up lines from stdin. What it asks of the PC, and what it prints, is
# written down. The Rust tests play the same made-up PCs to edge-native and expect the same, call for call.
# Nothing here presses a key, changes a volume, turns a screen off or writes to a device: none of those calls is left.
# Run it with Windows PowerShell 5.1 (powershell.exe), which is what the dashboard runs deck-keys.ps1 with:
#   powershell.exe -NoProfile -ExecutionPolicy Bypass -File edge-native\tools\deck-golden.ps1
# It writes edge-native\testdata\deck-golden.txt. Run twice, it writes the same file.
param(
  [string]$Script = (Join-Path $PSScriptRoot '..\..\edge-dashboard\deck-keys.ps1'),
  [string]$Battery = (Join-Path $PSScriptRoot '..\..\edge-dashboard\battery.cs'),
  [string]$Out = (Join-Path $PSScriptRoot '..\testdata\deck-golden.txt')
)
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -ne 5) { throw 'Run this with Windows PowerShell 5.1 (powershell.exe): that is what the dashboard runs deck-keys.ps1 with.' }
if (-not [Environment]::Is64BitProcess) { throw 'Run this with the 64-bit powershell.exe.' }

# ---------- changing the sources ----------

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
    $ret = $m.Groups['ret'].Value
    $return = if ($ret -eq 'void') { '' } else { 'return ' }
    $source = $source.Remove($m.Index, $m.Length).Insert($m.Index, "static $ret $name($($m.Groups['params'].Value)) { ${return}Fake.$name($passed); }")
  }
  $source
}

# Puts the stand-ins inside the source's own class, before its last brace: there they may use its private parts.
function Add-Inside([string]$source, [string]$inside) {
  $at = $source.LastIndexOf('}')
  $source.Insert($at, $inside + "`n")
}

# ---------- battery.cs ----------

$batterySource = [IO.File]::ReadAllText($Battery)
$batterySource = Use-Fakes $batterySource @('HidD_SetFeature', 'HidD_GetFeature', 'HidD_GetProductString', 'HidD_GetPreparsedData', 'HidD_FreePreparsedData', 'HidP_GetCaps',
  'CreateFile', 'SetupDiGetClassDevs', 'SetupDiEnumDeviceInfo', 'SetupDiGetDevicePropertyW', 'SetupDiGetDeviceInstanceId', 'SetupDiDestroyDeviceInfoList')
$batterySource = Swap $batterySource 'Registry.LocalMachine.OpenSubKey(' 'Fake.Root.OpenSubKey('
$batterySource = Swap $batterySource 'using (RegistryKey ' 'using (Fake.Key ' 2
$batterySource = Swap $batterySource 'Thread.Sleep(60);' 'Fake.Sleep(60);'
$chan = [regex]::Matches($batterySource, '(?s)  class Chan : IDisposable \{.*?\r?\n  \}')
if ($chan.Count -ne 1) { throw 'Expected one class Chan in battery.cs.' }
$batterySource = $batterySource.Remove($chan[0].Index, $chan[0].Length).Insert($chan[0].Index, @'
  // The harness's stand-in for the report channel: what is written goes to the made-up device, and a read gives
  // its next report, or nothing (as after the time limit) when it has none.
  class Chan : IDisposable {
    readonly Fake.Dev dev; readonly long id; readonly int len;
    public Chan(SafeFileHandle h, int inLen) { id = h.DangerousGetHandle().ToInt64(); dev = Fake.Open[id]; len = inLen; Fake.Note("channel " + id + " " + inLen); }
    public void Write(byte[] b) {
      Fake.Note("write " + id + " " + Fake.Hex(b) + " " + (dev.WriteOk ? "1" : "0"));
      if (!dev.WriteOk) throw new IOException("The device is not connected.");
      dev.Written(dev, (byte[])b.Clone());
    }
    public byte[] Read(int ms) {
      if (ms < 1) throw new Exception("harness: a read with a time limit of " + ms);
      if (dev.Reports.Count == 0) { Fake.Note("read " + id + " -"); return null; }
      byte[] r = dev.Reports.Dequeue(), buf = new byte[len];
      Array.Copy(r, buf, Math.Min(r.Length, len));
      Fake.Note("read " + id + " " + Fake.Hex(buf));
      return buf;
    }
    public void Dispose() { }
  }
'@)

$batteryInside = @'
  // ---------- the harness's made-up PC ----------
  static class Fake {
    public static readonly List<string> Log = new List<string>();
    public static bool Recording = true;
    public static void Note(string s) { if (Recording) Log.Add(s); }
    // Bytes and text are written in hex after "=", so that an empty one still is a word.
    public static string Hex(byte[] b) { StringBuilder s = new StringBuilder("="); foreach (byte x in b) s.Append(x.ToString("x2")); return s.ToString(); }
    public static string Hex(string t) { StringBuilder s = new StringBuilder("="); foreach (char c in t) s.Append(((int)c).ToString("x4")); return s.ToString(); }
    public static byte[] Bytes(string hex) { byte[] b = new byte[hex.Length / 2]; for (int i = 0; i < b.Length; i++) b[i] = Convert.ToByte(hex.Substring(i * 2, 2), 16); return b; }

    public const string Hid = @"SYSTEM\CurrentControlSet\Enum\HID";
    // Registry keys: path -> the names of its sub keys. A key that is not here, or has null, can't be opened.
    public static readonly Dictionary<string, List<string>> Keys = new Dictionary<string, List<string>>();
    public class Key : IDisposable {
      public string Path;
      public Key OpenSubKey(string name) {
        string p = Path == null ? name : Path + "\\" + name;
        List<string> names;
        if (!Keys.TryGetValue(p, out names) || names == null) { Note("keys " + p + " !"); return null; }
        Key k = new Key(); k.Path = p; return k;
      }
      public string[] GetSubKeyNames() {
        List<string> names = Keys[Path];
        Note("keys " + Path + " " + names.Count + (names.Count > 0 ? " " + string.Join(" ", names.ToArray()) : ""));
        return names.ToArray();
      }
      public void Dispose() { }
    }
    public static readonly Key Root = new Key();

    public class Dev {
      public string Path, Product = "";
      public bool Rw = true, Ro = true, CapsOk = true, WriteOk = true;
      public ushort Usage, Page, InLen, OutLen, FeatLen;
      public Func<byte[], bool> SetFeature = delegate { return false; };
      public Func<byte[], bool> GetFeature = delegate { return false; };
      public Action<Dev, byte[]> Written = delegate { };
      public readonly Queue<byte[]> Reports = new Queue<byte[]>();
    }
    public static readonly Dictionary<string, Dev> Devices = new Dictionary<string, Dev>();
    public static readonly Dictionary<long, Dev> Open = new Dictionary<long, Dev>();
    static long handles;

    public class Bt { public int Level; public string Name, Instance; }
    public static readonly List<Bt> Bluetooth = new List<Bt>();
    public static bool BluetoothThere = true;

    public static void Clear() {
      Keys.Clear(); Keys[Hid] = new List<string>(); Devices.Clear(); Bluetooth.Clear(); BluetoothThere = true;
    }
    // A scan starts with no device open, so its handles count from 1.
    public static void NewScan() { Log.Clear(); Open.Clear(); handles = 0; }

    public static SafeFileHandle CreateFile(string p, uint access, uint share, IntPtr sa, uint disp, uint flags, IntPtr t) {
      if (sa != IntPtr.Zero || t != IntPtr.Zero) throw new Exception("harness: CreateFile with security attributes or a template");
      Dev d; bool ok = Devices.TryGetValue(p, out d) && (access == 0 ? d.Ro : d.Rw);
      long h = ok ? ++handles : 0;
      if (ok) Open[h] = d;
      Note(string.Format("open {0} {1:x} {2} {3} {4:x} {5}", p, access, share, disp, flags, ok ? h.ToString() : "!"));
      return new SafeFileHandle(ok ? new IntPtr(h) : new IntPtr(-1), false);
    }
    static long Id(SafeFileHandle h) { return h.DangerousGetHandle().ToInt64(); }
    public static bool HidD_SetFeature(SafeFileHandle h, byte[] b, int n) {
      if (n != b.Length) throw new Exception("harness: SetFeature with a length that is not the buffer's");
      bool ok = Open[Id(h)].SetFeature((byte[])b.Clone());
      Note("setfeature " + Id(h) + " " + Hex(b) + " " + (ok ? "1" : "0"));
      return ok;
    }
    public static bool HidD_GetFeature(SafeFileHandle h, byte[] b, int n) {
      if (n != b.Length) throw new Exception("harness: GetFeature with a length that is not the buffer's");
      string asked = Hex(b);
      bool ok = Open[Id(h)].GetFeature(b);
      Note("getfeature " + Id(h) + " " + asked + " " + (ok ? Hex(b) : "!"));
      return ok;
    }
    public static bool HidD_GetProductString(SafeFileHandle h, StringBuilder b, int n) {
      Dev d = Open[Id(h)];
      Note("product " + Id(h) + " " + n + " " + (d.Product == null ? "!" : Hex(d.Product)));
      if (d.Product == null) return false;
      b.Append(d.Product); return true;
    }
    public static bool HidD_GetPreparsedData(SafeFileHandle h, out IntPtr p) {
      p = IntPtr.Zero;
      if (!Open[Id(h)].CapsOk) { Note("caps " + Id(h) + " !"); return false; }
      p = new IntPtr(Id(h)); return true;
    }
    public static int HidP_GetCaps(IntPtr p, out CAPS c) {
      Dev d = Open[p.ToInt64()];
      c = new CAPS(); c.Usage = d.Usage; c.UsagePage = d.Page; c.InLen = d.InLen; c.OutLen = d.OutLen; c.FeatLen = d.FeatLen;
      Note(string.Format("caps {0} {1:x} {2:x} {3} {4} {5}", p.ToInt64(), d.Usage, d.Page, d.InLen, d.OutLen, d.FeatLen));
      return 0x00110000;
    }
    public static bool HidD_FreePreparsedData(IntPtr p) { return true; }
    public static void Sleep(int ms) { Note("sleep " + ms); }

    // The Bluetooth list is written down whole, when it is asked for: the devices that have a battery level, with
    // the name as the script decodes it (NUL at the end included) and the device's id.
    public static IntPtr SetupDiGetClassDevs(IntPtr cls, string enumerator, IntPtr hwnd, uint flags) {
      if (cls != IntPtr.Zero || hwnd != IntPtr.Zero) throw new Exception("harness: SetupDiGetClassDevs with a class or a window");
      if (!BluetoothThere) { Note("bluetooth " + enumerator + " " + flags + " !"); return new IntPtr(-1); }
      List<Bt> with = Bluetooth.FindAll(delegate(Bt b) { return b.Level >= 0; });
      Note("bluetooth " + enumerator + " " + flags + " " + with.Count);
      foreach (Bt b in with) Note("btdevice " + b.Level + " " + (b.Name == null ? "!" : Hex(b.Name + "\0")) + " " + Hex(b.Instance));
      return new IntPtr(1);
    }
    public static bool SetupDiEnumDeviceInfo(IntPtr set, uint i, ref SP_DEVINFO_DATA d) {
      if (d.cbSize != (uint)Marshal.SizeOf(typeof(SP_DEVINFO_DATA))) throw new Exception("harness: SP_DEVINFO_DATA without its size");
      if (i >= Bluetooth.Count) return false;
      d.DevInst = i; return true;
    }
    public static bool SetupDiGetDevicePropertyW(IntPtr set, ref SP_DEVINFO_DATA d, ref DEVPROPKEY key, out uint type, byte[] buf, uint size, out uint req, uint flags) {
      Bt b = Bluetooth[(int)d.DevInst]; type = 0; req = 0;
      if (size != buf.Length || flags != 0) throw new Exception("harness: SetupDiGetDevicePropertyW with a size that is not the buffer's");
      if (key.fmtid == new Guid("104EA319-6EE2-4701-BD47-8DDBF425BBE5") && key.pid == 2) {
        if (b.Level < 0 || size != 4) return false;
        buf[0] = (byte)b.Level; req = 1; return true;
      }
      if (key.fmtid == new Guid("a45c254e-df1c-4efd-8020-67d146a850e0") && key.pid == 14) {
        if (b.Name == null || size != 512) return false;
        byte[] text = Encoding.Unicode.GetBytes(b.Name + "\0");
        Array.Copy(text, buf, text.Length); req = (uint)text.Length; return true;
      }
      throw new Exception("harness: an unknown device property was asked for");
    }
    public static bool SetupDiGetDeviceInstanceId(IntPtr set, ref SP_DEVINFO_DATA d, StringBuilder id, int size, out int req) {
      if (size != 512) throw new Exception("harness: SetupDiGetDeviceInstanceId with another size");
      string instance = Bluetooth[(int)d.DevInst].Instance;
      id.Append(instance); req = instance.Length + 1; return true;
    }
    public static bool SetupDiDestroyDeviceInfoList(IntPtr set) { return true; }

    public static Dictionary<string, string> Spec(string spec) {
      Dictionary<string, string> d = new Dictionary<string, string>();
      foreach (string part in spec.Split(new[] { ';' }, StringSplitOptions.RemoveEmptyEntries)) { int eq = part.IndexOf('='); d[eq < 0 ? part : part.Substring(0, eq)] = eq < 0 ? "1" : part.Substring(eq + 1); }
      return d;
    }
    public static int Num(Dictionary<string, string> d, string key, int or) { string v; return d.TryGetValue(key, out v) ? Convert.ToInt32(v, 16) : or; }
  }

  // ---------- what the harness calls ----------
  public static class Ref {
    // A new made-up PC, and the script's own memory of devices forgotten.
    public static void Reset() { Fake.Clear(); seen.Clear(); razerPath.Clear(); forgot = true; }
    static bool forgot = true;
    // A new made-up PC; what the script remembers stays.
    public static void Unplug() { Fake.Clear(); }

    // One interface under Enum\HID. Gives its device path.
    public static string Key(string key, string instance) {
      if (!Fake.Keys[Fake.Hid].Contains(key)) { Fake.Keys[Fake.Hid].Add(key); Fake.Keys[Fake.Hid + "\\" + key] = new List<string>(); }
      Fake.Keys[Fake.Hid + "\\" + key].Add(instance);
      return @"\\?\HID#" + key + "#" + instance + "#{4d1e55b2-f16f-11cf-88cb-001111000030}";
    }
    public static void NoHidKey() { Fake.Keys.Remove(Fake.Hid); }
    public static void LockKey(string key) { Fake.Keys[Fake.Hid + "\\" + key] = null; }

    // page, usage (hex); in, out, feat (decimal); product (absent = none to read); rw=0, ro=0, caps=0, write=0
    public static void Device(string path, string spec) {
      Dictionary<string, string> s = Fake.Spec(spec);
      Fake.Dev d = new Fake.Dev(); d.Path = path; Fake.Devices[path] = d;
      d.Page = (ushort)Fake.Num(s, "page", 0); d.Usage = (ushort)Fake.Num(s, "usage", 0);
      d.InLen = s.ContainsKey("in") ? ushort.Parse(s["in"]) : (ushort)0; d.OutLen = s.ContainsKey("out") ? ushort.Parse(s["out"]) : (ushort)0;
      d.FeatLen = s.ContainsKey("feat") ? ushort.Parse(s["feat"]) : (ushort)0;
      d.Product = s.ContainsKey("product") ? s["product"] : null;
      d.Rw = Fake.Num(s, "rw", 1) != 0; d.Ro = Fake.Num(s, "ro", 1) != 0; d.CapsOk = Fake.Num(s, "caps", 1) != 0; d.WriteOk = Fake.Num(s, "write", 1) != 0;
    }
    public static void Report(string path, string hex) { Fake.Devices[path].Reports.Enqueue(Fake.Bytes(hex)); }

    // A Razer control interface. tid: the transaction id it answers to (absent = any); status, level, charging,
    // chargingstatus: what it answers; other=XX: the status for another transaction id (absent = it answers with
    // zeros); set=0 / get=0: SetFeature / GetFeature fails; echo=0: the answer does not repeat the question.
    public static void Razer(string path, string spec) {
      Dictionary<string, string> s = Fake.Spec(spec);
      Fake.Dev d = Fake.Devices[path];
      int tid = Fake.Num(s, "tid", -1), other = Fake.Num(s, "other", -1);
      byte[] last = null;
      d.SetFeature = delegate(byte[] b) { if (Fake.Num(s, "set", 1) == 0) return false; last = b; return true; };
      d.GetFeature = delegate(byte[] r) {
        if (Fake.Num(s, "get", 1) == 0) return false;
        Array.Clear(r, 0, r.Length);
        if (last == null) return true;
        bool mine = tid < 0 || last[2] == tid;
        if (!mine && other < 0) return true;
        Array.Copy(last, r, Math.Min(last.Length, r.Length));
        bool charging = last[8] == 0x84;
        r[1] = (byte)(mine ? Fake.Num(s, charging ? "chargingstatus" : "status", Fake.Num(s, "status", 2)) : other);
        r[10] = (byte)Fake.Num(s, charging ? "charging" : "level", 0);
        if (Fake.Num(s, "echo", 1) == 0) { r[7] = 0; r[8] = 0; }
        return true;
      };
    }

    // One device on a HID++ channel. dev: FF, or a receiver's slot; features: id:index,...; unified=level,flags,status;
    // status=level,next,status; voltage=hi,lo,flags (all hex; or "error", or "silent"); name: what feature 0005 tells;
    // namelen: the length it claims (hex); noise=N: N other reports come before each answer; root=silent.
    public static void Hidpp(string path, string spec) {
      Dictionary<string, string> s = Fake.Spec(spec);
      Fake.Dev d = Fake.Devices[path];
      byte dev = (byte)Fake.Num(s, "dev", 0xFF);
      Dictionary<byte, int> features = new Dictionary<byte, int>();
      if (s.ContainsKey("features")) foreach (string f in s["features"].Split(',')) features[Convert.ToByte(f.Split(':')[1], 16)] = Convert.ToInt32(f.Split(':')[0], 16);
      Action<Fake.Dev, byte[]> before = d.Written;
      d.Written = delegate(Fake.Dev self, byte[] q) {
        before(self, q);
        if (q[1] != dev) return;
        byte[] a = new byte[20]; a[0] = 0x11; a[1] = dev; a[2] = q[2]; a[3] = q[3];
        string how = null;
        if (q[2] == 0) {
          if (s.ContainsKey("root")) return;
          int id = (q[4] << 8) | q[5];
          foreach (KeyValuePair<byte, int> f in features) if (f.Value == id) a[4] = f.Key;
        } else {
          int id; if (!features.TryGetValue(q[2], out id)) id = -1;
          int fn = q[3] >> 4;
          if (id == 0x1004 && fn == 1) how = s.ContainsKey("unified") ? s["unified"] : "error";
          else if (id == 0x1000 && fn == 0) how = s.ContainsKey("status") ? s["status"] : "error";
          else if (id == 0x1001 && fn == 0) how = s.ContainsKey("voltage") ? s["voltage"] : "error";
          else if (id == 0x0005 && s.ContainsKey("name") && s["name"] != "silent" && s["name"] != "error") {
            string name = s["name"];
            if (fn == 0) a[4] = (byte)Fake.Num(s, "namelen", name.Length);
            else if (fn == 1) for (int i = 0; i < 16 && q[4] + i < name.Length; i++) a[4 + i] = (byte)name[q[4] + i];
            else how = "error";
          } else how = id == 0x0005 && s.ContainsKey("name") ? s["name"] : "error";
          if (how == "silent") return;
          if (how == "error") { a[2] = 0xFF; a[3] = q[2]; a[4] = q[3]; a[5] = 0x02; }
          else if (how != null) { string[] v = how.Split(','); for (int i = 0; i < v.Length; i++) a[4 + i] = Convert.ToByte(v[i], 16); }
        }
        // Reports that are not the answer: another device's, another program's, another feature's, a short report,
        // and an error for another feature.
        for (int n = 0; n < Fake.Num(s, "noise", 0); n++) {
          byte[] x = new byte[20]; x[0] = 0x11; x[1] = dev; x[2] = q[2]; x[3] = q[3]; x[4] = 0xEE;
          switch (n % 5) {
            case 0: x[1] = (byte)(dev == 0xFF ? 1 : dev + 1); break;
            case 1: x[3] = (byte)((q[3] & 0xF0) | 0x01); break;
            case 2: x[2] = (byte)(q[2] + 1); break;
            case 3: x[0] = 0x10; break;
            case 4: x[2] = 0xFF; x[3] = (byte)(q[2] + 1); break;
          }
          self.Reports.Enqueue(x);
        }
        self.Reports.Enqueue(a);
      };
    }

    // A Pulsar receiver. level, charging (hex); badsum; silent; noise=N; or reply=<17 bytes in hex>, as it is.
    public static void Pulsar(string path, string spec) {
      Dictionary<string, string> s = Fake.Spec(spec);
      Fake.Devices[path].Written = delegate(Fake.Dev self, byte[] q) {
        for (int n = 0; n < Fake.Num(s, "noise", 0); n++) { byte[] x = new byte[17]; x[0] = (byte)(n % 2 == 0 ? 0x08 : 0x09); x[1] = (byte)(n % 2 == 0 ? 0x05 : 0x04); x[6] = 0x63; self.Reports.Enqueue(x); }
        if (s.ContainsKey("silent")) return;
        if (s.ContainsKey("reply")) { self.Reports.Enqueue(Fake.Bytes(s["reply"])); return; }
        byte[] a = new byte[17]; a[0] = 0x08; a[1] = 0x04; a[6] = (byte)Fake.Num(s, "level", 0); a[7] = (byte)Fake.Num(s, "charging", 0);
        int sum = 0; for (int i = 0; i < 16; i++) sum += a[i];
        a[16] = (byte)((0x55 - sum + (s.ContainsKey("badsum") ? 1 : 0)) & 0xFF);
        self.Reports.Enqueue(a);
      };
    }

    // A Bluetooth LE device. level -1: Windows has no battery level for it. name null: it has no name.
    public static void Bluetooth(int level, string name, string instance) { Fake.Bt b = new Fake.Bt(); b.Level = level; b.Name = name; b.Instance = instance; Fake.Bluetooth.Add(b); }
    public static void NoBluetooth() { Fake.BluetoothThere = false; }

    // The script's Scan(), and everything it asked of the PC on the way.
    public static string[] Scan(string label) {
      Fake.NewScan(); Fake.Recording = true;
      string line = Batteries.Scan();
      List<string> lines = new List<string>();
      if (forgot) lines.Add("forget");
      forgot = false;
      lines.Add("scan " + label); lines.AddRange(Fake.Log); lines.Add("result [" + line + "]");
      return lines.ToArray();
    }
    static string Quiet() { Fake.NewScan(); Fake.Recording = false; try { return Batteries.Scan(); } finally { Fake.Recording = true; } }
    // What one scan makes of one device: "<level or -> <charging>".
    static string One() { string[] f = Quiet().Substring(5).Split('|'); return f[1] + " " + f[2]; }

    public static int Volts(int mv) { return FromVolts(mv); }
    // The level the script gives for a Razer battery byte.
    public static string RazerLevel(int raw) {
      Reset(); string p = Key("VID_1532&PID_00B7&MI_00", "1"); Device(p, "product=Razer"); Razer(p, "level=" + raw.ToString("x"));
      return One();
    }
    // The report the script writes for a Razer question, taken from its own RazerAsk.
    public static string RazerRequest(int tid, int cls, int cmd) {
      Reset(); string p = Key("VID_1532&PID_00B7&MI_00", "1"); Device(p, "product=Razer");
      byte[] got = null; Fake.Devices[p].SetFeature = delegate(byte[] b) { got = b; return false; };
      Fake.NewScan(); Fake.Recording = false;
      bool echoed = false;
      using (SafeFileHandle h = Batteries.Open(p, false)) RazerAsk(h, (byte)tid, (byte)cls, (byte)cmd, ref echoed);
      Fake.Recording = true;
      return Fake.Hex(got);
    }
    // The report the script writes for a HID++ question, taken from its own Hpp.
    public static string HidppRequest(int dev, int feat, int fn, string args) {
      Reset(); string p = Key("VID_046D&PID_C547&MI_02&Col02", "1"); Device(p, "page=ff00;usage=2;in=20;out=20");
      byte[] got = null; Fake.Devices[p].Written = delegate(Fake.Dev d, byte[] b) { got = b; };
      Fake.NewScan(); Fake.Recording = false;
      using (Chan ch = new Chan(Batteries.Open(p, true), 20)) Hpp(ch, (byte)dev, (byte)feat, (byte)fn, Fake.Bytes(args));
      Fake.Recording = true;
      return Fake.Hex(got);
    }
    // What the script makes of a battery feature's answer. feature: 1004, 1000 or 1001; bytes: the answer's bytes 4, 5, 6.
    public static string HidppBattery(string feature, string bytes) {
      Reset(); string p = Key("VID_046D&PID_C547&MI_02&Col02", "1"); Device(p, "page=ff00;usage=2;in=20;out=20;product=x");
      byte[] b = Fake.Bytes(bytes);
      Hidpp(p, "features=" + feature + ":07;" + (feature == "1004" ? "unified" : feature == "1000" ? "status" : "voltage") + "=" + b[0].ToString("x2") + "," + b[1].ToString("x2") + "," + b[2].ToString("x2"));
      return One();
    }
    // What the script makes of a report from a Pulsar receiver: "other" (it reads on), "unreadable", or "<level> <charging>".
    public static string PulsarReply(string hex) {
      Reset(); string p = Key("VID_3554&PID_F58A&MI_01&Col05", "1"); Device(p, "page=ff02;usage=2;in=17;out=17;product=x");
      int reads = 0;
      Fake.Devices[p].Written = delegate(Fake.Dev d, byte[] b) { d.Reports.Enqueue(Fake.Bytes(hex)); d.Reports.Enqueue(new byte[17]); };
      string one = One();
      reads = 2 - Fake.Devices[p].Reports.Count;
      return reads == 2 ? "other" : one.StartsWith("-") ? "unreadable" : one;
    }
  }
'@
Add-Type -TypeDefinition (Add-Inside $batterySource $batteryInside)
$bat = [Batteries+Ref]

# ---------- deck-keys.ps1 ----------

$text = [IO.File]::ReadAllText($Script)
$found = [regex]::Match($text, "(?s)Add-Type -TypeDefinition @'\r?\n(.*?)\r?\n'@")
if (-not $found.Success) { throw "No C# source found in $Script" }
$deckSource = $found.Groups[1].Value
$deckSource = Use-Fakes $deckSource @('SendInput', 'MapVirtualKey', 'GetForegroundWindow', 'GetWindowThreadProcessId', 'GetClassName', 'GetWindowRect', 'MonitorFromWindow',
  'GetMonitorInfo', 'GetShellWindow', 'GetDesktopWindow', 'PostMessage')
$deckSource = Swap $deckSource 'Thread.Sleep(' 'Fake.Sleep(' 5
$deckSource = Swap $deckSource 'Console.In.ReadLine()' 'Fake.ReadLine()'
$deckSource = Swap $deckSource 'Environment.Exit(0);' 'return;'
# Run() then ends when the made-up stdin does, before it starts its other threads and its message loop.
$deckSource = Swap $deckSource 'reader.IsBackground = true; reader.Start();' 'reader.IsBackground = true; reader.Start(); reader.Join(); if (Fake.Harness) return;'
$deckSource = Swap $deckSource 'ThreadPool.QueueUserWorkItem(_ => ReportBatteries());' 'Fake.Note("batteries");'
$deckSource = Swap $deckSource 'Process.GetProcessById((int)pid).ProcessName' 'Fake.ProcessName(pid)' 2
$deckSource = Swap $deckSource 'lock (outLock) { Console.WriteLine(s); Console.Out.Flush(); }' 'lock (outLock) { Fake.Note("out " + s); }'

$deckInside = @'
  // ---------- the harness's made-up PC ----------
  static class Fake {
    public static bool Harness = true;
    public static readonly List<string> Log = new List<string>();
    public static void Note(string s) { lock (Log) Log.Add(s); }
    public static readonly Queue<string> Input = new Queue<string>();
    public static string ReadLine() { return Input.Count > 0 ? Input.Dequeue() : null; }
    public static void Sleep(int ms) { Note("wait " + ms); }
    public static string Bits(float f) { return BitConverter.ToUInt32(BitConverter.GetBytes(f), 0).ToString("x8"); }
    public static float Float(string bits) { return BitConverter.ToSingle(BitConverter.GetBytes(Convert.ToUInt32(bits, 16)), 0); }

    // Keys. A made-up scan code for every key, and whether a key code that is no key was pressed.
    public static bool NotAKey;
    public static uint MapVirtualKey(uint code, uint type) {
      if (type != 0) throw new Exception("harness: MapVirtualKey with another type");
      if (code < 1 || code > 254) NotAKey = true;
      return (code * 3 + 1) & 0xFFFF;
    }
    public static uint SendInput(uint n, INPUT[] inputs, int size) {
      if (n != inputs.Length || size != Marshal.SizeOf(typeof(INPUT)) || size != 40) throw new Exception("harness: SendInput with a count or size that is not the array's");
      StringBuilder s = new StringBuilder("send");
      foreach (INPUT i in inputs) {
        if (i.type != 1 || i.u.ki.time != 0 || i.u.ki.dwExtraInfo != IntPtr.Zero) throw new Exception("harness: an input that is not a plain key");
        s.Append(' ').Append(i.u.ki.wVk).Append('/').Append(i.u.ki.wScan).Append('/').Append(i.u.ki.dwFlags);
      }
      Note(s.ToString());
      return n;
    }
    public static bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l) { Note("post " + h.ToInt64() + " " + msg + " " + w.ToInt64() + " " + l.ToInt64()); return true; }

    // Processes: id -> name. One that is not here is gone. Process 0 is asked of .NET itself.
    public static readonly Dictionary<uint, string> Processes = new Dictionary<uint, string>();
    public static string ProcessName(uint pid) {
      if (pid == 0) return Process.GetProcessById(0).ProcessName;
      string name; if (!Processes.TryGetValue(pid, out name)) throw new ArgumentException("Process with an Id of " + pid + " is not running.");
      return name;
    }

    // Windows.
    public class Win { public uint Pid; public string Class; public int[] Rect, Monitor; }
    public static readonly Dictionary<long, Win> Windows = new Dictionary<long, Win>();
    public static long Front, ShellWindow, DesktopWindow;
    public static IntPtr GetForegroundWindow() { return new IntPtr(Front); }
    public static IntPtr GetShellWindow() { return new IntPtr(ShellWindow); }
    public static IntPtr GetDesktopWindow() { return new IntPtr(DesktopWindow); }
    public static uint GetWindowThreadProcessId(IntPtr h, out uint pid) { Win w; pid = Windows.TryGetValue(h.ToInt64(), out w) ? w.Pid : 0; return pid == 0 ? 0u : 1u; }
    public static int GetClassName(IntPtr h, StringBuilder sb, int max) {
      if (max != 256) throw new Exception("harness: GetClassName with another size");
      Win w; if (!Windows.TryGetValue(h.ToInt64(), out w)) return 0;
      sb.Append(w.Class); return w.Class.Length;
    }
    public static bool GetWindowRect(IntPtr h, out RECT r) {
      r = new RECT(); Win w; if (!Windows.TryGetValue(h.ToInt64(), out w) || w.Rect == null) return false;
      r.L = w.Rect[0]; r.T = w.Rect[1]; r.R = w.Rect[2]; r.B = w.Rect[3]; return true;
    }
    // A monitor is known by the window it was asked for.
    public static IntPtr MonitorFromWindow(IntPtr h, uint flags) { if (flags != 2) throw new Exception("harness: MonitorFromWindow with other flags"); return h; }
    public static bool GetMonitorInfo(IntPtr m, ref MONITORINFO mi) {
      if (mi.cbSize != 40) throw new Exception("harness: MONITORINFO without its size");
      Win w; if (!Windows.TryGetValue(m.ToInt64(), out w) || w.Monitor == null) return false;
      mi.rcMonitor.L = w.Monitor[0]; mi.rcMonitor.T = w.Monitor[1]; mi.rcMonitor.R = w.Monitor[2]; mi.rcMonitor.B = w.Monitor[3]; return true;
    }

    // The volume mixer.
    public static bool DeviceThere; public static float Level; public static bool Muted; public static string Fail = "none";
    public static readonly List<Session> Sessions = new List<Session>();
    static COMException Gone(string what) { return new COMException("harness: " + what + " failed", unchecked((int)0x88890004)); }
    public class Enumerator : IMMDeviceEnumerator {
      public int NotUsed_EnumAudioEndpoints(int dataFlow, int mask, out IntPtr devices) { throw new NotSupportedException(); }
      public int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice device) {
        if (dataFlow != 0 || role != 1) throw new Exception("harness: not the default playback device");
        if (!DeviceThere) throw new COMException("Element not found.", unchecked((int)0x80070490));
        device = new Device(); return 0;
      }
    }
    class Device : IMMDevice {
      public int Activate(ref Guid iid, int clsCtx, IntPtr p, out object o) {
        if (clsCtx != 23 || p != IntPtr.Zero) throw new Exception("harness: Activate with other arguments");
        if (iid == typeof(IAudioEndpointVolume).GUID) o = new Endpoint();
        else if (iid == typeof(IAudioSessionManager2).GUID) o = new Manager();
        else throw new Exception("harness: an unknown interface was asked for");
        return 0;
      }
    }
    class Endpoint : IAudioEndpointVolume {
      public int NotUsed_Register(IntPtr n) { throw new NotSupportedException(); }
      public int NotUsed_Unregister(IntPtr n) { throw new NotSupportedException(); }
      public int GetChannelCount(out uint c) { throw new NotSupportedException(); }
      public int SetMasterVolumeLevel(float db, ref Guid ctx) { throw new NotSupportedException(); }
      public int SetMasterVolumeLevelScalar(float level, ref Guid ctx) { if (Fail == "endpoint-set") throw Gone("SetMasterVolumeLevelScalar"); Level = level; Note("mix endpoint level " + Bits(level)); return 0; }
      public int GetMasterVolumeLevel(out float db) { throw new NotSupportedException(); }
      public int GetMasterVolumeLevelScalar(out float level) { if (Fail == "endpoint-level") throw Gone("GetMasterVolumeLevelScalar"); level = Level; return 0; }
      public int NotUsed_SetCh(uint c, float db, ref Guid ctx) { throw new NotSupportedException(); }
      public int NotUsed_SetChS(uint c, float l, ref Guid ctx) { throw new NotSupportedException(); }
      public int NotUsed_GetCh(uint c, out float db) { throw new NotSupportedException(); }
      public int NotUsed_GetChS(uint c, out float l) { throw new NotSupportedException(); }
      public int SetMute(bool mute, ref Guid ctx) { Muted = mute; Note("mix endpoint mute " + (mute ? "1" : "0")); return 0; }
      public int GetMute(out bool mute) { if (Fail == "endpoint-mute") throw Gone("GetMute"); mute = Muted; return 0; }
    }
    class Manager : IAudioSessionManager2 {
      public int NotUsed_GetAudioSessionControl(IntPtr guid, int flags, out IntPtr control) { throw new NotSupportedException(); }
      public int NotUsed_GetSimpleAudioVolume(IntPtr guid, int flags, out IntPtr volume) { throw new NotSupportedException(); }
      public int GetSessionEnumerator(out IAudioSessionEnumerator sessions) { if (Fail == "sessions") throw Gone("GetSessionEnumerator"); sessions = new SessionList(); return 0; }
    }
    class SessionList : IAudioSessionEnumerator {
      public int GetCount(out int count) { count = Sessions.Count; return 0; }
      public int GetSession(int index, out IAudioSessionControl2 session) { session = Sessions[index]; return 0; }
    }
    public class Session : IAudioSessionControl2, ISimpleAudioVolume {
      public int Index; public uint Pid; public float Volume; public bool Mute;
      public int GetState(out int state) { throw new NotSupportedException(); }
      public int NotUsed_GetDisplayName(out IntPtr n) { throw new NotSupportedException(); }
      public int NotUsed_SetDisplayName(IntPtr n, ref Guid c) { throw new NotSupportedException(); }
      public int NotUsed_GetIconPath(out IntPtr p) { throw new NotSupportedException(); }
      public int NotUsed_SetIconPath(IntPtr p, ref Guid c) { throw new NotSupportedException(); }
      public int NotUsed_GetGroupingParam(out Guid g) { throw new NotSupportedException(); }
      public int NotUsed_SetGroupingParam(ref Guid g, ref Guid c) { throw new NotSupportedException(); }
      public int NotUsed_Register(IntPtr c) { throw new NotSupportedException(); }
      public int NotUsed_Unregister(IntPtr c) { throw new NotSupportedException(); }
      public int NotUsed_GetSessionIdentifier(out IntPtr id) { throw new NotSupportedException(); }
      public int NotUsed_GetSessionInstanceIdentifier(out IntPtr id) { throw new NotSupportedException(); }
      public int GetProcessId(out uint pid) { pid = Pid; return 0; }
      public int SetMasterVolume(float level, ref Guid ctx) { Volume = level; Note("mix session " + Index + " level " + Bits(level)); return 0; }
      public int GetMasterVolume(out float level) { if (Fail == "session-level") throw Gone("GetMasterVolume"); level = Volume; return 0; }
      public int SetMute(bool mute, ref Guid ctx) { if (Fail == "session-set") throw Gone("SetMute"); Mute = mute; Note("mix session " + Index + " mute " + (mute ? "1" : "0")); return 0; }
      public int GetMute(out bool mute) { mute = Mute; return 0; }
    }

    static int[] Four(string s) { if (s == "-") return null; string[] p = s.Split(','); return new[] { int.Parse(p[0]), int.Parse(p[1]), int.Parse(p[2]), int.Parse(p[3]) }; }
    // One line about the made-up PC, as it is written to the file.
    public static void World(string line) {
      string[] w = line.Split(new[] { ' ' }, 3);
      string rest = w.Length > 2 ? w[2] : "";
      switch (w[1]) {
        case "device": DeviceThere = rest == "1"; break;
        case "endpoint": Level = Float(rest.Split(' ')[0]); Muted = rest.Split(' ')[1] == "1"; break;
        case "sessions":
          Sessions.Clear();
          foreach (string one in rest.Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries)) {
            string[] p = one.Split(':'); Session s = new Session(); s.Index = Sessions.Count; s.Pid = uint.Parse(p[0]); s.Volume = Float(p[1]); s.Mute = p[2] == "1"; Sessions.Add(s);
          }
          break;
        case "process": { string[] p = rest.Split(new[] { ' ' }, 2); if (p.Length > 1) Processes[uint.Parse(p[0])] = p[1]; else Processes.Remove(uint.Parse(p[0])); break; }
        case "fail": Fail = rest; break;
        case "foreground": Front = long.Parse(rest); break;
        case "shell": ShellWindow = long.Parse(rest); break;
        case "desktop": DesktopWindow = long.Parse(rest); break;
        case "window": {
          string[] p = rest.Split(new[] { ' ' }, 5);
          Win win = new Win(); win.Pid = uint.Parse(p[1]); win.Rect = Four(p[2]); win.Monitor = Four(p[3]); win.Class = p.Length > 4 ? p[4] : "";
          Windows[long.Parse(p[0])] = win; break;
        }
        default: throw new Exception("harness: " + line);
      }
    }
  }

  // ---------- what the harness calls ----------
  public static class Ref {
    // A new made-up PC, and the script as it is when it starts.
    public static void Reset() {
      Fake.Log.Clear(); Fake.Input.Clear(); Fake.Processes.Clear(); Fake.Windows.Clear(); Fake.Sessions.Clear();
      Fake.Front = 0; Fake.ShellWindow = 0; Fake.DesktopWindow = 0; Fake.DeviceThere = false; Fake.Level = 0; Fake.Muted = false; Fake.Fail = "none";
      devEnum = new Fake.Enumerator(); lastVol = null; lastFg = null; lastApp.Clear(); watchApps = new string[0];
    }
    public static void World(string line) { Fake.World(line); }
    static string[] Did() { string[] lines = Fake.Log.ToArray(); Fake.Log.Clear(); return lines; }
    // One line from stdin, through the script's own Run(). What it did, in order.
    public static string[] Line(string line) { Fake.NotAKey = false; Fake.Input.Enqueue(line); Run(); return Did(); }
    // Whether the last line pressed a key code that is no key (outside 1-254).
    public static bool NotAKey { get { return Fake.NotAKey; } }
    // One look by the script's volume thread, or by its foreground thread.
    public static string[] Poll(string what) {
      if (what == "volume") ReportVolume(); else if (what == "apps") ReportApps(); else if (what == "foreground") ReportForeground(); else throw new Exception("harness: poll " + what);
      return Did();
    }
    public static string Fills(int wl, int wt, int wr, int wb, int ml, int mt, int mr, int mb) {
      Fake.Windows.Clear(); Fake.ShellWindow = 1; Fake.DesktopWindow = 2;
      Fake.Win w = new Fake.Win(); w.Rect = new[] { wl, wt, wr, wb }; w.Monitor = new[] { ml, mt, mr, mb }; Fake.Windows[77] = w;
      return FillsScreen(new IntPtr(77)) ? "1" : "0";
    }
  }
'@
Add-Type -TypeDefinition (Add-Inside $deckSource $deckInside)
$deck = [DeckKeys+Ref]

# ---------- the file ----------

$lines = New-Object System.Collections.Generic.List[string]
function Say([string[]]$text) { foreach ($t in $text) { $lines.Add($t) } }
function Hex([uint32[]]$bytes) { if ($null -eq $bytes -or $bytes.Count -eq 0) { return '' };($bytes | ForEach-Object { $_.ToString('x2') }) -join '' }
# The same generator as in audio-golden.ps1 and in the Rust tests.
$script:lcg = [uint32]0
function Next-Random { $script:lcg = [uint32](([uint64]$script:lcg * 1664525 + 1013904223) % 4294967296); $script:lcg }
function Bits([single]$f) { [BitConverter]::ToUInt32([BitConverter]::GetBytes($f), 0).ToString('x8') }

Say '# Test vectors for edge-native''s Deck key sender, made by edge-native/tools/deck-golden.ps1 from edge-dashboard/battery.cs'
Say '# and the C# source inside edge-dashboard/deck-keys.ps1. Do not edit: run the harness again. It explains how they are made.'
Say '# Bytes and text are in hex after "=" (text as UTF-16 code units). A float is its 32 bits in hex.'
Say ('# A NUL character in a line is written as ' + [char]0x2400 + ' (U+2400).')
Say '#'
Say '# volts <millivolts> <percent>                  battery.cs FromVolts'
Say '# razer-level <byte> <level> <charging>         what a scan makes of a Razer battery byte'
Say '# razer-request <tid> <class> <command> <report>   the feature report battery.cs RazerAsk writes'
Say '# hidpp-request <device> <feature> <function> <arguments> <report>   the report battery.cs Hpp writes'
Say '# hidpp-battery <feature> <bytes 4-6 of the answer> <level> <charging>   what a scan makes of a battery feature''s answer'
Say '# pulsar-reply <report> <other | unreadable | level charging>   what a scan makes of a report from a Pulsar receiver'
Say '# forget           the script remembers no device from here on, as when it starts'
Say '# scan <name>      one Batteries.Scan(), and below it every call it made, in order, with what the made-up PC answered:'
Say '#   keys <registry key> <count> <names>         the sub keys of a key under HKEY_LOCAL_MACHINE ("!" = it can''t be opened)'
Say '#   open <path> <access> <share> <disposition> <flags> <handle>   CreateFile ("!" = it failed)'
Say '#   setfeature <handle> <report> <0|1>          HidD_SetFeature'
Say '#   getfeature <handle> <buffer> <report>       HidD_GetFeature ("!" = it failed)'
Say '#   product <handle> <bytes> <name>             HidD_GetProductString ("!" = it failed)'
Say '#   caps <handle> <usage> <usage page> <input> <output> <feature>   HidP_GetCaps ("!" = no data to ask it of)'
Say '#   sleep <ms>'
Say '#   channel <handle> <input length>             the device is read and written through a channel from here on'
Say '#   write <handle> <report> <0|1>               0 = the write failed'
Say '#   read <handle> <report>                      "-" = none came in time'
Say '#   bluetooth <enumerator> <flags> <count>      SetupDiGetClassDevs, and the devices that have a battery level:'
Say '#   btdevice <level> <name> <device id>         ("!" = it has no name)'
Say '#   result [<line>]                             the line Scan() returned'
Say '# fills <window l t r b> <monitor l t r b> <0|1>   deck-keys.ps1 FillsScreen'
Say '# key <code> <flags down> <flags up>   the SendInput flags deck-keys.ps1 presses and lets go of a key with'
Say '# deck <name>        a made-up PC for the key sender; then lines about that PC, what is done, and what the script did:'
Say '#   world ...          the PC: device <0|1> (a playback device), endpoint <level> <muted>, sessions <pid>:<level>:<muted> ...,'
Say '#                      process <pid> <name> (no name = gone), fail <what>, foreground/shell/desktop <window>,'
Say '#                      window <window> <pid> <rect l,t,r,b|-> <monitor l,t,r,b|-> <class>'
Say '#   in [<line>]        a line from stdin. in! = the script pressed a key code that is no key (outside 1-254), which'
Say '#                      edge-native refuses: there it must give one "err" and do nothing else'
Say '#   poll <volume|apps|foreground>   one look by the script''s volume thread or foreground thread'
Say '#   send <vk>/<scan>/<flags> ...    one SendInput call (the made-up scan code of a key is its code * 3 + 1)'
Say '#   wait <ms>            Thread.Sleep'
Say '#   post <window> <message> <wparam> <lparam>   PostMessage'
Say '#   batteries            a battery scan was started'
Say '#   mix endpoint|session <n> level <float> | mute <0|1>   a change to the volume mixer'
Say '#   out <line>           a line to stdout. After "out err" come the script''s own words, which edge-native does not copy'

# ---- battery.cs: the plain sums ----
foreach ($mv in (0, 1, 1000, 3000, 3400) + (3480..4200) + (4250, 4500, 5000, 10000, 32767, 32768, 65535)) { Say "volts $mv $($bat::Volts($mv))" }
foreach ($raw in 0..255) { Say "razer-level $($raw.ToString('x2')) $($bat::RazerLevel($raw))" }
foreach ($tid in 0x1F, 0x3F, 0x9F, 0x00, 0xFF) { foreach ($cls in 0x07, 0x00, 0xFF, 0x80) { foreach ($cmd in 0x80, 0x84, 0x00, 0xFF, 0x07) {
  Say "razer-request $($tid.ToString('x2')) $($cls.ToString('x2')) $($cmd.ToString('x2')) $($bat::RazerRequest($tid, $cls, $cmd))"
} } }
$script:lcg = [uint32]7
foreach ($dev in 0xFF, 0x01, 0x06, 0x00) { foreach ($feat in 0x00, 0x07, 0xFF) { foreach ($fn in 0, 1, 2, 15) {
  foreach ($count in 0, 1, 2, 16, 17, 20) {
    $arguments = Hex (1..$count | Where-Object { $count -gt 0 } | ForEach-Object { (Next-Random) -shr 24 })
    Say "hidpp-request $($dev.ToString('x2')) $($feat.ToString('x2')) $($fn.ToString('x')) =$arguments $($bat::HidppRequest($dev, $feat, $fn, $arguments))"
  }
} } }
foreach ($level in (0..101) + (127, 128, 200, 255)) { Say "hidpp-battery 1004 =$(Hex $level, 0, 0) $($bat::HidppBattery('1004', (Hex $level, 0, 0)))" }
foreach ($flags in 0..255) { Say "hidpp-battery 1004 =$(Hex 0, $flags, 0) $($bat::HidppBattery('1004', (Hex 0, $flags, 0)))" }
foreach ($status in 0..8 + 255) { foreach ($level in 0, 40) { foreach ($flags in 0, 4) {
  Say "hidpp-battery 1004 =$(Hex $level, $flags, $status) $($bat::HidppBattery('1004', (Hex $level, $flags, $status)))"
} } }
foreach ($level in (0..101) + (200, 255)) { Say "hidpp-battery 1000 =$(Hex $level, 0, 0) $($bat::HidppBattery('1000', (Hex $level, 0, 0)))" }
foreach ($status in 0..8 + 255) { Say "hidpp-battery 1000 =$(Hex 55, 30, $status) $($bat::HidppBattery('1000', (Hex 55, 30, $status)))" }
foreach ($mv in 0, 3000, 3499, 3500, 3579, 3600, 3700, 3811, 3900, 4000, 4100, 4185, 4186, 4200, 5000, 65535) { foreach ($flags in 0x00, 0x80, 0x7F, 0xFF, 0x01) {
  $bytes = Hex ($mv -shr 8), ($mv -band 255), $flags
  Say "hidpp-battery 1001 =$bytes $($bat::HidppBattery('1001', $bytes))"
} }
function Pulsar-Report([uint32[]]$first16, [int]$off = 0) { $sum = 0; foreach ($b in $first16) { $sum += $b }; Hex ($first16 + ((0x55 - $sum + $off) -band 255)) }
foreach ($level in (0..102) + (127, 128, 255)) { foreach ($charging in 0, 1, 2) {
  $report = Pulsar-Report (8, 4, 0, 0, 0, 0, $level, $charging, 0, 0, 0, 0, 0, 0, 0, 0)
  Say "pulsar-reply =$report $($bat::PulsarReply($report))"
} }
$script:lcg = [uint32]11
foreach ($i in 0..79) {
  # Any bytes, with the right checksum or one that is off by one; every fourth one does not start as an answer does.
  $first = 0..15 | ForEach-Object { (Next-Random) -shr 24 }
  if ($i % 4 -ne 3) { $first[0] = 8; $first[1] = 4 }
  if ($i % 8 -lt 4) { $first[6] = $first[6] % 101 }
  $report = Pulsar-Report $first ($i % 3 -eq 2)
  Say "pulsar-reply =$report $($bat::PulsarReply($report))"
}
foreach ($report in (Pulsar-Report (8, 5, 0, 0, 0, 0, 50, 1, 0, 0, 0, 0, 0, 0, 0, 0)), (Pulsar-Report (9, 4, 0, 0, 0, 0, 50, 1, 0, 0, 0, 0, 0, 0, 0, 0)), ('00' * 17), ('ff' * 17)) {
  Say "pulsar-reply =$report $($bat::PulsarReply($report))"
}

# ---- battery.cs: whole scans ----
$long = 'page=ff00;usage=2;in=20;out=20'   # a HID++ long-report channel
function Razer-Mouse([string]$product = 'product=Razer Viper V2 Pro') {
  # A receiver as Windows lists it: a mouse, a keyboard with three collections, and the control interface last.
  $bat::Device($bat::Key('VID_1532&PID_00A6&MI_00', '7&2a1b3c4d&0&0000'), 'page=1;usage=2;in=9;rw=0;' + $product)
  $bat::Device($bat::Key('VID_1532&PID_00A6&MI_01&Col01', '7&5e6f7a8b&0&0000'), 'page=1;usage=6;in=9;out=2;rw=0;' + $product)
  $bat::Device($bat::Key('VID_1532&PID_00A6&MI_01&Col02', '7&5e6f7a8b&0&0001'), 'page=c;usage=1;in=3;' + $product)
  $path = $bat::Key('VID_1532&PID_00A6&MI_02', '7&9c0d1e2f&0&0000')
  $bat::Device($path, 'page=1;usage=2;feat=91;' + $product)
  $path
}

$bat::Reset()
Say ($bat::Scan('nothing-plugged-in 1'))
$bat::NoHidKey(); $bat::NoBluetooth()
Say ($bat::Scan('no-registry-key-and-no-bluetooth 1'))

# Razer: the control interface is found among the others, and asked first and alone from then on.
$bat::Reset(); $bat::Razer((Razer-Mouse), 'tid=1f;level=cc;charging=0')
Say ($bat::Scan('razer-found 1')); Say ($bat::Scan('razer-found 2'))
# The mouse goes to sleep (the receiver answers with status 4), wakes up charging, and sleeps again.
$bat::Unplug(); $bat::Razer((Razer-Mouse), 'tid=1f;status=4'); Say ($bat::Scan('razer-found 3-asleep'))
$bat::Unplug(); $bat::Razer((Razer-Mouse), 'tid=1f;level=80;charging=1'); Say ($bat::Scan('razer-found 4-charging'))
$bat::Unplug(); $bat::Razer((Razer-Mouse), 'tid=1f;status=4'); Say ($bat::Scan('razer-found 5-asleep-on-the-charger'))
# The receiver is unplugged: nothing opens.
$bat::Unplug(); Say ($bat::Scan('razer-found 6-unplugged'))
# It comes back on another port: the interface that answered is gone, and the new one is found.
$bat::Unplug()
$bat::Device($bat::Key('VID_1532&PID_00A6&MI_00', '8&11111111&0&0000'), 'page=1;usage=2;in=9;rw=0;product=Razer Viper V2 Pro')
$path = $bat::Key('VID_1532&PID_00A6&MI_02', '8&22222222&0&0000'); $bat::Device($path, 'page=1;usage=2;feat=91;product=Razer Viper V2 Pro'); $bat::Razer($path, 'tid=1f;level=ff;charging=0')
Say ($bat::Scan('razer-found 7-another-port')); Say ($bat::Scan('razer-found 8'))

# The other two transaction ids, and a mouse that does not say whether it is charging.
$bat::Reset(); $bat::Razer((Razer-Mouse 'product=  Razer DeathAdder V3 Pro  '), 'tid=3f;level=33;charging=1;other=5')
Say ($bat::Scan('razer-second-transaction-id 1'))
$bat::Reset(); $bat::Razer((Razer-Mouse 'product=Razer Naga|Pro;2'), 'tid=9f;level=01;charging=1;chargingstatus=1')
Say ($bat::Scan('razer-third-transaction-id 1'))
# A mouse that was never awake: listed without a level.
$bat::Reset(); $bat::Razer((Razer-Mouse), 'status=4'); Say ($bat::Scan('razer-asleep-from-the-start 1'))
# Answers that do not repeat the question, a device that takes the question but gives no answer, and one with no name.
$bat::Reset(); $bat::Razer((Razer-Mouse), 'echo=0;level=50'); Say ($bat::Scan('razer-no-echo 1'))
$bat::Reset(); $bat::Razer((Razer-Mouse), 'get=0'); Say ($bat::Scan('razer-no-answer 1'))
$bat::Reset(); $path = $bat::Key('VID_1532&PID_0084&MI_00', '1'); $bat::Device($path, 'feat=91'); $bat::Razer($path, 'level=7f;charging=2')
Say ($bat::Scan('razer-without-a-name 1'))
# Two Razer devices, keys in small letters, one interface that only opens without access, one that does not open.
$bat::Reset()
$path = $bat::Key('vid_1532&pid_00b7&mi_00', 'a'); $bat::Device($path, 'feat=91;rw=0;product=Razer Basilisk'); $bat::Razer($path, 'tid=1f;level=e6;charging=0')
$bat::Device($bat::Key('VID_1532&PID_0241&MI_00', 'b'), 'feat=91;rw=0;ro=0;product=Razer BlackWidow')
$path = $bat::Key('VID_1532&PID_0241&MI_01', 'c'); $bat::Device($path, 'feat=91;product=Razer BlackWidow'); $bat::Razer($path, 'tid=3f;level=1a;charging=1')
$bat::Device($bat::Key('VID_15320&PID_0001', 'd'), 'feat=91;product=Not Razer')
$bat::Device($bat::Key('VID_046D&PID_C52B&MI_00', 'e'), 'page=1;usage=6;in=8;product=USB Receiver')
Say ($bat::Scan('razer-two-devices 1')); Say ($bat::Scan('razer-two-devices 2'))
# A key that is too short for a product id ends the look at Razer devices; one that can't be opened does too.
$bat::Reset(); $path = $bat::Key('VID_1532&PID_00A6&MI_02', '1'); $bat::Device($path, 'feat=91;product=Razer'); $bat::Razer($path, 'level=80')
[void]$bat::Key('VID_1532&PID_1', '2')
Say ($bat::Scan('razer-short-key 1'))
$bat::Reset(); [void]$bat::Key('VID_1532&PID_00A6&MI_00', '1'); $bat::LockKey('VID_1532&PID_00A6&MI_00')
$path = $bat::Key('VID_1532&PID_00B7&MI_00', '2'); $bat::Device($path, 'feat=91;product=Razer'); $bat::Razer($path, 'level=80')
Say ($bat::Scan('razer-locked-key 1'))

# Logitech: a mouse on a cable, with Unified Battery and a name that takes three questions.
$bat::Reset()
$bat::Device($bat::Key('VID_046D&PID_C094&MI_00', '1'), 'page=1;usage=2;in=9;rw=0;product=PRO X Wireless')
$bat::Device($bat::Key('VID_046D&PID_C094&MI_01&Col01', '2'), 'page=ff00;usage=1;in=7;out=7;product=PRO X Wireless')
$path = $bat::Key('VID_046D&PID_C094&MI_01&Col02', '3'); $bat::Device($path, $long + ';product=PRO X Wireless')
$bat::Hidpp($path, 'dev=ff;features=1004:06,0005:03;unified=4b,08,00;name=PRO X SUPERLIGHT 2 DEX Wireless Mouse')
Say ($bat::Scan('logitech-cable 1')); Say ($bat::Scan('logitech-cable 2-name-is-remembered'))
$bat::Unplug(); Say ($bat::Scan('logitech-cable 3-unplugged'))

# A receiver: nothing answers as FF, slot 1 has Battery Status, slot 2 Battery Voltage, slot 3 says it can't, slot 5
# has Unified Battery behind other reports, and slots 4 and 6 are empty.
function Receiver([string]$slot1, [string]$slot2 = 'dev=2;features=1001:04;voltage=0f,5c,80;name=error') {
  $path = $bat::Key('VID_046D&PID_C547&MI_02&Col02', '7&3b2a1c0d&0&0001'); $bat::Device($path, $long + ';product=USB Receiver')
  $bat::Hidpp($path, $slot1); $bat::Hidpp($path, $slot2)
  $bat::Hidpp($path, 'dev=3;features=1004:05,1000:06,1001:07;unified=error;status=error;voltage=error')
  $bat::Hidpp($path, 'dev=5;features=1004:02,0005:09;unified=00,04,01;name=MX Keys;noise=5')
}
$bat::Reset(); Receiver 'dev=1;features=1000:08,0005:02;status=5a,50,04;name=G502 X'
Say ($bat::Scan('logitech-receiver 1'))
# Later: slot 1 is off, slot 2 lost its charger, and slot 5 answers its battery only after its first feature failed.
$bat::Unplug(); Receiver 'dev=1;root=silent' 'dev=2;features=1001:04;voltage=0e,d8,00'
Say ($bat::Scan('logitech-receiver 2'))

# Names: none to ask for (the product name stands in), an empty one, one that claims to be longer than it is, and
# one that stops answering halfway.
$bat::Reset()
$path = $bat::Key('VID_046D&PID_B023&MI_00', '1'); $bat::Device($path, $long + ';product= MX Master 3 '); $bat::Hidpp($path, 'features=1000:02;status=64,5a,00')
$path = $bat::Key('VID_046D&PID_B024&MI_00', '2'); $bat::Device($path, $long + ';product=Keyboard K1'); $bat::Hidpp($path, 'features=1000:02,0005:03;status=0a,05,03;name=;namelen=0')
$path = $bat::Key('VID_046D&PID_B025&MI_00', '3'); $bat::Device($path, $long); $bat::Hidpp($path, 'features=1004:02,0005:03;unified=32,00,03;name=Pebble;namelen=9')
$path = $bat::Key('VID_046D&PID_B026&MI_00', '4'); $bat::Device($path, $long); $bat::Hidpp($path, 'features=1004:02,0005:03;unified=ff,00,02;name=silent')
Say ($bat::Scan('logitech-names 1')); Say ($bat::Scan('logitech-names 2'))
# A name of nothing but spaces is a name all the same: it is shown as nothing, and not asked for again.
$bat::Reset()
$path = $bat::Key('VID_046D&PID_B027&MI_00', '1'); $bat::Device($path, $long + ';product=Spaces'); $bat::Hidpp($path, 'features=1004:02,0005:03;unified=32,00,00;name=  ')
$path = $bat::Key('VID_1532&PID_0099&MI_00', '1'); $bat::Device($path, 'feat=91;product=   '); $bat::Razer($path, 'level=80')
Say ($bat::Scan('names-of-spaces 1')); Say ($bat::Scan('names-of-spaces 2'))

# Interfaces that are not the HID++ long-report channel get nothing written to them.
$bat::Reset()
$bat::Device($bat::Key('VID_046D&PID_C52B&MI_00', '1'), 'page=1;usage=6;in=9;out=2;rw=0;product=USB Receiver')
$bat::Device($bat::Key('VID_046D&PID_C52B&MI_01&Col01', '2'), 'page=1;usage=2;in=8;product=USB Receiver')
$bat::Device($bat::Key('VID_046D&PID_C52B&MI_02&Col01', '3'), 'page=ff00;usage=1;in=7;out=7;product=USB Receiver')
$bat::Device($bat::Key('VID_046D&PID_C52B&MI_02&Col03', '4'), 'page=ff00;usage=4;in=32;out=32;product=USB Receiver')
$bat::Device($bat::Key('VID_046D&PID_C52B&MI_02&Col04', '5'), 'page=ff00;usage=2;in=20;out=64;product=USB Receiver')
$bat::Device($bat::Key('VID_046D&PID_C52B&MI_02&Col05', '6'), 'page=ff01;usage=2;in=20;out=20;product=USB Receiver')
$bat::Device($bat::Key('VID_046D&PID_C52B&MI_02&Col06', '7'), 'caps=0;product=USB Receiver')
$bat::Device($bat::Key('VID_046D&PID_C52B&MI_02&Col07', '8'), $long + ';rw=0;product=USB Receiver')
Say ($bat::Scan('logitech-other-interfaces 1'))

# A write that fails, and a channel whose reports are too short, end the look at Logitech devices: the one after is not asked.
$bat::Reset()
$path = $bat::Key('VID_046D&PID_C539&MI_02&Col02', '1'); $bat::Device($path, $long + ';write=0;product=USB Receiver')
$path = $bat::Key('VID_046D&PID_C53A&MI_02&Col02', '2'); $bat::Device($path, $long + ';product=USB Receiver'); $bat::Hidpp($path, 'features=1000:02;status=32,00,00')
Say ($bat::Scan('logitech-write-fails 1'))
foreach ($in in 0, 1, 3, 4, 6, 7) {
  $bat::Reset()
  $path = $bat::Key('VID_046D&PID_C539&MI_02&Col02', '1'); $bat::Device($path, "page=ff00;usage=2;in=$in;out=20;product=Short"); $bat::Hidpp($path, 'features=1004:02,0005:03;unified=32,00,00;name=Short Reports')
  $path = $bat::Key('VID_046D&PID_C53A&MI_02&Col02', '2'); $bat::Device($path, $long + ';product=USB Receiver'); $bat::Hidpp($path, 'features=1000:02;status=32,00,00')
  Say ($bat::Scan("logitech-reports-of-$in-bytes 1"))
}
$bat::Reset()
$path = $bat::Key('VID_046D&PID_C539&MI_02&Col02', '1'); $bat::Device($path, 'page=ff00;usage=2;in=12;out=20;product=Short'); $bat::Hidpp($path, 'features=1004:02,0005:03;unified=32,00,00;name=Short Reports')
Say ($bat::Scan('logitech-reports-of-12-bytes 1'))
# A report that was not asked for is waiting: it is read and passed over.
$bat::Reset()
$path = $bat::Key('VID_046D&PID_C547&MI_02&Col02', '1'); $bat::Device($path, $long + ';product=USB Receiver'); $bat::Hidpp($path, 'dev=1;features=1004:02;unified=2d,00,00')
$bat::Report($path, '1101041a00000000000000000000000000000000'); $bat::Report($path, '11ff0000'); $bat::Report($path, '20')
Say ($bat::Scan('logitech-stray-reports 1'))

# Pulsar.
$pulsar = 'page=ff02;usage=2;in=17;out=17'
function Pulsar-Receiver([string]$how, [string]$product = 'product=Pulsar 8K Dongle Wireless Receiver') {
  $bat::Device($bat::Key('VID_3554&PID_F58A&MI_00', '1'), 'page=1;usage=2;in=8;rw=0;' + $product)
  $bat::Device($bat::Key('VID_3554&PID_F58A&MI_01&Col01', '2'), 'page=1;usage=6;in=9;out=2;rw=0;' + $product)
  $bat::Device($bat::Key('VID_3554&PID_F58A&MI_01&Col04', '3'), 'page=ff02;usage=2;in=17;out=16;' + $product)
  $bat::Device($bat::Key('VID_3554&PID_F58A&MI_01&Col05', '4'), 'page=ff01;usage=2;in=17;out=17;' + $product)
  $path = $bat::Key('VID_3554&PID_F58A&MI_01&Col06', '5'); $bat::Device($path, $pulsar + ';' + $product); $bat::Pulsar($path, $how)
}
$bat::Reset(); Pulsar-Receiver 'level=57;charging=0'; Say ($bat::Scan('pulsar 1'))
$bat::Unplug(); Pulsar-Receiver 'silent'; Say ($bat::Scan('pulsar 2-asleep'))
$bat::Unplug(); Pulsar-Receiver 'level=64;charging=1;noise=3'; Say ($bat::Scan('pulsar 3-charging-behind-other-reports'))
$bat::Unplug(); Pulsar-Receiver 'level=30;badsum'; Say ($bat::Scan('pulsar 4-bad-checksum'))
$bat::Unplug(); Pulsar-Receiver 'level=65'; Say ($bat::Scan('pulsar 5-level-over-100'))
$bat::Unplug(); Say ($bat::Scan('pulsar 6-unplugged'))
$bat::Reset(); Pulsar-Receiver 'silent' 'product=X2 Wireless'; Say ($bat::Scan('pulsar-asleep-from-the-start 1'))
$bat::Unplug(); Pulsar-Receiver 'level=2;charging=2' 'product=X2H Mini'; Say ($bat::Scan('pulsar-asleep-from-the-start 2-awake'))
# A write that fails, and reports that are too short, end the look at Pulsar devices.
$bat::Reset()
$bat::Device($bat::Key('VID_3554&PID_F500&MI_01', '1'), $pulsar + ';write=0;product=Pulsar')
$path = $bat::Key('VID_3554&PID_F501&MI_01', '2'); $bat::Device($path, $pulsar + ';product=Pulsar'); $bat::Pulsar($path, 'level=10')
Say ($bat::Scan('pulsar-write-fails 1'))
foreach ($in in 0, 1, 2, 8, 16) {
  $bat::Reset()
  $path = $bat::Key('VID_3554&PID_F500&MI_01', '1'); $bat::Device($path, "page=ff02;usage=2;in=$in;out=17;product=Pulsar"); $bat::Pulsar($path, 'level=20')
  $path = $bat::Key('VID_3554&PID_F501&MI_01', '2'); $bat::Device($path, $pulsar + ';product=Pulsar'); $bat::Pulsar($path, 'level=10')
  Say ($bat::Scan("pulsar-reports-of-$in-bytes 1"))
}

# Bluetooth: names with NULs and spaces around them, none, one with "|" and ";" in it; addresses in capitals, short
# ones, ids without "_"; a level over 100; a device without a battery level.
$bat::Reset()
$bat::Bluetooth(85, 'MX Anywhere 3', 'BTHLE\DEV_C2B3F1A4D5E6\7&1ED4D4A7&0&C2B3F1A4D5E6')
$bat::Bluetooth(-1, 'Headphones', 'BTHLE\DEV_AABBCCDDEEFF\7&1&0&AABBCCDDEEFF')
$bat::Bluetooth(100, "  Keys|To;Go `0`0", 'BTHLE\Dev_D0E1F2A3B4C5\8&2f3a4b5c&0&d0e1f2a3b4c5')
$bat::Bluetooth(200, $null, 'BTHLE\DEV_0123456789ABCDEF_X')
$bat::Bluetooth(0, '', 'BTHLE\NOUNDERSCORE')
$bat::Bluetooth(7, ([string][char]0x180E + [char]0xA0 + 'Caf' + [char]0xE9 + [char]0x2003 + [char]0x200B), 'BTHLE\DEV_ABC')
$bat::Bluetooth(50, 'Trailing_', 'BTHLE\DEV_')
Say ($bat::Scan('bluetooth 1'))
$bat::Unplug(); $bat::Bluetooth(84, 'Renamed', 'BTHLE\DEV_C2B3F1A4D5E6\7&1ED4D4A7&0&C2B3F1A4D5E6'); $bat::Bluetooth(3, $null, 'BTHLE\DEV_D0E1F2A3B4C5\x')
Say ($bat::Scan('bluetooth 2-one-renamed-the-others-gone'))
# What counts as a space around a name: one device for each character that might.
$bat::Reset()
foreach ($c in 0x09, 0x0B, 0x0C, 0x1F, 0x20, 0x85, 0xA0, 0x1680, 0x180E, 0x2000, 0x2007, 0x200A, 0x200B, 0x2028, 0x2029, 0x202F, 0x205F, 0x2060, 0x3000, 0xFEFF) {
  $bat::Bluetooth(50, ([string][char]$c + 'N' + [char]$c), ('BTHLE\DEV_{0:X4}' -f $c))
}
$bat::Bluetooth(50, ([string][char]0x130 + [char]0x3A3 + [char]0xDF), ('BTHLE\DEV_' + [char]0x130 + [char]0x3A3 + [char]0xC9 + 'Z'))
Say ($bat::Scan('bluetooth-names 1'))

# Everything at once, in the order the script asks: Razer, Logitech, Pulsar, Bluetooth.
$bat::Reset()
$bat::Bluetooth(61, 'Pebble M350', 'BTHLE\DEV_F0E1D2C3B4A5\9&1&0&F0E1D2C3B4A5')
Pulsar-Receiver 'level=2d;charging=1'
Receiver 'dev=1;features=1004:08,0005:02;unified=5a,08,02;name=G Pro'
$bat::Razer((Razer-Mouse), 'tid=1f;level=99;charging=0')
Say ($bat::Scan('everything 1')); Say ($bat::Scan('everything 2'))

# ---- deck-keys.ps1: does a window fill its screen ----
$monitors = @(@(0, 0, 2560, 1440), @(2560, 0, 5120, 720), @(-1920, -200, 0, 880))
foreach ($m in $monitors) {
  $w = $m[2] - $m[0]; $h = $m[3] - $m[1]
  foreach ($grow in @(0, 0, 0, 0), @(-1, 0, 0, 0), @(0, -1, 0, 0), @(0, 0, -1, 0), @(0, 0, 0, -1), @(1, 0, 0, 0), @(0, 1, 0, 0), @(0, 0, 1, 0), @(0, 0, 0, 1), @(1, 1, 1, 1), @(1, 0, 1, 0), @(0, 1, 0, 1),
      @(2, 0, 0, 0), @(0, 0, 2, 0), @(2, 0, 1, 0), @(1, 0, 2, 0), @(3, 0, 0, 0), @(0, 0, 0, 3), @(0, 2, 0, 0), @(0, 1, 0, 2), @(0, 2, 0, 1), @(8, 8, 8, 8), @(7, 7, 7, 7), @(-8, -8, -8, -8), @(1, 1, 1, 2), @(2, 2, 0, 0), @(1, 1, 1, 0)) {
    # A window that is larger than its monitor by this much on the left, top, right and bottom.
    $rect = @(($m[0] - $grow[0]), ($m[1] - $grow[1]), ($m[2] + $grow[2]), ($m[3] + $grow[3]))
    Say "fills $($rect -join ' ') $($m -join ' ') $($deck::Fills($rect[0], $rect[1], $rect[2], $rect[3], $m[0], $m[1], $m[2], $m[3]))"
  }
  Say "fills $($m[0] + 100) $($m[1] + 100) $($m[0] + 900) $($m[1] + 700) $($m -join ' ') $($deck::Fills(($m[0] + 100), ($m[1] + 100), ($m[0] + 900), ($m[1] + 700), $m[0], $m[1], $m[2], $m[3]))"
}
foreach ($odd in @(0, 0, 0, 0, 0, 0, 0, 0), @(-2147483648, -2147483648, 2147483647, 2147483647, 0, 0, 2560, 1440), @(0, 0, 2560, 1440, -2147483648, 0, 2147483647, 1440), @(5, 5, 5, 5, 5, 5, 5, 5), @(0, 0, 2561, 1440, 0, 0, 2560, 1440), @(0, 0, 2563, 1440, 0, 0, 2560, 1440)) {
  Say "fills $($odd -join ' ') $($deck::Fills($odd[0], $odd[1], $odd[2], $odd[3], $odd[4], $odd[5], $odd[6], $odd[7]))"
}

# ---- deck-keys.ps1: which keys are sent as extended keys ----
$deck::Reset()
foreach ($vk in 1..254) {
  $did = $deck::Line("K $vk")
  if ($did.Count -ne 4 -or $did[0] -notmatch "^send $vk/\d+/(\d+)$") { throw "K $vk did not press one key: $($did -join ' | ')" }
  $down = $Matches[1]
  if ($did[2] -notmatch "^send $vk/\d+/(\d+)$") { throw "K $vk did not let go of one key: $($did -join ' | ')" }
  Say "key $vk $down $($Matches[1])"
}

# ---- deck-keys.ps1: the command loop, the volume thread and the foreground thread ----
function World([string]$about) { $deck::World("world $about"); Say "world $about" }
function In([string]$line) {
  $did = $deck::Line($line)
  Say ($(if ($deck::NotAKey) { 'in! [' } else { 'in [' }) + $line + ']'); Say $did
}
function Poll([string]$what) { Say "poll $what"; Say ($deck::Poll($what)) }
function Deck([string]$name) { $deck::Reset(); Say "deck $name" }

Deck 'keys'
foreach ($line in 'K 65', 'K 16,65', 'K 17,18,16,112', 'K 91,68', 'K 17,18,46', 'K 33', 'K 34', 'K 35', 'K 36', 'K 37', 'K 38', 'K 39', 'K 40', 'K 45', 'K 46', 'K 92', 'K 111', 'K 144', 'K 163', 'K 165',
    'K 162', 'K 164', 'K 13', 'K 93', 'K 44', 'K 173', 'K 179', 'K 1', 'K 254', 'K 65,65', 'K 112,17', 'K 17,16,18,91,27,9,32,8,20,19',
    'K  65', 'K 65 ', 'K 16, 65', "K`t65", 'K +65', 'K 065', 'K 0000000000000065', "K 65`0", "K 65 `0`0",
    'K ', 'K', 'K,', 'K 65,', 'K ,65', 'K 65,,66', 'K abc', 'K 0x41', 'K 6 5', 'K 65.0', 'K 1e2', 'K 65;66', 'K 65 66', 'K 2147483648', 'K -2147483649', 'K 99999999999999999999', 'K + 65', 'K ++65', 'K 65+', 'K 65-',
    'K 16,abc', 'K abc,16', "K 65`0 ", 'K A', 'k 65', ' K 65', 'KK 65', 'K65', 'K-65',
    ('K 65' + [char]0x0B), ('K ' + [char]0x0C + '65'), ('K 65' + [char]0x85), ('K ' + [char]0xA0 + '65'), ('K 65' + [char]0x2003), ('K ' + [char]0x0661), ('K ' + [char]0xFF11), "K `0" + '65', 'K -', 'K +', 'K 6_5', 'K 1,2,3,4,5,6,7,8,9,10,11,12') { In $line }
# Key codes that are no keys: the script presses them, edge-native refuses.
foreach ($line in 'K 0', 'K 255', 'K 256', 'K 300', 'K 65536', 'K 65601', 'K -1', 'K -65', 'K 2147483647', 'K -2147483648', 'K 16,0', 'K 0,65', 'K 17,999,65', 'K -0', 'K 00') { In $line }

Deck 'text'
function Base64([string]$s) { [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($s)) }
$emoji = [char]::ConvertFromUtf32(0x1F600)
In ('T ' + (Base64 'Hi')); In ('T ' + (Base64 'a')); In ('T ' + (Base64 'abc')); In ('T ' + (Base64 "Hello, World!`r`n`t"))
In ('T ' + (Base64 ('caf' + [char]0xE9 + ' ' + [char]0x20AC + ' ' + [char]0x65E5 + [char]0x672C)))
In ('T ' + (Base64 ("A" + $emoji + "B" + [char]::ConvertFromUtf32(0x10FFFF) + [char]0xFFFD + [char]0xFEFF + [char]0)))
In 'T '; In 'T'; In 'T  '; In 'T SGk='; In 'T  SGk='; In 'T SGk= '; In "T SG`tk="; In 'T S G k ='; In 'T SGk'; In 'T SGk=='; In 'T SG=k'; In 'T SGkh'; In 'T SGkhSA=='; In 'T SGkhSA='; In 'T SGkhSA'; In 'T SGkhS'
In 'T ===='; In 'T ='; In 'T =='; In 'T A==='; In 'T AA=='; In 'T AA= ='; In 'T AA ==  '; In 'T AB=='; In 'T AAB='; In 'T AA==AAAA'; In 'T AAAA===='; In 'T AAAA='; In 'T AAAA=='; In 'T SGk=SGk='; In 'T S*k='; In 'T SGk-'; In 'T SGk_'
In "T SGk=`0"; In ('T SG' + [char]0xE9 + '='); In 'T +/+/'; In 'T ////'; In 'T AAAA'; In 't SGk='
# Bytes that are not UTF-8: cut short, a byte that can't start a character, too long a form, half a surrogate pair.
foreach ($bytes in @(0xC3), @(0x41, 0xC3), @(0xE2, 0x82), @(0x41, 0xE2, 0x82, 0x42), @(0xF0, 0x9F, 0x98), @(0xF0, 0x9F), @(0x80), @(0xBF, 0x41), @(0xFF), @(0xFE, 0xFF), @(0xC0, 0xAF), @(0xC1, 0xBF), @(0xE0, 0x80, 0xAF),
    @(0xED, 0xA0, 0x80), @(0xED, 0xB0, 0x80), @(0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80), @(0xF4, 0x90, 0x80, 0x80), @(0xF8, 0x88, 0x80, 0x80, 0x80), @(0xEF, 0xBB, 0xBF, 0x41), @(0x41, 0x80, 0x42, 0x80), @(0xF0, 0x41), @(0xE2, 0x41, 0x42),
    @(0xF0, 0x9F, 0x41), @(0xF0, 0x80, 0x80, 0x80), @(0xE0, 0x9F, 0x80), @(0xF0, 0x8F, 0x80, 0x80), @(0xC2), @(0xDF, 0xBF), @(0xF4, 0x8F, 0xBF, 0xBF), @(0xF5, 0x80, 0x80, 0x80),
    @(0xE0, 0x80), @(0xED, 0xA0), @(0xF0, 0x80), @(0xF4, 0x90), @(0xE2, 0x82, 0x41), @(0xF0, 0x9F, 0x98, 0x41), @(0xC0, 0x41), @(0xC2, 0xC2, 0xA9), @(0xE0, 0xA0), @(0xF0, 0x90, 0x80), @(0xF0, 0x90, 0x41, 0x80),
    @(0xF4, 0x8F, 0x41), @(0xEF, 0xBF, 0xBE), @(0xEE, 0x80, 0x80), @(0xED, 0x9F, 0xBF), @(0xF1, 0x80, 0x80, 0x80), @(0xF3, 0xC2, 0xA9), @(0xE1, 0x80, 0xE1, 0x80, 0x80), @(0xE0, 0xE0, 0xA0, 0x80), @(0xF0, 0xF0, 0x90, 0x80, 0x80)) {
  In ('T ' + [Convert]::ToBase64String([byte[]]$bytes))
}
# Any bytes, from the ones that matter to UTF-8.
$script:lcg = [uint32]99
$utf8 = 0x41, 0x7F, 0x80, 0x8F, 0x90, 0x9F, 0xA0, 0xBF, 0xC0, 0xC1, 0xC2, 0xDF, 0xE0, 0xE1, 0xEC, 0xED, 0xEE, 0xEF, 0xF0, 0xF1, 0xF3, 0xF4, 0xF5, 0xF8, 0xFF
foreach ($i in 1..200) {
  $count = 1 + ((Next-Random) -shr 24) % 7
  In ('T ' + [Convert]::ToBase64String([byte[]](1..$count | ForEach-Object { $utf8[((Next-Random) -shr 16) % $utf8.Count] })))
}
# Any text, from the characters that matter to base64.
$base64 = 'A', 'Q', 'g', '/', '+', '9', '=', '=', ' ', "`t", '-'
foreach ($i in 1..300) {
  $count = ((Next-Random) -shr 24) % 10
  In ('T ' + ((1..$count | Where-Object { $count -gt 0 } | ForEach-Object { $base64[((Next-Random) -shr 16) % $base64.Count] }) -join ''))
}

Deck 'other-lines'
foreach ($line in '', ' ', 'X', 'ok', 'err', 'hello', 'M ', ' M', 'm', 'MM', 'S ', ' S', 's', 'B ', ' B', 'b', 'BB', 'V', 'AV', 'AM', 'W', 'T', 'K', 'Q 1', 'vol 50', 'VOL', 'A', 'AX 1 2', 'AVX 1 2', "M`t", 'M;', '{"K":65}') { In $line }

Deck 'screens-off-and-batteries'
In 'S'; In 'B'; In 'B'; In 'S'

Deck 'no-playback-device'
Poll 'volume'; Poll 'volume'; Poll 'apps'
In 'V 50'; In 'M'; In 'AV 50 notepad'; In 'AM notepad'; In 'W notepad'; In 'W notepad,Discord'; Poll 'apps'; Poll 'volume'
In 'V abc'; In 'V'; In 'V '; In 'AV 50'; In 'AV'; In 'AV '; In 'AM'; In 'AM '; In 'W '; In 'W'; In 'W ,,'; In 'AV x notepad'; In 'AV  50 notepad'

Deck 'system-volume'
World 'device 1'; World "endpoint $(Bits 0.5) 0"
Poll 'volume'; Poll 'volume'
In 'V 30'; In 'V 30'; In 'V 0'; In 'V 100'; In 'V 101'; In 'V 1000'; In 'V -5'; In 'V 2147483647'; In 'V -2147483648'; In 'V 2147483648'; In 'V 1'; In 'V 99'; In 'V  50 '; In 'V +7'; In 'V 007'; In 'V 50.5'; In 'V 5 0'; In 'V fifty'; In 'V 50%'
In 'M'; Poll 'volume'; In 'M'; In 'M'; In 'V 0'; In 'V 1'; In 'M'; In 'V 0'; In 'M'
# Changed elsewhere, between two looks.
World "endpoint $(Bits 0.42) 1"; Poll 'volume'; Poll 'volume'; World "endpoint $(Bits 0.42) 0"; Poll 'volume'; World "endpoint $(Bits 0.4249) 0"; Poll 'volume'
foreach ($pct in 0..100) { In "V $pct" }
# The device goes away and comes back; and calls that fail.
World 'device 0'; Poll 'volume'; Poll 'volume'; In 'V 10'; World 'device 1'; Poll 'volume'
World 'fail endpoint-level'; Poll 'volume'; In 'V 20'; In 'M'; World 'fail endpoint-mute'; Poll 'volume'; In 'M'; In 'V 30'; World 'fail endpoint-set'; In 'V 40'; In 'V 0'; In 'M'; World 'fail none'; Poll 'volume'

Deck 'volume-rounding'
World 'device 1'
$levels = New-Object System.Collections.Generic.List[uint32]
foreach ($v in 0, 1, 0.5, 0.25, 0.125, 0.005, 0.015, 0.025, 0.035, 0.045, 0.055, 0.105, 0.115, 0.125, 0.135, 0.495, 0.505, 0.995, 0.994, 0.996, 0.9949, 0.9951, 0.0049, 0.0051, 0.33333334, 0.6666667, 0.1, 0.2, 0.3, 0.7,
    1e-7, 1e-38, 1e-45, 0.99999994, 1.0000001, 1.005, 1.5, 2, 21474836, 21474837, 21474838, 3e38, -0.004, -0.005, -0.006, -0.5, -1, -21474836, -21474837, -21474838, -3e38) {
  $levels.Add([BitConverter]::ToUInt32([BitConverter]::GetBytes([single]$v), 0))
}
$levels.Add([uint32]2147483648)   # -0
$levels.Add([uint32]2143289344)   # not a number
$levels.Add([uint32]2139095040)   # infinity
$levels.Add([uint32]4286578688)   # minus infinity
$script:lcg = [uint32]2024
# Any float from 0 to 1, then ones that sit on or next to a half percent.
for ($i = 0; $i -lt 200; $i++) { $levels.Add([BitConverter]::ToUInt32([BitConverter]::GetBytes([single](((Next-Random) -shr 8) / 16777216.0)), 0)) }
for ($pct = 0; $pct -lt 100; $pct++) {
  $near = [BitConverter]::ToUInt32([BitConverter]::GetBytes([single](($pct + 0.5) / 100.0)), 0)
  foreach ($off in -3, -2, -1, 0, 1, 2, 3) { $levels.Add([uint32]($near + $off)) }
}
$i = 0
foreach ($level in $levels) { World "endpoint $($level.ToString('x8')) $([int]($i++ % 3 -eq 1))"; Poll 'volume' }

Deck 'app-volume'
World 'device 1'; World "endpoint $(Bits 0.8) 0"
World 'process 100 Discord'; World 'process 101 Discord'; World 'process 200 Spotify'; World 'process 300 My Game'; World ('process 400 Caf' + [char]0xE9); World 'process 4 System'
World "sessions 0:$(Bits 1):0 100:$(Bits 0.5):0 200:$(Bits 0.25):1 101:$(Bits 0.9):1 999:$(Bits 0.1):0 300:$(Bits 0.333):0 400:$(Bits 0.61):0 4:$(Bits 0.7):0"
Poll 'apps'
In 'W Discord,Spotify'; Poll 'apps'; Poll 'volume'
In 'AV 40 Discord'; In 'AV 40 discord'; In 'AV 0 DISCORD'; In 'AV 100 Discord'; In 'AV 150 Spotify'; In 'AV -3 Spotify'; In 'AV 35 spotify.exe'; In 'AV 35 Nothing'; In 'AV 35 '; In 'AV 35'; In 'AV 12 My Game'; In 'AV 12 My'; In 'AV 12  My Game'
In 'AM Discord'; In 'AM Discord'; In 'AM spotify'; In 'AM Nothing'; In 'AM '; In 'AM My Game'; In 'AM Discord '
In 'W discord,DISCORD,Discord'; Poll 'apps'
In 'W My Game,System,Nothing,,Spotify,'; Poll 'apps'; In 'W My Game, System'; In ('W Caf' + [char]0xE9 + ',CAF' + [char]0xC9 + ',cafe'); In ('AM caf' + [char]0xE9)
In 'W '; Poll 'apps'; In 'W Spotify'; In 'W Spotify'
# Changed elsewhere; the app closes and opens again; the process of a session is gone.
World "sessions 200:$(Bits 0.66):0"; Poll 'apps'; Poll 'apps'; World 'sessions'; Poll 'apps'; Poll 'apps'; In 'AV 50 Spotify'; In 'AM Spotify'
World "sessions 200:$(Bits 0.66):0"; Poll 'apps'; World 'process 200'; Poll 'apps'; In 'AV 50 Spotify'; World 'process 200 spotify'; Poll 'apps'
# Calls that fail, and the device going away.
World 'fail sessions'; Poll 'apps'; In 'AV 10 Spotify'; In 'AM Spotify'; In 'W Spotify,Discord'; World 'fail session-level'; Poll 'apps'; In 'AV 20 Spotify'
World 'fail session-set'; In 'AV 30 Spotify'; In 'AV 0 Spotify'; In 'AM Spotify'; World 'fail none'; Poll 'apps'
World 'device 0'; Poll 'apps'; In 'AV 10 Spotify'; World 'device 1'; Poll 'apps'

Deck 'foreground'
Poll 'foreground'
World 'shell 10'; World 'desktop 20'; World 'process 500 WowClassic'; World 'process 501 explorer'; World 'process 502 My Game'
World 'window 10 501 0,0,2560,1440 0,0,2560,1440 Progman'; World 'window 20 501 0,0,5120,1440 0,0,2560,1440 #32769'
World 'window 30 500 0,0,2560,1440 0,0,2560,1440 GxWindowClass'; World 'window 31 500 -8,-8,2568,1448 0,0,2560,1440 GxWindowClass'; World 'window 32 500 100,100,900,700 0,0,2560,1440 GxWindowClass'
World 'window 40 777 0,0,2560,1440 0,0,2560,1440 Gone'; World 'window 41 0 0,0,2560,1440 0,0,2560,1440 NoProcess'; World 'window 42 502 0,0,2560,1440 0,0,2560,1440 Unity Wnd Class'
World 'window 43 501 - 0,0,2560,1440 NoRect'; World 'window 44 501 0,0,2560,1440 - NoMonitor'; World 'window 45 501 0,0,2560,1440 0,0,2560,1440'
Poll 'foreground'
World 'foreground 30'; Poll 'foreground'; Poll 'foreground'
World 'foreground 31'; Poll 'foreground'; World 'foreground 32'; Poll 'foreground'; World 'foreground 30'; Poll 'foreground'
World 'foreground 10'; Poll 'foreground'; World 'foreground 20'; Poll 'foreground'
World 'foreground 40'; Poll 'foreground'; World 'foreground 41'; Poll 'foreground'; World 'foreground 42'; Poll 'foreground'
World 'foreground 43'; Poll 'foreground'; World 'foreground 44'; Poll 'foreground'; World 'foreground 45'; Poll 'foreground'
World 'foreground 99'; Poll 'foreground'; World 'foreground 0'; Poll 'foreground'; World 'foreground 45'; Poll 'foreground'
# The same window goes fullscreen after it got the focus, and its process gets another name.
World 'foreground 32'; Poll 'foreground'; World 'window 32 500 0,0,2560,1440 0,0,2560,1440 GxWindowClass'; Poll 'foreground'; World 'process 500 Wow'; Poll 'foreground'; World 'process 500'; Poll 'foreground'

Deck 'a-session'
# Lines as deck.js sends them through an evening, with the other two threads looking in between.
World 'device 1'; World "endpoint $(Bits 0.35) 0"; World 'process 100 Discord'; World 'process 200 WowClassic'; World 'process 501 explorer'
World "sessions 0:$(Bits 1):0 100:$(Bits 0.6):0"
World 'shell 10'; World 'window 10 501 0,0,2560,1440 0,0,2560,1440 Progman'; World 'window 30 200 0,0,2560,1440 0,0,2560,1440 GxWindowClass'; World 'foreground 10'
Poll 'volume'; Poll 'apps'; Poll 'foreground'
In 'W Discord'; In 'B'
World 'foreground 30'; Poll 'foreground'; In 'W Discord,WowClassic'
In 'K 17,112'; In ('T ' + (Base64 '/dance')); In 'K 13'; In 'V 36'; In 'V 37'; In 'V 41'; Poll 'volume'; In 'AV 55 Discord'; In 'AM Discord'; Poll 'apps'; Poll 'volume'
World "sessions 0:$(Bits 1):0 100:$(Bits 0.55):1 200:$(Bits 1):0"; Poll 'volume'; Poll 'apps'; In 'AV 20 WowClassic'; In 'M'; In 'M'; In 'S'

$outPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
$nul = [string][char]0x2400
$written = foreach ($line in $lines) {
  if (-not $line.StartsWith('#') -and $line.Contains($nul)) { throw "A line already has U+2400 in it: $line" }
  if ($line.Contains("`n") -or $line.Contains("`r")) { throw "A line has a line end in it: $line" }
  $line.Replace("`0", $nul)
}
[IO.File]::WriteAllText($outPath, ($written -join "`n") + "`n", (New-Object Text.UTF8Encoding $false))
"Wrote $($lines.Count) lines to $outPath"
