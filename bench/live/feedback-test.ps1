# The feedback window (#76). Starts Brim and opens the window by posting WM_FEEDBACK to
# BrimWindow, then drives it with posted messages to Brim's own windows only:
#   - picks the Bug chip and ticks "Include my Brim settings";
#   - pastes a 2600x1400 test image twice (WM_PASTE into the message field), then "Capture screen",
#     which hides the window, grabs its monitor and shows the window again (three screenshots);
#   - tries a fourth paste (refused), removes the first screenshot, types a message and sends with
#     Ctrl+Enter's command.
# With -NoSend (the default way to run it), Brim is pointed at a listener on 127.0.0.1 through
# BRIM_FEEDBACK_ENDPOINT, so nothing reaches the Worker or GitHub; the script checks what arrived:
# kind, message, two PNGs no wider than 1920 and under 4 MB, and settings.txt cut to its safe keys
# (no mod.* lines, links or paths). Without -NoSend it
# files one real issue titled "[live test]", which must be closed straight after.
# "Add image…" (a file dialog) and clicking a thumbnail (opens the default image viewer) aren't driven here.
# Shots and the received JSON land in bench\live\feedback\. The clipboard text, the cursor and
# settings.txt are put back.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [switch]$NoSend, [int]$Port = 47615)
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class F {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr p, IntPtr after, string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint f);
}
'@
[F]::SetProcessDPIAware() | Out-Null
$out = Join-Path $PSScriptRoot 'feedback'
New-Item -ItemType Directory -Force $out | Out-Null
Remove-Item "$out\*" -Force -ErrorAction SilentlyContinue
$fails = [Collections.Generic.List[string]]::new()
function check($ok, $what) { if ($ok) { "ok    $what" } else { "FAIL  $what"; $fails.Add($what) } }
function find($class) { [F]::FindWindowW($class, [NullString]::Value) }
function rect($h) { $r = New-Object F+RECT; [F]::GetWindowRect($h, [ref]$r) | Out-Null; $r }
function shot($name) {
  $r = rect (find 'BrimFeedback')
  $bmp = New-Object Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T); $g = [Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size); $g.Dispose(); $bmp.Save((Join-Path $out "$name.png")); $bmp.Dispose()
  "shot $name"
}
# A click at (x, y) in the window's DIPs: WM_LBUTTONUP is what the window acts on.
function click($x, $y) {
  $h = find 'BrimFeedback'; $s = [F]::GetDpiForWindow($h) / 96.0
  $lp = [IntPtr](([int]($y * $s) -shl 16) -bor [int]($x * $s))
  [F]::PostMessageW($h, 0x0200, [IntPtr]0, $lp) | Out-Null   # WM_MOUSEMOVE
  [F]::PostMessageW($h, 0x0202, [IntPtr]0, $lp) | Out-Null   # WM_LBUTTONUP
  Start-Sleep -Milliseconds 400
}
function message-edit { [F]::FindWindowExW((find 'BrimFeedback'), [IntPtr]::Zero, 'Edit', [NullString]::Value) }
function paste { [F]::PostMessageW((message-edit), 0x0302, [IntPtr]0, [IntPtr]0) | Out-Null; Start-Sleep -Milliseconds 1500 }   # WM_PASTE
function type-text($text) { foreach ($ch in $text.ToCharArray()) { [F]::PostMessageW((message-edit), 0x0102, [IntPtr][int]$ch, [IntPtr]1) | Out-Null }; Start-Sleep -Milliseconds 300 }

# A test image on the clipboard: Windows Forms needs an STA thread, so it runs in its own one.
function set-test-image {
  $ps = [PowerShell]::Create(); $rs = [RunspaceFactory]::CreateRunspace(); $rs.ApartmentState = 'STA'; $rs.Open(); $ps.Runspace = $rs
  $ps.AddScript({
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $b = New-Object Drawing.Bitmap 2600, 1400; $g = [Drawing.Graphics]::FromImage($b)
    $g.Clear([Drawing.Color]::FromArgb(40, 90, 160))
    $g.FillEllipse([Drawing.Brushes]::Orange, 300, 200, 900, 900)
    $g.DrawString('Brim feedback test image', (New-Object Drawing.Font 'Segoe UI', 80), [Drawing.Brushes]::White, 1100, 600)
    $g.Dispose(); [Windows.Forms.Clipboard]::SetImage($b); $b.Dispose()
  }) | Out-Null
  $ps.Invoke() | Out-Null; $ps.Dispose(); $rs.Dispose()
}

# The fake Worker: one HTTP request on 127.0.0.1, its body saved to received.json, answered 200.
$listener = {
  param($port, $file)
  $l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, $port); $l.Start()
  try {
    $c = $l.AcceptTcpClient(); $s = $c.GetStream(); $s.ReadTimeout = 60000
    $head = [IO.MemoryStream]::new()
    while ($true) {
      $b = $s.ReadByte(); if ($b -lt 0) { break }; $head.WriteByte([byte]$b)
      $a = $head.ToArray(); $n = $a.Length
      if ($n -ge 4 -and $a[$n - 4] -eq 13 -and $a[$n - 3] -eq 10 -and $a[$n - 2] -eq 13 -and $a[$n - 1] -eq 10) { break }
    }
    $headers = [Text.Encoding]::ASCII.GetString($head.ToArray())
    if ($headers -match '(?i)expect:\s*100-continue') { $x = [Text.Encoding]::ASCII.GetBytes("HTTP/1.1 100 Continue`r`n`r`n"); $s.Write($x, 0, $x.Length) }
    $len = if ($headers -match '(?i)content-length:\s*(\d+)') { [int]$Matches[1] } else { 0 }
    $body = New-Object byte[] $len; $got = 0
    while ($got -lt $len) { $r = $s.Read($body, $got, $len - $got); if ($r -le 0) { break }; $got += $r }
    [IO.File]::WriteAllBytes($file, $body)
    $ok = [Text.Encoding]::ASCII.GetBytes("HTTP/1.1 200 OK`r`nContent-Type: application/json`r`nContent-Length: 11`r`nConnection: close`r`n`r`n{`"ok`":true}")
    $s.Write($ok, 0, $ok.Length); $s.Flush(); Start-Sleep -Milliseconds 300; $c.Close()
    $headers
  } finally { $l.Stop() }
}

$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"; $backup = Join-Path $PSScriptRoot 'settings.txt.bak'
$received = Join-Path $out 'received.json'
$cursor = New-Object F+POINT; [F]::GetCursorPos([ref]$cursor) | Out-Null
$clip = Get-Clipboard -Raw
Copy-Item $settings $backup -Force
$job = $null
try {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 1500
  if ($NoSend) {
    $job = Start-Job -ScriptBlock $listener -ArgumentList $Port, $received
    $env:BRIM_FEEDBACK_ENDPOINT = "http://127.0.0.1:$Port/feedback"
  }
  Start-Process $Exe | Out-Null
  Remove-Item Env:BRIM_FEEDBACK_ENDPOINT -ErrorAction SilentlyContinue
  for ($i = 0; $i -lt 40 -and (find 'BrimWindow') -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  Start-Sleep -Seconds 3
  [F]::PostMessageW((find 'BrimWindow'), 0x8029, [IntPtr]0, [IntPtr]0) | Out-Null   # WM_FEEDBACK
  for ($i = 0; $i -lt 20 -and (find 'BrimFeedback') -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  check ((find 'BrimFeedback') -ne [IntPtr]::Zero) 'the feedback window opened'
  if ((find 'BrimFeedback') -eq [IntPtr]::Zero) { return }
  # Held above other windows while it's shot (no size, move or activation change).
  [F]::SetWindowPos((find 'BrimFeedback'), [IntPtr](-1), 0, 0, 0, 0, 0x13) | Out-Null
  Start-Sleep -Milliseconds 800
  shot '1-open'

  click 60 98            # the Bug chip
  click 30 480           # Include my Brim settings
  set-test-image
  paste; paste
  shot '2-two-pasted'
  click 400 324          # Capture screen
  Start-Sleep -Seconds 2
  check ([F]::IsWindowVisible((find 'BrimFeedback'))) 'the window came back after Capture screen'
  [F]::SetWindowPos((find 'BrimFeedback'), [IntPtr](-1), 0, 0, 0, 0, 0x13) | Out-Null
  shot '3-three'
  paste
  shot '4-fourth-refused'
  click 103 320          # the first screenshot's remove button
  shot '5-removed-one'
  type-text '[live test] Feedback window check from bench\live\feedback-test.ps1; please close.'
  shot '6-ready'
  [F]::PostMessageW((find 'BrimFeedback'), 0x0111, [IntPtr]1, [IntPtr]0) | Out-Null   # WM_COMMAND IDOK, as Ctrl+Enter sends
  Start-Sleep -Milliseconds 700
  if ((find 'BrimFeedback') -ne [IntPtr]::Zero) { shot '7-sending-or-sent' }
  for ($i = 0; $i -lt 60 -and (find 'BrimFeedback') -ne [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 500 }
  check ((find 'BrimFeedback') -eq [IntPtr]::Zero) 'the window closed itself after sending'

  if ($NoSend) {
    $headers = Receive-Job $job -Wait -AutoRemoveJob; $job = $null
    check (Test-Path $received) 'the listener got the message'
    if (Test-Path $received) {
      $j = Get-Content $received -Raw -Encoding UTF8 | ConvertFrom-Json
      check ($j.kind -eq 'bug') "kind is bug (got '$($j.kind)')"
      check ($j.message -like '`[live test`]*') 'the message arrived'
      check ($j.version -and $j.os) "version and os ($($j.version), $($j.os))"
      check ($j.images.Count -eq 2) "two screenshots (got $($j.images.Count))"
      $n = 0
      foreach ($img in $j.images) {
        $n++; $bytes = [Convert]::FromBase64String($img.data)
        $file = Join-Path $out "sent-$n.png"; [IO.File]::WriteAllBytes($file, $bytes)
        $png = $bytes.Length -gt 8 -and $bytes[0] -eq 0x89 -and $bytes[1] -eq 0x50
        $b = [Drawing.Image]::FromFile($file); $w = $b.Width; $h = $b.Height; $b.Dispose()
        check ($img.type -eq 'image/png' -and $png) "screenshot $n is a PNG"
        check ($w -le 1920) "screenshot $n is ${w}x$h, no wider than 1920"
        check ($bytes.Length -lt 4MB) "screenshot $n is $([Math]::Round($bytes.Length / 1KB)) KB, under 4 MB"
      }
      check ($j.settings -match '(?m)^shape=') 'settings.txt came along'
      check ($j.settings -notmatch '(?m)^mod\.' -and $j.settings -notmatch '://|\\') 'no module keys, links or paths in the settings sent'
      $j.settings | Set-Content (Join-Path $out 'sent-settings.txt')
      check ($headers -match '(?i)user-agent:\s*Brim/') 'sent with the Brim user agent'
    }
  } else {
    'Sent to the real Worker: close the "[live test]" issue on mehdiacho/brim-src now.'
  }
} finally {
  if ($job) { Stop-Job $job -ErrorAction SilentlyContinue; Remove-Job $job -Force -ErrorAction SilentlyContinue }
  [F]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  if ($clip) { Set-Clipboard -Value $clip } else { 'the clipboard held no text before; it now holds the test image' }
  # Every test Brim gone before settings.txt goes back, so none can save over it afterwards.
  $left = Get-Process brim -ErrorAction SilentlyContinue
  $left | Stop-Process -Force; $left | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
  Copy-Item $backup $settings -Force
  if ((Get-FileHash $settings).Hash -ne (Get-FileHash $backup).Hash) { 'settings.txt was NOT restored; the backup is kept at ' + $backup }
  else { Remove-Item $backup; 'settings.txt restored' }
}
if ($fails.Count) { "FAILED: $($fails.Count) check(s)" } else { 'PASS' }
