# The width setting. Backs up settings.txt and, for each width, opens Brim with new notifications
# under a bell (so none can cover the panel), shoots the resting bar, then each page of the open
# panel in turn, and the Water page's settings (the narrowest column). Clicks go only to Brim's window,
# and only to the Water page's Settings button. The cursor is put back and settings.txt restored.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [int[]]$Widths = (-20, 0, 60), [int[]]$Pages = 0..5)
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
$out = Join-Path $PSScriptRoot 'width'
New-Item -ItemType Directory -Force $out | Out-Null
function brim { $h = [W]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function wrect { $r = New-Object W+RECT; [W]::GetWindowRect((brim), [ref]$r) | Out-Null; $r }
function shot($name) {
  $r = wrect; $w = [int](700 * $scale); $h = [int](180 * $scale)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose()
  $b.Save((Join-Path $out "$name.png")); $b.Dispose()
}
function lpar($x, $y) { [IntPtr](([int]($y * $scale) -shl 16) -bor ([int]($x * $scale) -band 0xFFFF)) }
function point($x, $y) {
  $r = wrect; [W]::SetCursorPos($r.L + [int]($x * $scale), $r.T + [int]($y * $scale)) | Out-Null
  [W]::PostMessageW((brim), 0x0200, [IntPtr]0, (lpar $x $y)) | Out-Null   # WM_MOUSEMOVE
  [W]::mouse_event(1, 0, 0, 0, [IntPtr]::Zero)   # a real move of no distance keeps the panel open
}
function click($x, $y) {
  point $x $y; Start-Sleep -Milliseconds 150
  [W]::PostMessageW((brim), 0x0201, [IntPtr]1, (lpar $x $y)) | Out-Null
  [W]::PostMessageW((brim), 0x0202, [IntPtr]0, (lpar $x $y)) | Out-Null
  Start-Sleep -Milliseconds 400
}
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
function start-brim($page, $width) {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 1500
  $keep = (Get-Content $backup) | Where-Object { $_ -notmatch '^(page|toast_style|lyrics_view|bar_width)=' }
  $keep + "page=$page" + 'toast_style=bell' + 'lyrics_view=0' + "bar_width=$width" | Set-Content $settings
  $script:proc = Start-Process $Exe -PassThru
  for ($i = 0; $i -lt 40 -and [W]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  Start-Sleep -Seconds 4
}
function away { [W]::SetCursorPos(400, 900) | Out-Null; Start-Sleep -Milliseconds 1200 }
function open-panel { point 350 12; Start-Sleep -Milliseconds 400; point 350 14; Start-Sleep -Seconds 1.5 }
$cursor = New-Object W+POINT; [W]::GetCursorPos([ref]$cursor) | Out-Null
Copy-Item $settings $backup -Force
try {
  foreach ($w in $Widths) {
    foreach ($p in $Pages) {
      start-brim $p $w
      if ($p -eq $Pages[0]) { away; shot "w$w-rest" }
      open-panel; point 350 60; Start-Sleep -Milliseconds 600; shot "w$w-page$p"
      if ($p -eq 2) {
        # Water: its Settings button sits 106 in from the content's left edge, 112 down.
        $cl = 350 - (500 + $w) / 2 + 36
        click ($cl + 158) 126; point 350 60; Start-Sleep -Milliseconds 600; shot "w$w-page2-settings"
      }
    }
  }
} finally {
  [W]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Copy-Item $backup $settings -Force; Remove-Item $backup
}
