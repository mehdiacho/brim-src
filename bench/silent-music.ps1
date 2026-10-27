# Plays a silent track through the WinRT MediaPlayer, so Windows' media session list (what Brim
# and Nusa read) shows something playing without any sound. Runs until killed, or -Seconds.
# Usage: powershell -NoProfile -File bench\silent-music.ps1 [-Seconds 600]
param([int]$Seconds = 3600)
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$wav = Join-Path $env:TEMP 'brim-bench-silence.wav'
if (-not (Test-Path $wav)) {
  # 4 minutes of 8 kHz 8-bit mono silence (value 128).
  $n = 8000 * 240
  $f = [IO.File]::Create($wav); $w = New-Object IO.BinaryWriter $f
  $w.Write([Text.Encoding]::ASCII.GetBytes('RIFF')); $w.Write([int](36 + $n)); $w.Write([Text.Encoding]::ASCII.GetBytes('WAVEfmt '))
  $w.Write([int]16); $w.Write([int16]1); $w.Write([int16]1); $w.Write([int]8000); $w.Write([int]8000); $w.Write([int16]1); $w.Write([int16]8)
  $w.Write([Text.Encoding]::ASCII.GetBytes('data')); $w.Write([int]$n); $w.Write((New-Object byte[] $n | ForEach-Object { 128 }) -as [byte[]]); $w.Close()
}
[Windows.Media.Playback.MediaPlayer,Windows.Media,ContentType=WindowsRuntime] | Out-Null
[Windows.Media.Core.MediaSource,Windows.Media.Core,ContentType=WindowsRuntime] | Out-Null
[Windows.Storage.StorageFile,Windows.Storage,ContentType=WindowsRuntime] | Out-Null
$p = New-Object Windows.Media.Playback.MediaPlayer
$p.IsLoopingEnabled = $true
$p.Source = [Windows.Media.Core.MediaSource]::CreateFromUri([Uri]$wav)
$u = $p.SystemMediaTransportControls.DisplayUpdater
$u.Type = [Windows.Media.MediaPlaybackType]::Music
$u.MusicProperties.Title = 'Bench silence'
$u.MusicProperties.Artist = 'Brim bench'
$u.Update()
$p.Play()
Start-Sleep -Seconds $Seconds
