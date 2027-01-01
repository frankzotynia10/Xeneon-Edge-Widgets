# Bridge to Windows' media session API (SMTC) for the Apple Music Edge helper.
# Writes one JSON line to stdout whenever the Apple Music session changes.
# Reads commands from stdin, one per line: play, pause, toggle, next, prev, seek <seconds>, shuffle on|off,
# repeat off|one|all.
param([string]$AppMatch = 'AppleMusic|iTunes|apple-music-rust')

$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Add-Type -AssemblyName System.Runtime.WindowsRuntime

$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
  $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
})[0]
function Await($op, [Type]$type) {
  $task = $asTaskGeneric.MakeGenericMethod($type).Invoke($null, @($op))
  if (-not $task.Wait(5000)) { throw 'WinRT call timed out' }
  $task.Result
}

$null = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager, Windows.Media.Control, ContentType = WindowsRuntime]
$null = [Windows.Storage.Streams.DataReader, Windows.Storage.Streams, ContentType = WindowsRuntime]
$RepeatT = [Windows.Media.MediaPlaybackAutoRepeatMode, Windows.Media, ContentType = WindowsRuntime]
# Repeat as the widget's helper names it, and as Windows does.
$RepeatModes = @{ off = $RepeatT::None; one = $RepeatT::Track; all = $RepeatT::List }
$RepeatNames = @{ None = 'off'; Track = 'one'; List = 'all' }
Add-Type -AssemblyName System.Drawing
$ArtSize = 400
$AsStreamForRead = [System.IO.WindowsRuntimeStreamExtensions].GetMethod('AsStreamForRead', [Type[]]@([Windows.Storage.Streams.IInputStream]))
$MgrT =[Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager]
$PropsT = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionMediaProperties]
$mgr = Await ($MgrT::RequestAsync()) $MgrT

function Find-Session {
  foreach ($s in $mgr.GetSessions()) { if ($s.SourceAppUserModelId -match $AppMatch) { return $s } }
  return $null
}

function Read-Thumbnail($ref) {
  if (-not $ref) { return $null }
  $src = $null; $img = $null; $bmp = $null
  try {
    $stream = Await ($ref.OpenReadAsync()) ([Windows.Storage.Streams.IRandomAccessStreamWithContentType])
    # PowerShell can't call interface methods on WinRT COM objects directly; reflection does the cast.
    $src = $AsStreamForRead.Invoke($null, @($stream))
    $ms = New-Object IO.MemoryStream
    $src.CopyTo($ms)
    if ($ms.Length -eq 0) { return $null }
    $ms.Position = 0
    # Apple Music hands over ~800 KB artwork; shrink it so the widget gets a small JPEG.
    $img = [System.Drawing.Image]::FromStream($ms)
    $side = [math]::Min($ArtSize, [math]::Max($img.Width, $img.Height))
    $bmp = New-Object System.Drawing.Bitmap($side, $side)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.DrawImage($img, 0, 0, $side, $side)
    $g.Dispose()
    $out = New-Object IO.MemoryStream
    $enc = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object { $_.MimeType -eq 'image/jpeg' }
    $ep = New-Object System.Drawing.Imaging.EncoderParameters(1)
    $ep.Param[0] = New-Object System.Drawing.Imaging.EncoderParameter([System.Drawing.Imaging.Encoder]::Quality, [long]88)
    $bmp.Save($out, $enc, $ep)
    return 'data:image/jpeg;base64,' + [Convert]::ToBase64String($out.ToArray())
  } catch {
    [Console]::Error.WriteLine("artwork failed: $($_.Exception.Message)")
    return $null
  } finally {
    if ($bmp) { $bmp.Dispose() }; if ($img) { $img.Dispose() }; if ($src) { $src.Dispose() }
  }
}

function Emit($obj) { [Console]::Out.WriteLine(($obj | ConvertTo-Json -Compress -Depth 4)); [Console]::Out.Flush() }

$lastKey = $null
$polls = 0
$lastJson = $null
$art = $null
$artRetryAt = $null; $artTries = 0
$stdin = New-Object IO.StreamReader([Console]::OpenStandardInput(), [Text.Encoding]::UTF8)
$stdinTask = $stdin.ReadLineAsync()

while ($true) {
  # --- commands from the Node helper ---
  while ($stdinTask.IsCompleted) {
    $cmd = $stdinTask.Result
    if ($null -eq $cmd) { exit 0 }  # parent closed stdin
    $s = Find-Session
    if ($s) {
      try {
        $verb, $arg = $cmd.Trim() -split ' ', 2
        switch ($verb) {
          'toggle' { $null = Await ($s.TryTogglePlayPauseAsync()) ([bool]) }
          'play'   { $null = Await ($s.TryPlayAsync()) ([bool]) }
          'pause'  { $null = Await ($s.TryPauseAsync()) ([bool]) }
          'next'   { $null = Await ($s.TrySkipNextAsync()) ([bool]) }
          'prev'   { $null = Await ($s.TrySkipPreviousAsync()) ([bool]) }
          'seek'   {
            # Windows counts in 100 ns ticks. The [double] cast always reads "." as the decimal point.
            if (-not (Await ($s.TryChangePlaybackPositionAsync([long]([double]$arg * 1e7))) ([bool]))) { throw 'the player refused it' }
          }
          # Both name what to change to, never "the other one": a line that comes twice, or late, must not flip it back.
          'shuffle' {
            $word = "$arg".Trim()
            if ($word -ne 'on' -and $word -ne 'off') { throw "`"$word`" is not on or off" }
            if (-not (Await ($s.TryChangeShuffleActiveAsync($word -eq 'on')) ([bool]))) { throw 'the player refused it' }
          }
          'repeat' {
            $word = "$arg".Trim()
            if (-not $RepeatModes.ContainsKey($word)) { throw "`"$word`" is not off, one or all" }
            if (-not (Await ($s.TryChangeAutoRepeatModeAsync($RepeatModes[$word])) ([bool]))) { throw 'the player refused it' }
          }
        }
      } catch { [Console]::Error.WriteLine("command $cmd failed: $($_.Exception.Message)") }
    }
    $stdinTask = $stdin.ReadLineAsync()
  }

  # --- current state ---
  try {
    $s = Find-Session
    if (-not $s) {
      $out = @{ type = 'state'; active = $false }
      $lastKey = $null; $art = $null
    } else {
      $p = Await ($s.TryGetMediaPropertiesAsync()) $PropsT
      $pb = $s.GetPlaybackInfo()
      $tl = $s.GetTimelineProperties()
      $key = "$($p.Title)|$($p.Artist)|$($p.AlbumTitle)"
      $artChanged = $false
      if ($key -ne $lastKey) {
        $art = Read-Thumbnail $p.Thumbnail
        # Apple Music sometimes publishes the title before the artwork; retry once shortly after.
        if (-not $art -and $p.Thumbnail) { Start-Sleep -Milliseconds 400; $art = Read-Thumbnail $p.Thumbnail }
        $lastKey = $key; $artChanged = $true
        $artTries = 0; $artRetryAt = (Get-Date).AddSeconds(2)
        if (-not $p.Thumbnail) { [Console]::Error.WriteLine("no artwork offered yet for $($p.Title)") }
      } elseif (-not $art -and $p.Thumbnail -and $artTries -lt 2 -and (Get-Date) -ge $artRetryAt) {
        # apple-music-rust hands over a web address, which can be slow. Only two tries: a failed one can hold up the buttons.
        $artTries++
        $art = Read-Thumbnail $p.Thumbnail
        $artRetryAt = (Get-Date).AddSeconds(2)
        if ($art) { $artChanged = $true }
      }
      $shuffle = $pb.IsShuffleActive
      if ($null -ne $shuffle) { $shuffle = [bool]$shuffle }
      $out = @{
        type = 'state'; active = $true
        app = $s.SourceAppUserModelId
        title = $p.Title; artist = $p.Artist; album = $p.AlbumTitle
        status = [string]$pb.PlaybackStatus
        canNext = [bool]$pb.Controls.IsNextEnabled; canPrev = [bool]$pb.Controls.IsPreviousEnabled
        canShuffle = [bool]$pb.Controls.IsShuffleEnabled; canRepeat = [bool]$pb.Controls.IsRepeatEnabled
        # Both are null when the player doesn't say.
        shuffle = $shuffle; repeat = $RepeatNames["$($pb.AutoRepeatMode)"]
        position = [math]::Round($tl.Position.TotalSeconds, 2)
        duration = [math]::Round(($tl.EndTime - $tl.StartTime).TotalSeconds, 2)
        updatedAt = $tl.LastUpdatedTime.ToUnixTimeMilliseconds()
        trackKey = $key
      }
    }
    $json = $out | ConvertTo-Json -Compress -Depth 4
    if ($json -ne $lastJson -or $artChanged) {
      $lastJson = $json
      if ($out.active -and $artChanged) { $out.art = $art }
      Emit $out
    }
  } catch {
    [Console]::Error.WriteLine("poll failed: $($_.Exception.Message)")
  }
  # Each poll leaves WinRT objects whose real size .NET can't see, so it rarely collects them and the process
  # drifted to 1 GB over a week. A collection every 10 seconds keeps it flat at about 80 MB.
  if (++$polls % 25 -eq 0) { [GC]::Collect(); [GC]::WaitForPendingFinalizers() }
  Start-Sleep -Milliseconds 400
}
