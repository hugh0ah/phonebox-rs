$ErrorActionPreference = 'Stop'
$mutex = New-Object System.Threading.Mutex($false, 'Global\PhoneBoxMediaHelper_v2')
if (-not $mutex.WaitOne(0)) { exit 0 }

Add-Type -AssemblyName System.Runtime.WindowsRuntime
$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
  $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
})[0]
function Await($WinRtTask, $ResultType) {
  $asTask = $asTaskGeneric.MakeGenericMethod($ResultType)
  $netTask = $asTask.Invoke($null, @($WinRtTask))
  $netTask.Wait(-1) | Out-Null
  $netTask.Result
}
[Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager, Windows.Media.Control, ContentType = WindowsRuntime] | Out-Null
$mgr = Await ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager]::RequestAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager])

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
[ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")]
class MMDeviceEnumeratorComObject { }
[Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDeviceEnumerator { int NotImpl1(); int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice endpoint); }
[Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDevice { int Activate(ref Guid id, int clsCtx, IntPtr activationParams, out IAudioEndpointVolume aev); }
[Guid("5CDF2C82-841E-4546-9722-0CF74078229A"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IAudioEndpointVolume {
  int NotImpl1(); int NotImpl2(); int GetChannelCount(out uint channelCount);
  int SetMasterVolumeLevel(float level, Guid eventContext);
  int SetMasterVolumeLevelScalar(float level, Guid eventContext);
  int GetMasterVolumeLevel(out float level);
  int GetMasterVolumeLevelScalar(out float level);
  int NotImpl3(); int NotImpl4(); int NotImpl5(); int NotImpl6();
  int SetMute([MarshalAs(UnmanagedType.Bool)] bool mute, Guid eventContext);
  int GetMute([MarshalAs(UnmanagedType.Bool)] out bool mute);
}
public static class Audio {
  private static IAudioEndpointVolume Endpoint() {
    var enumerator = (IMMDeviceEnumerator)new MMDeviceEnumeratorComObject();
    IMMDevice device; Marshal.ThrowExceptionForHR(enumerator.GetDefaultAudioEndpoint(0, 1, out device));
    var id = typeof(IAudioEndpointVolume).GUID; IAudioEndpointVolume volume;
    Marshal.ThrowExceptionForHR(device.Activate(ref id, 23, IntPtr.Zero, out volume));
    return volume;
  }
  public static int Volume() { float value; Marshal.ThrowExceptionForHR(Endpoint().GetMasterVolumeLevelScalar(out value)); return (int)Math.Round(value * 100.0f); }
  public static void SetVolume(int percent) { Marshal.ThrowExceptionForHR(Endpoint().SetMasterVolumeLevelScalar(Math.Max(0, Math.Min(100, percent)) / 100.0f, Guid.Empty)); }
  public static bool Muted() { bool value; Marshal.ThrowExceptionForHR(Endpoint().GetMute(out value)); return value; }
  public static void SetMuted(bool muted) { Marshal.ThrowExceptionForHR(Endpoint().SetMute(muted, Guid.Empty)); }
}
'@

$live = Join-Path $env:TEMP 'phonebox-live.json'
$cmdFile = Join-Path $env:TEMP 'phonebox-media-cmd.json'
$ackFile = Join-Path $env:TEMP 'phonebox-media-ack.json'
$artPath = Join-Path $env:TEMP 'phonebox-media-art'
$script:lastArtKey = ''
$script:artVersion = 0
$script:artMime = ''

function Write-Atomic($path, $text) {
  $tmp = "$path.tmp"
  [IO.File]::WriteAllText($tmp, $text, [Text.UTF8Encoding]::new($false))
  Move-Item -LiteralPath $tmp -Destination $path -Force
}

while ($true) {
  $media = [ordered]@{ app=''; title=''; artist=''; album=''; playing=$false; posMs=0; durMs=0; art=$false; artMime=''; canSeek=$false; shuffle=$false; artVersion=$script:artVersion }
  try {
    if (Test-Path -LiteralPath $cmdFile) {
      try {
        $c = Get-Content -LiteralPath $cmdFile -Raw | ConvertFrom-Json
        Remove-Item -LiteralPath $cmdFile -Force -ErrorAction SilentlyContinue
        $ok = $false
        $s = $mgr.GetCurrentSession()
        if ($c.action -eq 'volume') {
          [Audio]::SetVolume([int]$c.value)
          $ok = $true
        } elseif ($c.action -eq 'mute') {
          [Audio]::SetMuted([bool]$c.value)
          $ok = $true
        } elseif ($s) {
          switch ($c.action) {
            'playpause' { $ok = Await ($s.TryTogglePlayPauseAsync()) ([bool]) }
            'next' { $ok = Await ($s.TrySkipNextAsync()) ([bool]) }
            'prev' { $ok = Await ($s.TrySkipPreviousAsync()) ([bool]) }
            'stop' { $ok = Await ($s.TryStopAsync()) ([bool]) }
            'seek' { $ok = Await ($s.TryChangePlaybackPositionAsync([TimeSpan]::FromMilliseconds([int64]$c.value))) ([bool]) }
            'shuffle' { $ok = Await ($s.TryChangeShuffleActiveAsync([bool]$c.value)) ([bool]) }
          }
        }
        Write-Atomic $ackFile ([ordered]@{ id=$c.id; ok=$ok } | ConvertTo-Json -Compress)
      } catch { }
    }

    $s = $mgr.GetCurrentSession()
    if ($s) {
      $props = Await ($s.TryGetMediaPropertiesAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionMediaProperties])
      $pb = $s.GetPlaybackInfo()
      $tl = $s.GetTimelineProperties()
      $playing = $pb.PlaybackStatus.ToString() -eq 'Playing'
      $pos = [int64]$tl.Position.TotalMilliseconds
      $dur = [int64]($tl.EndTime - $tl.StartTime).TotalMilliseconds
      if ($playing -and $tl.LastUpdatedTime.Year -gt 2000) {
        $elapsed = [int64](([DateTimeOffset]::Now - $tl.LastUpdatedTime).TotalMilliseconds)
        if ($elapsed -gt 0) { $pos += $elapsed }
      }
      if ($dur -gt 0 -and $pos -gt $dur) { $pos = $dur }
      $media.app = $s.SourceAppUserModelId
      $media.title = $props.Title
      $media.artist = $props.Artist
      $media.album = $props.AlbumTitle
      $media.playing = $playing
      $media.posMs = $pos
      $media.durMs = $dur
      try { $media.canSeek = [bool]$pb.Controls.IsPlaybackPositionEnabled } catch { $media.canSeek = $false }
      try { $media.shuffle = [bool]$pb.IsShuffleActive } catch { $media.shuffle = $false }
      $key = "$($s.SourceAppUserModelId)|$($props.Title)|$($props.Artist)"
      if ($key -ne $script:lastArtKey) {
        $script:lastArtKey = $key
        $script:artVersion++
        $media.artVersion = $script:artVersion
        Remove-Item -LiteralPath $artPath -Force -ErrorAction SilentlyContinue
        try {
          if ($props.Thumbnail) {
            $raw = Await ($props.Thumbnail.OpenReadAsync()) ([Windows.Storage.Streams.IRandomAccessStreamWithContentType])
            $method = [System.IO.WindowsRuntimeStreamExtensions].GetMethod('AsStreamForRead', [type[]]@([Windows.Storage.Streams.IRandomAccessStream]))
            if ($method) {
              $net = $method.Invoke($null, @($raw))
              $ms = New-Object IO.MemoryStream
              $net.CopyTo($ms)
              $bytes = $ms.ToArray()
              if ($bytes.Length -gt 0 -and $bytes.Length -le 4194304) {
                [IO.File]::WriteAllBytes($artPath, $bytes)
                $media.art = $true
                $script:artMime = if ($bytes[0] -eq 0x89 -and $bytes[1] -eq 0x50) { 'image/png' } else { 'image/jpeg' }
              }
            }
          }
        } catch { }
      } elseif (Test-Path -LiteralPath $artPath) {
        $media.art = $true
        $media.artMime = $script:artMime
      }
    }
  } catch { }

  $volume = 0; $muted = $false
  try { $volume = [Audio]::Volume(); $muted = [Audio]::Muted() } catch { }
  $liveObject = [ordered]@{
    version = 2
    ts = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    media = $media
    audio = [ordered]@{ volume = $volume; muted = $muted; canControl = $true }
  }
  try { Write-Atomic $live ($liveObject | ConvertTo-Json -Compress -Depth 6) } catch { }
  Start-Sleep -Milliseconds 400
}
