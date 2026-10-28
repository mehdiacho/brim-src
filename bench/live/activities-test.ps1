# The download, call and recording live activities, on the pill and the Sun. Fakes all three: a
# growing `brim-test.zip.crdownload` in Downloads, and two stand-in apps (copies of ping.exe in
# %TEMP%\BrimTest, named Teams.exe and Obs.exe, left running) marked "in use" in the privacy consent
# store (HKCU, under NonPackaged). Shoots each activity on its own (the other two switched off in
# settings), then all three for each style (stacked, split, take turns), the open Sun panel, the
# download finishing, and the call going once its app is killed with its record still open. Everything
# it made is removed, the cursor put back and settings.txt restored.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [string[]]$Shapes = ('pill', 'sun'), [string[]]$Styles = ('stacked', 'split', 'rotate'))
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class W {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, IntPtr e);
}
'@
[W]::SetProcessDPIAware() | Out-Null
$scale = 1.5
$out = Join-Path $PSScriptRoot 'activities'
New-Item -ItemType Directory -Force $out | Out-Null
function brim { $h = [W]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function wrect { $r = New-Object W+RECT; [W]::GetWindowRect((brim), [ref]$r) | Out-Null; $r }
function shot($name, $tall = 110) {
  $r = wrect; $w = $r.R - $r.L; $h = [Math]::Min([int]($tall * $scale), $r.B - $r.T)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose()
  $b.Save((Join-Path $out "$name.png")); $b.Dispose()
}
function lpar($x, $y) { [IntPtr](([int]($y * $scale) -shl 16) -bor ([int]($x * $scale) -band 0xFFFF)) }
function point($x, $y) {
  $r = wrect; [W]::SetCursorPos($r.L + [int]($x * $scale), $r.T + [int]($y * $scale)) | Out-Null
  [W]::PostMessageW((brim), 0x0200, [IntPtr]0, (lpar $x $y)) | Out-Null   # WM_MOUSEMOVE
  [W]::mouse_event(1, 0, 0, 0, [IntPtr]::Zero)
}
$settings = "$env:LOCALAPPDATA\Brim\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
function start-brim($shape, $style, $only) {
  # The old one must be gone before the new one starts, or the new one finds it and quits.
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force -PassThru | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
  Start-Sleep -Milliseconds 500
  $on = { param($k) if (-not $only -or $only -eq $k) { 1 } else { 0 } }
  $keep = (Get-Content $backup) | Where-Object { $_ -notmatch '^(shape|together|toast_style|notch_edge|notch_x|corner_island|minimal|live_\w+)=' }
  $keep + "shape=$shape" + "together=$style" + 'toast_style=notch' + 'notch_edge=top' + 'notch_x=0' + 'corner_island=0' + 'minimal=0' +
    "live_downloads=$(& $on 'download')" + "live_calls=$(& $on 'call')" + "live_recording=$(& $on 'record')" | Set-Content $settings
  for ($try = 0; $try -lt 3 -and [W]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $try++) {
    Start-Process $Exe | Out-Null
    for ($i = 0; $i -lt 40 -and [W]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  }
  [W]::SetCursorPos(400, 900) | Out-Null
  Start-Sleep -Seconds 4
}

$store = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore'
# Brim only counts a record while its app runs, so each fake has a real process behind it.
$fakeDir = Join-Path $env:TEMP 'BrimTest'
$teams = Join-Path $fakeDir 'Teams.exe'; $obs = Join-Path $fakeDir 'Obs.exe'
$fakes = @("$store\microphone\NonPackaged\$($teams.Replace('\', '#'))", "$store\graphicsCaptureWithoutBorder\NonPackaged\$($obs.Replace('\', '#'))")
$standIns = @()
$downloads = (New-Object -ComObject Shell.Application).NameSpace('shell:Downloads').Self.Path
$partial = Join-Path $downloads 'brim-test.zip.crdownload'; $final = Join-Path $downloads 'brim-test.zip'
$cursor = New-Object W+POINT; [W]::GetCursorPos([ref]$cursor) | Out-Null
Copy-Item $settings $backup -Force
$writer = $null
try {
  New-Item -ItemType Directory $fakeDir -Force | Out-Null
  foreach ($e in $teams, $obs) {
    Copy-Item "$env:WINDIR\System32\PING.EXE" $e -Force
    $standIns += Start-Process $e -ArgumentList '-n', '3600', '127.0.0.1' -WindowStyle Hidden -PassThru
  }
  foreach ($k in $fakes) {
    New-Item -Path $k -Force | Out-Null
    New-ItemProperty -Path $k -Name LastUsedTimeStart -PropertyType QWord -Value ([DateTime]::UtcNow.AddSeconds(-75).ToFileTimeUtc()) -Force | Out-Null
    New-ItemProperty -Path $k -Name LastUsedTimeStop -PropertyType QWord -Value 0 -Force | Out-Null
  }
  # The download grows by 300 KB every half second.
  $writer = Start-Job -ArgumentList $partial {
    param($p)
    $chunk = New-Object byte[] 300000
    while ($true) { $f = [IO.File]::Open($p, 'Append'); $f.Write($chunk, 0, $chunk.Length); $f.Close(); Start-Sleep -Milliseconds 500 }
  }
  Start-Sleep -Seconds 2

  foreach ($shape in $Shapes) {
    foreach ($a in 'download', 'call', 'record') { start-brim $shape 'stacked' $a; shot "$shape-$a" }
    foreach ($s in $Styles) {
      start-brim $shape $s $null
      shot "$shape-all-$s"
      if ($s -eq 'rotate') { Start-Sleep -Seconds 9; shot "$shape-all-$s-2" }
    }
    if ($shape -eq 'sun') {
      start-brim $shape 'stacked' $null
      point 350 12; Start-Sleep -Milliseconds 400; point 350 14; Start-Sleep -Seconds 1.5
      shot 'sun-open' 200
      [W]::SetCursorPos(400, 900) | Out-Null; Start-Sleep -Seconds 1.5
    }
  }
  # Finish the download: the partial file becomes the real one.
  start-brim $Shapes[-1] 'stacked' 'download'
  Stop-Job $writer; Remove-Job $writer; $writer = $null
  Move-Item $partial $final -Force
  Start-Sleep -Seconds 1.5
  shot "$($Shapes[-1])-download-done"
  # The call's app dies without writing its stop: the call should go within Brim's 10 s recheck.
  start-brim $Shapes[-1] 'stacked' 'call'
  shot "$($Shapes[-1])-call-before-crash"
  $standIns[0] | Stop-Process -Force
  Start-Sleep -Seconds 12
  shot "$($Shapes[-1])-call-after-crash"
} finally {
  if ($writer) { Stop-Job $writer; Remove-Job $writer }
  foreach ($k in $fakes) { Remove-Item -Path $k -Recurse -Force -ErrorAction SilentlyContinue }
  $standIns | Stop-Process -Force -ErrorAction SilentlyContinue
  Start-Sleep -Milliseconds 300
  Remove-Item $fakeDir -Recurse -Force -ErrorAction SilentlyContinue
  Remove-Item $partial, $final -Force -ErrorAction SilentlyContinue
  [W]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Copy-Item $backup $settings -Force; Remove-Item $backup
}
