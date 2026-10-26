# The font setting. Backs up settings.txt and, for each font, opens Brim with new notifications
# under a bell (so none can cover the panel), shoots the resting bar, each page of the open panel,
# and the Media page with the lyrics column, then puts them on one sheet per font
# (`font\<font>-sheet.png`). It only hovers over Brim's window, never clicks. The cursor is put
# back and settings.txt restored.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe',
      [string[]]$Fonts = ('segoe_variable', 'segoe_ui', 'bahnschrift', 'cascadia'), [int[]]$Pages = 0..5)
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
$out = Join-Path $PSScriptRoot 'font'
New-Item -ItemType Directory -Force $out | Out-Null
function brim { $h = [W]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function wrect { $r = New-Object W+RECT; [W]::GetWindowRect((brim), [ref]$r) | Out-Null; $r }
function shot($name) {
  $r = wrect; $w = [int](700 * $scale); $h = [int](180 * $scale)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose()
  $file = Join-Path $out "$name.png"; $b.Save($file); $b.Dispose(); $file
}
function lpar($x, $y) { [IntPtr](([int]($y * $scale) -shl 16) -bor ([int]($x * $scale) -band 0xFFFF)) }
function point($x, $y) {
  $r = wrect; [W]::SetCursorPos($r.L + [int]($x * $scale), $r.T + [int]($y * $scale)) | Out-Null
  [W]::PostMessageW((brim), 0x0200, [IntPtr]0, (lpar $x $y)) | Out-Null   # WM_MOUSEMOVE
  [W]::mouse_event(1, 0, 0, 0, [IntPtr]::Zero)   # a real move of no distance keeps the panel open
}
# Every shot of one font, one under the other at half size, with the font's name on top.
function sheet($font, $files) {
  $cw = [int](700 * $scale / 2); $ch = [int](180 * $scale / 2); $top = 28
  $b = New-Object Drawing.Bitmap $cw, ($top + $ch * $files.Count); $g = [Drawing.Graphics]::FromImage($b)
  $g.Clear([Drawing.Color]::FromArgb(40, 40, 44)); $g.InterpolationMode = 'HighQualityBicubic'
  $g.DrawString($font, (New-Object Drawing.Font 'Segoe UI', 11), [Drawing.Brushes]::White, 8, 5)
  for ($i = 0; $i -lt $files.Count; $i++) {
    $img = [Drawing.Image]::FromFile($files[$i]); $g.DrawImage($img, 0, $top + $i * $ch, $cw, $ch); $img.Dispose()
  }
  $g.Dispose(); $b.Save((Join-Path $out "$font-sheet.png")); $b.Dispose()
}
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
function start-brim($page, $font, $lyrics) {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 1500
  $keep = (Get-Content $backup) | Where-Object { $_ -notmatch '^(page|toast_style|lyrics_view|font)=' }
  $keep + "page=$page" + 'toast_style=bell' + "lyrics_view=$lyrics" + "font=$font" | Set-Content $settings
  $script:proc = Start-Process $Exe -PassThru
  for ($i = 0; $i -lt 40 -and [W]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  Start-Sleep -Seconds 4
}
function away { [W]::SetCursorPos(400, 900) | Out-Null; Start-Sleep -Milliseconds 1200 }
function open-panel { point 350 12; Start-Sleep -Milliseconds 400; point 350 14; Start-Sleep -Seconds 1.5 }
$cursor = New-Object W+POINT; [W]::GetCursorPos([ref]$cursor) | Out-Null
Copy-Item $settings $backup -Force
try {
  foreach ($f in $Fonts) {
    $files = @()
    foreach ($p in $Pages) {
      start-brim $p $f 0
      if ($p -eq $Pages[0]) { away; $files += shot "$f-rest" }
      open-panel; point 350 60; Start-Sleep -Milliseconds 600; $files += shot "$f-page$p"
    }
    # The lyrics column only shows while a song plays.
    start-brim 0 $f 1
    open-panel; point 350 60; Start-Sleep -Milliseconds 600; $files += shot "$f-lyrics"
    sheet $f $files
  }
} finally {
  [W]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Copy-Item $backup $settings -Force; Remove-Item $backup
}
