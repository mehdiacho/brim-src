# What the collapsed bar shows, one combination of the "Notch bar" settings at a time. Backs up
# settings.txt, writes each combination into it, restarts Brim with the pointer away from the
# notch, and shoots the top of the window. Run it once with music playing (the live bar and its
# record) and once without (the resting bar). The lyrics view is turned off so the lyric pill
# doesn't take the bar's place. All shots go into one contact sheet,
# bar-sheet.png. Messages go to Brim's window only; the cursor is put back where it was, and
# settings.txt is restored.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [string]$Tag = '')
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class H {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
}
'@
[H]::SetProcessDPIAware() | Out-Null
$scale = 1.5
function brim { $h = [H]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function wrect { $r = New-Object H+RECT; [H]::GetWindowRect((brim), [ref]$r) | Out-Null; $r }
function lpar($x, $y) { [IntPtr](([int]($y * $scale) -shl 16) -bor ([int]($x * $scale) -band 0xFFFF)) }
# The middle 360 x 34 DIPs at the top of the window: room for the widest bar.
function grab {
  $r = wrect; $w = [int](360 * $scale); $h = [int](34 * $scale)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen($r.L + [int](170 * $scale), $r.T, 0, 0, $b.Size); $g.Dispose(); $b
}
$combos = [ordered]@{
  'default'            = @{ bar_battery = 1; bar_percent = 0; bar_time = 1; bar_date = 0; bar_record = 1 }
  'everything'         = @{ bar_battery = 1; bar_percent = 1; bar_time = 1; bar_date = 1; bar_record = 1 }
  'time only'          = @{ bar_battery = 0; bar_percent = 0; bar_time = 1; bar_date = 0; bar_record = 0 }
  'battery and %'      = @{ bar_battery = 1; bar_percent = 1; bar_time = 0; bar_date = 0; bar_record = 0 }
  'record only'        = @{ bar_battery = 0; bar_percent = 0; bar_time = 0; bar_date = 0; bar_record = 1 }
  'all off (pill)'     = @{ bar_battery = 0; bar_percent = 0; bar_time = 0; bar_date = 0; bar_record = 0 }
}
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
$cursor = New-Object H+POINT; [H]::GetCursorPos([ref]$cursor) | Out-Null
Copy-Item $settings $backup -Force
$shots = @()
try {
  $keep = (Get-Content $backup) | Where-Object { $_ -notmatch '^(bar_\w+|toast_style|mascot|minimal|shape|lyrics_view)=' }
  foreach ($name in $combos.Keys) {
    Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
    $c = $combos[$name]
    $keep + 'toast_style=bell' + 'mascot=0' + 'minimal=0' + 'shape=pill' + 'lyrics_view=0' +($c.Keys | ForEach-Object { "$_=$($c[$_])" }) | Set-Content $settings
    Start-Process $Exe; Start-Sleep -Seconds 4
    # The pointer well away from the notch, and Brim told so.
    $r = wrect; [H]::SetCursorPos($r.L + 20, $r.B + 200) | Out-Null
    [H]::PostMessageW((brim), 0x02A3, [IntPtr]0, [IntPtr]0) | Out-Null   # WM_MOUSELEAVE
    Start-Sleep -Seconds 2
    $shots += , @($name, (grab))
    "  $name"
  }
} finally {
  [H]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Copy-Item $backup $settings -Force; Remove-Item $backup
}
# Contact sheet: each shot with its name on the left.
$label = 150; $sw = $shots[0][1].Width; $sh = $shots[0][1].Height
$sheet = New-Object Drawing.Bitmap ($label + $sw), ($sh * $shots.Count)
$g = [Drawing.Graphics]::FromImage($sheet); $g.Clear([Drawing.Color]::FromArgb(40, 40, 46))
$font = New-Object Drawing.Font 'Segoe UI', 11
for ($i = 0; $i -lt $shots.Count; $i++) {
  $g.DrawImage($shots[$i][1], $label, $i * $sh)
  $g.DrawString($shots[$i][0], $font, [Drawing.Brushes]::White, 6, $i * $sh + 14)
  $shots[$i][1].Dispose()
}
$g.Dispose()
$out = Join-Path $PSScriptRoot "bar-sheet$Tag.png"; $sheet.Save($out); $sheet.Dispose()
"saved $out"
