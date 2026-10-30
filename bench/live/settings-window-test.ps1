# The settings window (#55). Backs up settings.txt, then for each theme starts Brim with BRIM_THEME
# set (Windows' own theme is left alone), opens the window the way a second launch does (posting
# WM_SETTINGS to BrimWindow) and shoots every section. In the dark run it also makes two live
# changes from the keyboard (the next shape, then the widest notch) and shoots the window with the
# notch beside it, then the slimmed tray menu. Keys go only to Brim's own windows, by PostMessage.
# -Clipboard also turns on the clipboard and mic modules, makes test copies, shoots the
# Studio modules section scrolled down to the clipboard's list, and checks that a Copy row puts back
# the entry it shows after the list has moved (text on the clipboard is put back after;
# anything else can't be, and the output says so).
# Shots land in bench\live\settings-window\. The cursor is put back and settings.txt restored.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [string[]]$Themes = ('dark', 'light'), [switch]$Clipboard)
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
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll")] public static extern bool IsClipboardFormatAvailable(uint f);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint f);
}
'@
[W]::SetProcessDPIAware() | Out-Null
$out = Join-Path $PSScriptRoot 'settings-window'
New-Item -ItemType Directory -Force $out | Out-Null
$sections = 'notch', 'bar', 'live', 'notifications', 'lyrics', 'look', 'modules', 'addons', 'phone', 'updates', 'about'
function find($class) { [W]::FindWindowW($class, [NullString]::Value) }
function rect($h) { $r = New-Object W+RECT; [W]::GetWindowRect($h, [ref]$r) | Out-Null; $r }
function grab($l, $t, $r, $b, $name) {
  $bmp = New-Object Drawing.Bitmap ($r - $l), ($b - $t); $g = [Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($l, $t, 0, 0, $bmp.Size); $g.Dispose(); $bmp.Save((Join-Path $out "$name.png")); $bmp.Dispose()
  "shot $name"
}
function shot($name) { $r = rect (find 'BrimSettings'); grab $r.L $r.T $r.R $r.B $name }
# The settings window and the top of the screen, where the notch rests.
function shot-with-notch($name) {
  $r = rect (find 'BrimSettings'); $n = rect (find 'BrimWindow')
  grab ([Math]::Min($r.L, $n.L)) 0 ([Math]::Max($r.R, $n.R)) $r.B $name
}
function key($vk) {
  $h = find 'BrimSettings'
  [W]::PostMessageW($h, 0x0100, [IntPtr]$vk, [IntPtr]1) | Out-Null   # WM_KEYDOWN
  Start-Sleep -Milliseconds 250
}
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
function start-brim($theme, [string[]]$extra = @()) {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 1500
  # Notifications wait under a bell, so none covers the notch in the shots. banners=0 so a killed
  # test Brim can't leave other apps' Windows banners switched off. mascot=0, since the resting
  # mascot keeps its own size and would hide the width change.
  $keep = (Get-Content $backup) | Where-Object { $_ -notmatch '^(toast_style|lyrics_view|banners|mascot)=' }
  if ($extra) { $keep = $keep | Where-Object { $_ -notmatch '^modules=' } }
  $keep + 'toast_style=bell' + 'lyrics_view=0' + 'banners=0' + 'mascot=0' + $extra | Set-Content $settings
  $env:BRIM_THEME = $theme
  Start-Process $Exe | Out-Null
  Remove-Item Env:BRIM_THEME
  for ($i = 0; $i -lt 40 -and (find 'BrimWindow') -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  Start-Sleep -Seconds 3
}
function open-settings {
  [W]::PostMessageW((find 'BrimWindow'), 0x8028, [IntPtr]0, [IntPtr]0) | Out-Null   # WM_SETTINGS
  for ($i = 0; $i -lt 20 -and (find 'BrimSettings') -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  if ((find 'BrimSettings') -eq [IntPtr]::Zero) { throw 'the settings window did not open' }
  # Brim's own window, held above others while it is shot (no size, move or activation change).
  [W]::SetWindowPos((find 'BrimSettings'), [IntPtr](-1), 0, 0, 0, 0, 0x13) | Out-Null
  Start-Sleep -Milliseconds 800
}
function wheel($ticks) {
  $h = find 'BrimSettings'; $r = rect $h
  $at = [IntPtr]((([int](($r.T + $r.B) / 2)) -shl 16) -bor ([int](($r.L + $r.R) / 2) -band 0xFFFF))
  for ($i = 0; $i -lt $ticks; $i++) { [W]::PostMessageW($h, 0x020A, [IntPtr](-120 -shl 16), $at) | Out-Null; Start-Sleep -Milliseconds 120 }   # WM_MOUSEWHEEL, down
  Start-Sleep -Milliseconds 700
}
$cursor = New-Object W+POINT; [W]::GetCursorPos([ref]$cursor) | Out-Null
# Only text can be put back, so it's saved only when the clipboard holds text (CF_UNICODETEXT).
$clipText = $Clipboard -and [W]::IsClipboardFormatAvailable(13)
$clip = if ($clipText) { Get-Clipboard -Raw }
[W]::SetCursorPos(400, 900) | Out-Null
Copy-Item $settings $backup -Force
try {
  foreach ($theme in $Themes) {
    start-brim $theme
    open-settings
    # The keyboard starts on the sidebar; Down moves to the next section.
    for ($i = 0; $i -lt $sections.Count; $i++) {
      if ($i -gt 0) { key 0x28 }
      Start-Sleep -Milliseconds 500
      shot "$theme-$($i + 1)-$($sections[$i])"
    }
    if ($theme -ne $Themes[0]) { continue }
    key 0x24; Start-Sleep -Milliseconds 400   # Home: back to Notch
    shot-with-notch "$theme-live-0-before"
    # Right onto the Shape row, then the other shape: Left from Half-sun (the last), Right from Pill.
    $sun = (Get-Content $settings) -contains 'shape=sun'
    key 0x27; if ($sun) { key 0x25 } else { key 0x27 }
    Start-Sleep -Milliseconds 1200
    shot-with-notch "$theme-live-1-shape"
    key 0x28; key 0x28; key 0x28; key 0x28     # Down past ears, corners and radius to Width
    key 0x23                                   # End: the widest
    Start-Sleep -Milliseconds 1200
    shot-with-notch "$theme-live-2-width"
    "settings.txt was shape=$(if ($sun) { 'sun' } else { 'pill' }); now: " + ((Get-Content $settings) -match '^(shape|bar_width)=' -join ', ')
    # The tray menu, opened the way a right-click on the tray icon does.
    $sw = [W]::GetSystemMetrics(0); $sh = [W]::GetSystemMetrics(1)
    [W]::SetCursorPos($sw - 300, $sh - 20) | Out-Null
    [W]::PostMessageW((find 'BrimWindow'), 0x8014, [IntPtr]0, [IntPtr]0x205) | Out-Null
    Start-Sleep -Milliseconds 900
    $m = find 'BrimMenu'
    if ($m -eq [IntPtr]::Zero) { 'no tray menu' } else { $r = rect $m; grab $r.L $r.T $r.R $r.B "$theme-tray-menu" }
    [W]::PostMessageW($m, 0x0100, [IntPtr]0x1B, [IntPtr]1) | Out-Null   # Esc closes it
    [W]::SetCursorPos(400, 900) | Out-Null
    Start-Sleep -Milliseconds 500
  }
  if ($Clipboard) {
    start-brim $Themes[0] @('modules=mic:left,clipboard:right')
    Set-Clipboard -Value "Brim settings test copy`nsecond line"; Start-Sleep -Milliseconds 800
    open-settings
    for ($i = 0; $i -lt 6; $i++) { key 0x28 }   # Down to Studio modules
    Start-Sleep -Milliseconds 500
    shot "$($Themes[0])-modules-notes"
    wheel 12
    shot "$($Themes[0])-modules-clipboard"
    # A Copy row puts back the entry it shows, and the keyboard stays on that entry when the list
    # moves: with B, A listed, focus A's row, copy C "from another app" (the list is now C, B, A,
    # and A's row one further down), and press Enter. Going by place, that would put back B.
    Set-Clipboard -Value 'Brim test A'; Start-Sleep -Milliseconds 800
    Set-Clipboard -Value 'Brim test B'; Start-Sleep -Milliseconds 800
    key 0x27                                     # Right: onto the first row
    for ($i = 0; $i -lt 12; $i++) { key 0x28 }   # Down past the 11 modules and B, onto A
    shot "$($Themes[0])-modules-copy-focus"
    Set-Clipboard -Value 'Brim test C'; Start-Sleep -Milliseconds 800
    shot "$($Themes[0])-modules-copy-moved"
    key 0x0D                                     # Enter
    Start-Sleep -Milliseconds 800
    $got = Get-Clipboard -Raw
    "copy check: the clipboard holds '$got' (want 'Brim test A'): $(if ($got -eq 'Brim test A') { 'PASS' } else { 'FAIL' })"
    shot "$($Themes[0])-modules-copy-after"
  }
} finally {
  [W]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  # Every test Brim gone before settings.txt goes back, so none can save over it afterwards.
  $left = Get-Process brim -ErrorAction SilentlyContinue
  $left | Stop-Process -Force; $left | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
  Copy-Item $backup $settings -Force
  if ((Get-FileHash $settings).Hash -ne (Get-FileHash $backup).Hash) { 'settings.txt was NOT restored; the backup is kept at ' + $backup }
  else { Remove-Item $backup; 'settings.txt restored' }
  # Last, and on its own, so a clipboard that won't open can't stop the steps above.
  if ($Clipboard) {
    try {
      if ($clipText) { Set-Clipboard -Value $clip; 'clipboard text restored' }
      else { 'clipboard not restored: it held no text before the test, so it now holds the test copy' }
    } catch { "clipboard not restored: $_" }
  }
}
