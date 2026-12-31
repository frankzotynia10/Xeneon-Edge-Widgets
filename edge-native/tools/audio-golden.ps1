# Makes the test vectors for edge-native's audio bridge (src/audio.rs, src/spectrum.rs) from the script it replaces.
# Nothing of the script's maths is written out again here. The C# source is taken out of audio.ps1 itself (the text
# handed to Add-Type), compiled, and its own private methods are run on made-up input:
#   Drain         sample conversion, channel average, decimation and the ring, on byte buffers from a fake capture client
#   Spectrum      window, FFT, bands, tilt, automatic gain and the bar characters
#   ReportVolume  the S line
# and the one line that picks the decimation is lifted out of OpenCapture.
# The input is made with whole-number and + - * / arithmetic only, so the Rust tests can make exactly the same input.
# Run it with Windows PowerShell 5.1 (powershell.exe), which is what the helper runs audio.ps1 with:
#   powershell.exe -NoProfile -ExecutionPolicy Bypass -File edge-native\tools\audio-golden.ps1
# It needs no sound device and plays or records nothing. It writes edge-native\testdata\audio-golden.txt.
param(
  [string]$Script = (Join-Path $PSScriptRoot '..\..\apple-music-edge\helper\audio.ps1'),
  [string]$Out = (Join-Path $PSScriptRoot '..\testdata\audio-golden.txt')
)
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -ne 5) { throw 'Run this with Windows PowerShell 5.1 (powershell.exe): that is what the helper runs audio.ps1 with.' }
if (-not [Environment]::Is64BitProcess) { throw 'Run this with the 64-bit powershell.exe.' }

$text = [IO.File]::ReadAllText($Script)
$found = [regex]::Match($text, "(?s)Add-Type -TypeDefinition @'\r?\n(.*?)\r?\n'@")
if (-not $found.Success) { throw "No C# source found in $Script" }
$source = $found.Groups[1].Value
$decim = [regex]::Match($source, 'decim = (Math\.Max\(1, \(int\)Math\.Round\(sampleRate / 48000\.0\)\)); decimN = 0; decimSum = 0;')
if (-not $decim.Success) { throw "The line that picks the decimation was not found in $Script" }

$driver = @'
namespace EdgeAudioRef {
  using System;
  using System.Collections.Generic;
  using System.IO;
  using System.Reflection;
  using System.Runtime.InteropServices;
  using System.Text;

  // Stands in for the device: hands Drain the packets it was given.
  class FakeCapture : EdgeAudio.IAudioCaptureClient {
    class Packet { public byte[] Data; public uint Frames; public uint Flags; }
    readonly Queue<Packet> packets = new Queue<Packet>();
    GCHandle pin;
    public void Add(byte[] data, int frames, bool silent) { packets.Enqueue(new Packet { Data = data, Frames = (uint)frames, Flags = silent ? 2u : 0u }); }
    public int GetBuffer(out IntPtr data, out uint frames, out uint flags, out ulong devicePosition, out ulong qpcPosition) {
      var p = packets.Peek();
      pin = GCHandle.Alloc(p.Data, GCHandleType.Pinned);
      data = pin.AddrOfPinnedObject(); frames = p.Frames; flags = p.Flags; devicePosition = 0; qpcPosition = 0;
      return 0;
    }
    public int ReleaseBuffer(uint frames) { pin.Free(); packets.Dequeue(); return 0; }
    public int GetNextPacketSize(out uint frames) { frames = packets.Count > 0 ? packets.Peek().Frames : 0; return 0; }
  }

  // Stands in for a player's entry in the volume mixer.
  class FakeVolume : EdgeAudio.ISimpleAudioVolume {
    public float Level; public bool Mute; public bool Fail;
    public int SetMasterVolume(float level, ref Guid ctx) { Level = level; return 0; }
    public int GetMasterVolume(out float level) { if (Fail) throw new COMException("gone"); level = Level; return 0; }
    public int SetMute(bool mute, ref Guid ctx) { Mute = mute; return 0; }
    public int GetMute(out bool mute) { mute = Mute; return 0; }
  }

  // The same generator is written out in Rust (src/spectrum.rs, mod tests). Whole numbers and + - * / only:
  // those give the same bits in .NET and in Rust, which Math.Sin against f64::sin is not sure to.
  public class Lcg {
    public uint State;
    public Lcg(uint seed) { State = seed; }
    public uint Next() { State = unchecked(State * 1664525u + 1013904223u); return State; }
  }

  public static class Signal {
    // sin(2 pi phase / 2^32), from its Taylor series on a quarter turn.
    public static double Sin(uint phase) {
      uint quarter = phase >> 30, rest = phase & 0x3FFFFFFFu;
      if ((quarter & 1) != 0) rest = 0x40000000u - rest;
      double t = (rest / 1073741824.0) * (Math.PI / 2), t2 = t * t;
      double s = 1 - t2 / 210;
      s = 1 - t2 / 156 * s; s = 1 - t2 / 110 * s; s = 1 - t2 / 72 * s; s = 1 - t2 / 42 * s; s = 1 - t2 / 20 * s; s = 1 - t2 / 6 * s;
      double v = t * s;
      return (quarter & 2) != 0 ? -v : v;
    }

    // A value in -1..1 as a 24-bit whole number.
    public static int Quantize(double v) {
      if (v > 1) v = 1;
      if (v < -1) v = -1;
      return (int)Math.Floor(v * 8388607.0 + 0.5);
    }

    public static void Encode(int s24, string format, byte[] to, int at) {
      if (format == "pcm16") { short s = (short)(s24 >> 8); to[at] = (byte)s; to[at + 1] = (byte)(s >> 8); }
      else if (format == "pcm24") { to[at] = (byte)s24; to[at + 1] = (byte)(s24 >> 8); to[at + 2] = (byte)(s24 >> 16); }
      else if (format == "pcm32") { int s = s24 << 8; to[at] = (byte)s; to[at + 1] = (byte)(s >> 8); to[at + 2] = (byte)(s >> 16); to[at + 3] = (byte)(s >> 24); }
      else if (format == "f32") { Buffer.BlockCopy(BitConverter.GetBytes((float)(s24 / 8388608.0)), 0, to, at, 4); }
      else throw new ArgumentException("format " + format);
    }

    public static int Bits(string format) { return format == "pcm16" ? 16 : format == "pcm24" ? 24 : 32; }
  }

  public static class Ref {
    static readonly Type Bridge = typeof(EdgeAudio.Bridge);
    const BindingFlags Hidden = BindingFlags.NonPublic | BindingFlags.Static;
    static FieldInfo Field(string name) { var f = Bridge.GetField(name, Hidden); if (f == null) throw new Exception("audio.ps1 has no field " + name); return f; }
    static void Set(string name, object value) { Field(name).SetValue(null, value); }
    static object Get(string name) { return Field(name).GetValue(null); }
    static object Call(string name, params object[] args) {
      var m = Bridge.GetMethod(name, Hidden);
      if (m == null) throw new Exception("audio.ps1 has no method " + name);
      try { return m.Invoke(null, args); } catch (TargetInvocationException e) { throw e.InnerException; }
    }
    static string Hex(float f) { return BitConverter.ToUInt32(BitConverter.GetBytes(f), 0).ToString("x8"); }
    static string Hex(double d) { return BitConverter.DoubleToInt64Bits(d).ToString("x16"); }

    // OpenCapture's own expression, see the top of the harness.
    public static int Decim(int sampleRate) { return __DECIM__; }

    static FakeCapture Open(int sampleRate, int channels, int bits, bool isFloat, int decim, int ringPos) {
      var capture = new FakeCapture();
      Set("capture", capture); Set("channels", channels); Set("bits", bits); Set("isFloat", isFloat);
      Set("sampleRate", sampleRate); Set("decim", decim); Set("decimN", 0); Set("decimSum", 0f);
      var ring = (float[])Get("ring");
      Array.Clear(ring, 0, ring.Length);
      Set("ringPos", ringPos);
      return capture;
    }

    // A signal goes through Drain and Spectrum, frame after frame: 33 ms of sound in packets of 10 ms, then one line of bars.
    //   signal    parts joined by "+": sine:<Hz>:<level in thousandths> or noise:<seed>:<level in thousandths>
    //   envelope  steps joined by ",": <frames>x<gain in thousandths>
    // Each line: the bars, and the automatic gain's reference after that frame. After the first and the last frame also
    // every band's level in dB. Doubles are written as their 64 bits in hex.
    public static string[] Case(string name, int sampleRate, int channels, string format, int bands, string signal, string envelope) {
      var lines = new List<string>();
      int decim = Decim(sampleRate);
      var capture = Open(sampleRate, channels, Signal.Bits(format), format == "f32", decim, 0);
      Set("bands", bands); Set("gainRef", -60.0); Set("bandDb", null);

      var gains = new List<double>();
      foreach (var step in envelope.Split(',')) {
        var p = step.Split('x');
        for (int i = 0; i < int.Parse(p[0]); i++) gains.Add(int.Parse(p[1]) / 1000.0);
      }
      var parts = signal.Split('+');
      var kind = new string[parts.Length]; var step32 = new uint[parts.Length]; var level = new double[parts.Length]; var noise = new Lcg[parts.Length];
      for (int i = 0; i < parts.Length; i++) {
        var p = parts[i].Split(':');
        kind[i] = p[0]; level[i] = int.Parse(p[2]) / 1000.0;
        if (p[0] == "sine") step32[i] = (uint)((ulong.Parse(p[1]) << 32) / (ulong)sampleRate);
        else if (p[0] == "noise") noise[i] = new Lcg(uint.Parse(p[1]));
        else throw new ArgumentException("signal " + parts[i]);
      }

      lines.Add(string.Format("case {0} rate={1} channels={2} format={3} bands={4} decim={5} signal={6} envelope={7}", name, sampleRate, channels, format, bands, decim, signal, envelope));
      int perFrame = sampleRate * 33 / 1000, perPacket = sampleRate / 100, bytesPer = Signal.Bits(format) / 8;
      ulong n = 0;
      for (int frame = 0; frame < gains.Count; frame++) {
        for (int done = 0; done < perFrame; ) {
          int count = Math.Min(perPacket, perFrame - done);
          var data = new byte[count * channels * bytesPer];
          for (int f = 0; f < count; f++, n++) {
            for (int ch = 0; ch < channels; ch++) {
              double v = 0;
              for (int i = 0; i < parts.Length; i++) {
                if (kind[i] == "sine") v += level[i] * Signal.Sin(unchecked((uint)(step32[i] * n) + (uint)ch * 0x10000000u));
                else v += level[i] * ((noise[i].Next() >> 8) / 8388608.0 - 1.0);
              }
              Signal.Encode(Signal.Quantize(v * gains[frame]), format, data, (f * channels + ch) * bytesPer);
            }
          }
          capture.Add(data, count, false);
          done += count;
        }
        Call("Drain");
        var bars = (string)Call("Spectrum", new object[] { new double[bands] });
        lines.Add("frame " + bars + " " + Hex((double)Get("gainRef")));
        if (frame == 0 || frame == gains.Count - 1) {
          var sb = new StringBuilder("db");
          foreach (var db in (double[])Get("bandDb")) sb.Append(' ').Append(Hex(db));
          lines.Add(sb.ToString());
        }
      }
      return lines.ToArray();
    }

    // Packets of made-up bytes go through Drain. For 32-bit float every sample is a finite number below 1 with all of
    // its 23 fraction bits in use; for every other format the bytes are whatever the generator gives.
    // The line that follows: where the ring's write position ended up, what the decimation still holds (count, sum),
    // and every value written to the ring, in order. Floats are written as their 32 bits in hex.
    public static string[] Convert(int bits, bool isFloat, int channels, int decim, int ringPos, string packets, uint seed) {
      var capture = Open(48000 * decim, channels, bits, isFloat, decim, ringPos);
      var random = new Lcg(seed);
      int bytesPer = bits / 8, frames = 0;
      foreach (var packet in packets.Split(',')) {
        bool silent = packet.EndsWith("s");
        int count = int.Parse(packet.TrimEnd('s'));
        var data = new byte[count * channels * bytesPer];
        if (isFloat && bits == 32) {
          for (int i = 0; i < count * channels; i++) {
            uint fraction = random.Next() & 0x807FFFFFu, exponent = 100 + (random.Next() >> 16) % 27;
            Buffer.BlockCopy(BitConverter.GetBytes(fraction | (exponent << 23)), 0, data, i * 4, 4);
          }
        } else {
          for (int i = 0; i < data.Length; i++) data[i] = (byte)(random.Next() >> 24);
        }
        capture.Add(data, count, silent);
        frames += count;
      }
      Call("Drain");
      var ring = (float[])Get("ring");
      var sb = new StringBuilder();
      sb.Append("ring ").Append((int)Get("ringPos")).Append(' ').Append((int)Get("decimN")).Append(' ').Append(Hex((float)Get("decimSum")));
      for (int i = 0; i < frames / decim; i++) sb.Append(' ').Append(Hex(ring[(ringPos + i) % ring.Length]));
      return new[] {
        string.Format("convert bits={0} float={1} channels={2} decim={3} start={4} packets={5} seed={6}", bits, isFloat ? 1 : 0, channels, decim, ringPos, packets, seed),
        sb.ToString()
      };
    }

    // What ReportVolume prints for a player at this volume (a float, given as its 32 bits).
    public static string Status(uint level, bool mute) {
      return Report(new FakeVolume { Level = BitConverter.ToSingle(BitConverter.GetBytes(level), 0), Mute = mute });
    }
    public static string StatusWithoutPlayer() { return Report(null); }
    public static string StatusOfFailedRead() { return Report(new FakeVolume { Fail = true }); }
    static string Report(FakeVolume volume) {
      Set("appVolume", volume); Set("lastStatus", "");
      var console = Console.Out; var written = new StringWriter();
      Console.SetOut(written);
      try { Call("ReportVolume"); } finally { Console.SetOut(console); }
      return written.ToString().TrimEnd('\r', '\n');
    }
  }
}
'@

Add-Type -TypeDefinition ($source + "`n" + $driver.Replace('__DECIM__', $decim.Groups[1].Value))
$ref = [EdgeAudioRef.Ref]

$lines = New-Object System.Collections.Generic.List[string]
$lines.Add('# Test vectors for edge-native''s audio bridge, made by edge-native/tools/audio-golden.ps1 from the C# source inside')
$lines.Add('# apple-music-edge/helper/audio.ps1. Do not edit: run the harness again. It explains every kind of line.')

# decim <sample rate> <decimation>
foreach ($rate in 8000, 11025, 16000, 22050, 24000, 32000, 44100, 48000, 64000, 72000, 88200, 96000, 120000, 168000, 176400, 192000, 216000, 352800, 384000) {
  $lines.Add("decim $rate $($ref::Decim($rate))")
}

# name, sample rate, channels, format, bands, signal, envelope
$cases = @(
  @('sine-440',        48000, 2, 'f32',   48,  'sine:440:500',                                       '30x1000'),
  @('three-tones',     48000, 2, 'f32',   48,  'sine:60:400+sine:1000:300+sine:8000:200',            '30x1000'),
  @('noise',           48000, 2, 'f32',   48,  'noise:12345:400',                                    '30x1000'),
  @('loud-then-quiet', 48000, 2, 'f32',   48,  'sine:220:600+sine:3000:250+noise:7:100',             '10x1000,40x40,6x0'),
  @('silence',         48000, 2, 'f32',   48,  'sine:440:500',                                       '8x0'),
  @('very-quiet',      48000, 2, 'f32',   48,  'sine:1000:1+noise:99:1',                             '20x1000'),
  @('clipping',        48000, 2, 'pcm16', 48,  'sine:100:1000+sine:5000:1000',                       '12x1000'),
  @('rate-44100',      44100, 2, 'pcm16', 48,  'sine:60:400+sine:1000:300+sine:8000:200',            '30x1000'),
  @('rate-96000',      96000, 2, 'pcm24', 48,  'sine:60:400+sine:1000:300+sine:8000:200+noise:5:50', '30x1000'),
  @('rate-192000',     192000, 6, 'pcm32', 48, 'sine:60:400+sine:1000:300+sine:8000:200',            '30x1000'),
  @('rate-88200',      88200, 2, 'f32',   48,  'sine:150:300+sine:6000:300+noise:3:200',             '16x1000'),
  @('rate-22050-mono', 22050, 1, 'pcm16', 48,  'sine:300:300+noise:11:500',                          '16x1000'),
  @('bands-24',        48000, 2, 'f32',   24,  'sine:60:400+sine:1000:300+sine:8000:200',            '16x1000,8x100'),
  @('bands-96',        48000, 2, 'f32',   96,  'sine:90:300+sine:2500:300+noise:21:300',             '16x1000,8x100'),
  @('bands-1',         48000, 2, 'f32',   1,   'sine:1000:500',                                      '6x1000'),
  @('bands-256',       44100, 2, 'f32',   256, 'sine:50:300+sine:700:300+noise:8:300',               '8x1000')
)
foreach ($c in $cases) { $lines.AddRange([string[]]$ref::Case($c[0], $c[1], $c[2], $c[3], $c[4], $c[5], $c[6])) }

# bits, float, channels, decimation, where the ring's write position starts, packets (frames each, "s" marks one the
# device flagged as silent), seed. Packets that are not a whole number of decimation steps carry over to the next.
$seed = 1
foreach ($format in @(32, $true), @(16, $false), @(24, $false), @(32, $false)) {
  foreach ($channels in 1, 2, 6) {
    foreach ($decimation in 1, 2, 4) {
      $lines.AddRange([string[]]$ref::Convert($format[0], $format[1], $channels, $decimation, 0, '7,5,12,3,21', $seed++))
    }
  }
}
$lines.AddRange([string[]]$ref::Convert(32, $true, 2, 1, 8180, '10,10', $seed++))      # goes round the end of the ring
$lines.AddRange([string[]]$ref::Convert(16, $false, 2, 4, 8190, '9,9,9', $seed++))
$lines.AddRange([string[]]$ref::Convert(32, $true, 2, 2, 0, '6,5s,4,3s,6', $seed++))   # packets flagged as silent
$lines.AddRange([string[]]$ref::Convert(16, $false, 2, 1, 0, '4s,4', $seed++))
$lines.AddRange([string[]]$ref::Convert(16, $true, 2, 1, 0, '8', $seed++))             # float is only read as float at 32 bits
$lines.AddRange([string[]]$ref::Convert(24, $true, 1, 1, 0, '8', $seed++))
$lines.AddRange([string[]]$ref::Convert(8, $false, 2, 1, 0, '8', $seed++))             # formats the script reads as silence
$lines.AddRange([string[]]$ref::Convert(64, $true, 2, 2, 0, '8', $seed++))
$lines.AddRange([string[]]$ref::Convert(16, $false, 0, 1, 0, '8', $seed++))            # no channels

# status <volume as the 32 bits of a float> <muted> <the line>
$levels = New-Object System.Collections.Generic.List[uint32]
foreach ($v in 0, 1, 0.5, 0.25, 0.1, 0.3, 0.35, 0.999, 0.9994, 0.9995, 0.9996, 0.99949, 0.0004, 0.0005, 0.0006, 0.001, 0.0015, 0.0025, 0.1235, 0.1245, 0.12349999, 0.123450005,
    0.33333334, 0.6666667, 0.12890625, 0.0625, 0.03125, 0.015625, 0.0078125, 0.00390625, 0.001953125, 0.0009765625, 0.00048828125, 1e-7, 1e-10, 1e-38, 1e-45, 0.99999994, 1.0000001,
    1.5, 2, 9.9996, 99.9995, 1234.5678, 16777216, 123456789, 3e38, -0.5, -0.0004, -0.0005, -1) {
  $levels.Add([BitConverter]::ToUInt32([BitConverter]::GetBytes([single]$v), 0))
}
$levels.Add([uint32]2147483648)   # -0
$levels.Add([uint32]2143289344)   # not a number
$levels.Add([uint32]2139095040)   # infinity
$random = New-Object EdgeAudioRef.Lcg 2024
# Any float from 0 to 1, then ones that sit near a rounding step of the third decimal.
for ($i = 0; $i -lt 150; $i++) { $levels.Add([BitConverter]::ToUInt32([BitConverter]::GetBytes([single](($random.Next() -shr 8) / 16777216.0)), 0)) }
for ($i = 0; $i -lt 150; $i++) {
  $step = (($random.Next() -shr 8) % 1000) / 1000.0 + 0.0005
  $near = [BitConverter]::ToUInt32([BitConverter]::GetBytes([single]$step), 0)
  $levels.Add([uint32]($near + ($random.Next() -shr 8) % 7 - 3))
}
$i = 0
foreach ($level in $levels) { $muted = $i++ % 3 -eq 1; $lines.Add("status $($level.ToString('x8')) $([int]$muted) $($ref::Status($level, $muted))") }
$lines.Add("status none - $($ref::StatusWithoutPlayer())")
$lines.Add("status failed - $($ref::StatusOfFailedRead())")

$outPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
[IO.File]::WriteAllText($outPath, ($lines -join "`n") + "`n", (New-Object Text.UTF8Encoding $false))
"Wrote $($lines.Count) lines to $outPath"
