# The Android companion's Brim side, against a fake phone on loopback (docs/notes/android-companion.md).
# - Brim started with BRIM_COMPANION_TEST opens the pairing window and writes the link there; the
#   QR code drawn in the window decodes to the same link.
# - Pairing with the link's secret gets a sealed welcome; the window says so and closes, and
#   companion.txt keeps the phone (its key sealed with DPAPI).
# - A battery report, a ping, a notification (shown as a toast), its close button (the phone is
#   told to dismiss it), a notification the phone removes, and now playing.
# - Pairing again without the window, and a resume with the wrong key, are refused. A resume with
#   the pair key works and replaces the older link, and still works after Brim restarts.
# - Stage 2 (issue #40): a stage-1 phone still gets the stage-1 welcome; a stage-2 phone gets v2
#   and caps, with `clip` only while Share clipboard is on. A reply typed in the notch, with an emoji,
#   reaches the phone as `action`. The clipboard both ways, never what Windows marks private, never
#   echoed. Files onto the shelf: a good one (safe name, Mark of the Web, on the shelf), and a too
#   big, an out-of-order and a dropped one, which leave nothing behind.
# - Several phones (issue #66): a second phone pairs without the first being forgotten, and both
#   stay connected. A phone with the `primary` cap hears which one is primary; the shared clipboard goes to the primary
#   only; `make_primary` from a phone and the settings' Primary phone choice both move it, and the
#   pick survives a restart. The same notification key from two phones is two toasts.
# Listens on 127.0.0.1 only (BRIM_COMPANION_BIND), and so registers no mDNS record either: the
# firewall never asks. The test Brim keeps its files in a folder of its own (BRIM_DATA, under
# TEMP, seeded with a copy of settings.txt and deleted afterwards), so Mehdi's settings, history,
# shelf and paired phone are never touched. It doesn't read the PC's own notifications (BRIM_NO_WINDOWS_NOTIFICATIONS),
# so they can't move the rows it clicks, and banners=0 keeps it off other apps' banner settings. Clicks are posted only to BrimWindow. The clipboard is
# shared, so its text is put back (Windows' clipboard history keeps the test's few lines).
# Needs PowerShell 7 (HKDF, AES-GCM), on an STA thread (pwsh's default).
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [string]$Zxing = 'X:\Projects\orbit\node_modules\@zxing\library')
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'fake-phone.ps1 needs PowerShell 7 (pwsh).' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class F {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int l, t, r, b; }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
}
'@
[F]::SetProcessDPIAware() | Out-Null
# Mehdi's settings are only read, as the starting point for the test's own.
$original = Get-Content "$env:LOCALAPPDATA\Brim\settings.txt" -Raw
$data = Join-Path ([IO.Path]::GetTempPath()) "brim-fake-phone-$PID"
Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue; New-Item -ItemType Directory $data | Out-Null
$settings = "$data\settings.txt"; $store = "$data\companion.txt"; $logFile = "$data\brim.log"
$shelfDir = "$data\Shelf"; $shelfBefore = @()
$clipBefore = Get-Clipboard -Raw
if ([Threading.Thread]::CurrentThread.ApartmentState -ne 'STA') { throw 'fake-phone.ps1 needs an STA thread for the clipboard (pwsh -STA).' }
$out = "$PSScriptRoot\fake-phone"; New-Item -ItemType Directory $out -Force | Out-Null
$linkFile = "$out\link.txt"
$script:fails = 0
function check($what, $ok) { if ($ok) { "  ok   $what" } else { "  FAIL $what"; $script:fails++ } }
function window($class) { [F]::FindWindowW($class, [NullString]::Value) }
function rect($h) { $r = New-Object F+RECT; [F]::GetWindowRect($h, [ref]$r) | Out-Null; $r }
function shot($h, $name) {
  $r = rect $h; $b = New-Object Drawing.Bitmap ($r.r - $r.l), ($r.b - $r.t); $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen($r.l, $r.t, 0, 0, $b.Size); $g.Dispose(); $b.Save("$out\$name.png"); $b
}
function logged {
  if (-not (Test-Path $logFile)) { return '' }
  # Brim has the log open for writing, so read it sharing that.
  $f = [IO.File]::Open($logFile, 'Open', 'Read', 'ReadWrite'); $b = [byte[]]::new($f.Length); [void]$f.Read($b, 0, $b.Length); $f.Close(); $from = [Math]::Min($script:logStart, $b.Length)
  [Text.Encoding]::UTF8.GetString($b, $from, $b.Length - $from)
}
# Settings for the test Brim: Mehdi's, with these keys replaced. The clicks use the pill's layout,
# and a test build must never update itself.
function test_settings([string]$extra) {
  $keys = 'toast_style|notch_edge|notch_x|shape|auto_download|auto_install|banners|page|keep_history|open_on|phone_clipboard'
  Set-Content $settings (($original -replace "(?m)^($keys)=.*\r?\n", '') + "shape=pill`nauto_download=0`nauto_install=0`nbanners=0`n$extra") -NoNewline
}
# Addresses the test Brim listens on (TCP) or holds open (UDP) that aren't loopback.
function open_to_lan {
  $p = $script:proc.Id
  @(Get-NetTCPConnection -OwningProcess $p -State Listen -ErrorAction SilentlyContinue) + @(Get-NetUDPEndpoint -OwningProcess $p -ErrorAction SilentlyContinue) |
    Where-Object { $_.LocalAddress -notin '127.0.0.1', '::1' } | ForEach-Object { "$($_.LocalAddress):$($_.LocalPort)" }
}
function launch([switch]$Pair) {
  $env:BRIM_LOG = '1'; $env:BRIM_COMPANION_BIND = '127.0.0.1'; $env:BRIM_DATA = $data; $env:BRIM_NO_WINDOWS_NOTIFICATIONS = '1'
  if ($Pair) { $env:BRIM_COMPANION_TEST = $linkFile } else { Remove-Item Env:BRIM_COMPANION_TEST -ErrorAction SilentlyContinue }
  # A Brim still on its way out holds the single-instance mutex, and the new one would quit.
  for ($try = 0; $try -lt 3; $try++) {
    Get-Process brim -ErrorAction SilentlyContinue | ForEach-Object { $_.Kill(); $_.WaitForExit(5000) | Out-Null }
    Start-Sleep -Milliseconds 300
    $script:proc = Start-Process $Exe -PassThru
    Start-Sleep -Milliseconds 800
    if (-not $script:proc.HasExited) { break }
  }
  Remove-Item Env:BRIM_LOG, Env:BRIM_COMPANION_BIND, Env:BRIM_COMPANION_TEST, Env:BRIM_DATA, Env:BRIM_NO_WINDOWS_NOTIFICATIONS -ErrorAction SilentlyContinue
  for ($i = 0; $i -lt 40 -and (window 'BrimWindow') -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 250 }
  if ($script:proc.HasExited) { throw "Brim exited at once (code $($script:proc.ExitCode))" }
  Start-Sleep -Milliseconds 2000
}

# --- The phone's side of the protocol ---------------------------------------------------------
$curve = [Security.Cryptography.ECCurve+NamedCurves]::nistP256
function newkey { [Security.Cryptography.ECDiffieHellman]::Create($curve) }
function pub($k) { $q = $k.ExportParameters($false).Q; return , [byte[]]($q.X + $q.Y) }
function b64([byte[]]$b) { [Convert]::ToBase64String($b).TrimEnd('=').Replace('+', '-').Replace('/', '_') }
function unb64([string]$s) { $s = $s.Replace('-', '+').Replace('_', '/'); $s += '=' * ((4 - $s.Length % 4) % 4); return , [Convert]::FromBase64String($s) }
function utf8([string]$s) { return , [Text.Encoding]::UTF8.GetBytes($s) }
function dh($k, [byte[]]$peer) {
  $p = [Security.Cryptography.ECParameters]::new(); $p.Curve = $curve
  $q = [Security.Cryptography.ECPoint]::new(); $q.X = [byte[]]$peer[0..31]; $q.Y = [byte[]]$peer[32..63]; $p.Q = $q
  $other = [Security.Cryptography.ECDiffieHellman]::Create($p)
  return , $k.DeriveRawSecretAgreement($other.PublicKey)
}
function read_exact($s, [int]$n) {
  $buf = [byte[]]::new($n); $o = 0
  while ($o -lt $n) { $r = $s.Read($buf, $o, $n - $o); if ($r -le 0) { throw 'closed' }; $o += $r }
  return , $buf
}
function read_frame($s) { $l = read_exact $s 4; [Array]::Reverse($l); return , (read_exact $s ([BitConverter]::ToUInt32($l, 0))) }
function send_frame($s, [byte[]]$b) {
  $l = [BitConverter]::GetBytes([uint32]$b.Length); [Array]::Reverse($l)
  $s.Write($l, 0, 4); $s.Write($b, 0, $b.Length); $s.Flush()
}
function nonce([uint64]$n) { $b = [byte[]]::new(12); $c = [BitConverter]::GetBytes($n); [Array]::Reverse($c); [Array]::Copy($c, 0, $b, 4, 8); return , $b }
function seal($L, $msg) { seal_raw $L (utf8 ($msg | ConvertTo-Json -Compress -Depth 5)) }
function seal_raw($L, [byte[]]$p) {
  $c = [byte[]]::new($p.Length); $t = [byte[]]::new(16)
  $L.Up.Encrypt((nonce $L.NUp), $p, $c, $t); $L.NUp++
  send_frame $L.S ([byte[]]($c + $t))
}
# The next message from Brim, or $null after $ms.
function receive($L, [int]$ms = 3000) {
  $L.S.ReadTimeout = $ms
  try { $f = read_frame $L.S } catch { return $null }
  $n = $f.Length - 16; $c = [byte[]]::new($n); $t = [byte[]]::new(16)
  [Array]::Copy($f, 0, $c, 0, $n); [Array]::Copy($f, $n, $t, 0, 16)
  $p = [byte[]]::new($n); $L.Down.Decrypt((nonce $L.NDown), $c, $t, $p); $L.NDown++
  [Text.Encoding]::UTF8.GetString($p) | ConvertFrom-Json
}
# Skip pongs and anything else until a message of type $type (or $null).
function expect($L, $type, [int]$ms = 3000) {
  $until = (Get-Date).AddMilliseconds($ms)
  while ((Get-Date) -lt $until) { $m = receive $L ([int](($until - (Get-Date)).TotalMilliseconds) + 1); if ($null -eq $m) { return $null }; if ($m.t -eq $type) { return $m } }
  $null
}
# The handshake; returns the link (with its welcome), or $null if Brim hung up.
function connect($mode, [byte[]]$psk, [string]$name = 'Fake Pixel', [string[]]$caps, [int]$v = 2) {
  $e = newkey
  $tcp = [Net.Sockets.TcpClient]::new(); $tcp.Connect('127.0.0.1', $script:port); $s = $tcp.GetStream(); $s.ReadTimeout = 5000
  send_frame $s (utf8 (@{ v = 1; mode = $mode; id = (b64 $script:me); e = (b64 (pub $e)) } | ConvertTo-Json -Compress))
  try { $reply = [Text.Encoding]::UTF8.GetString((read_frame $s)) | ConvertFrom-Json } catch { $tcp.Dispose(); return $null }
  $f = unb64 $reply.e
  $ikm = [byte[]]((dh $e $f) + (dh $e $script:brim) + (dh $script:phone $f))
  $th = [Security.Cryptography.SHA256]::HashData([byte[]]((utf8 'brim-companion/1') + $script:me + (pub $e) + $script:brim + $f))
  $okm = [Security.Cryptography.HKDF]::DeriveKey([Security.Cryptography.HashAlgorithmName]::SHA256, $ikm, 96, $psk, $th)
  $L = @{
    Tcp = $tcp; S = $s; NUp = [uint64]0; NDown = [uint64]0
    Up = [Security.Cryptography.AesGcm]::new([byte[]]$okm[0..31], 16); Down = [Security.Cryptography.AesGcm]::new([byte[]]$okm[32..63], 16)
    PairKey = [byte[]]$okm[64..95]
  }
  $hello = @{ t = 'hello'; name = $name; model = 'Fake'; v = 1 }
  if ($caps) { $hello.v = $v; $hello.caps = $caps }
  seal $L $hello
  $L.Welcome = expect $L 'welcome'
  if ($null -eq $L.Welcome) { $tcp.Dispose(); return $null }
  $L
}
function hangup($L) { if ($L) { $L.Tcp.Dispose() } }
# Brim hung up on this link (rather than just being quiet).
function closed($L) {
  $L.S.ReadTimeout = 1500
  # PowerShell wraps the IOException, so the socket's own error is the innermost one.
  try { $L.S.Read([byte[]]::new(1), 0, 1) -eq 0 } catch { $_.Exception.GetBaseException().SocketErrorCode -ne 'TimedOut' }
}
# A small solid PNG for the notification's icon.
function icon_png {
  $b = New-Object Drawing.Bitmap 48, 48; $g = [Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::FromArgb(255, 52, 168, 83)); $g.Dispose()
  $m = New-Object IO.MemoryStream; $b.Save($m, [Drawing.Imaging.ImageFormat]::Png); return , $m.ToArray()
}
# A file chunk: 0x01, the transfer id (u32) and offset (u64) big-endian, then the data.
function chunk([uint32]$id, [uint64]$offset, [byte[]]$data) {
  $i = [BitConverter]::GetBytes($id); [Array]::Reverse($i); $o = [BitConverter]::GetBytes($offset); [Array]::Reverse($o)
  return , [byte[]](@([byte]1) + $i + $o + $data)
}
function send_chunks($L, [uint32]$id, [byte[]]$data) {
  for ($at = 0; $at -lt $data.Length; $at += 65536) {
    $n = [Math]::Min(65536, $data.Length - $at)
    seal_raw $L (chunk $id $at ([byte[]]$data[$at..($at + $n - 1)]))
  }
}
function parts { @(if (Test-Path $shelfDir) { Get-ChildItem $shelfDir -Force -Filter '.brim-*.part' }) }
function set_clip_data([hashtable]$formats) {
  $o = [Windows.Forms.DataObject]::new()
  foreach ($k in $formats.Keys) { $o.SetData($k, $formats[$k]) }
  [Windows.Forms.Clipboard]::SetDataObject($o, $true)
}
# Post a click to BrimWindow at window DIPs: move there, then down and up back to back.
function click_dip($x, $y) {
  $h = window 'BrimWindow'; $r = rect $h; $s = ($r.r - $r.l) / 700
  $l = [IntPtr](((([int]($y * $s)) -band 0xFFFF) -shl 16) -bor (([int]($x * $s)) -band 0xFFFF))
  [F]::PostMessageW($h, 0x0200, [IntPtr]0, $l) | Out-Null; Start-Sleep -Milliseconds 200
  [F]::PostMessageW($h, 0x0201, [IntPtr]1, $l) | Out-Null; [F]::PostMessageW($h, 0x0202, [IntPtr]0, $l) | Out-Null
}

$script:phone = newkey; $script:me = pub $script:phone
$links = @()
try {
  $script:logStart = if (Test-Path $logFile) { (Get-Item $logFile).Length } else { 0 }
  Remove-Item $store, $linkFile -ErrorAction SilentlyContinue
  # The phone's toast shows in the notch; a real notification arriving mid-test could cover it.
  test_settings "toast_style=notch`n"
  launch -Pair

  'Pairing window'
  for ($i = 0; $i -lt 20 -and -not (Test-Path $linkFile); $i++) { Start-Sleep -Milliseconds 250 }
  $link = if (Test-Path $linkFile) { (Get-Content $linkFile -Raw).Trim() } else { '' }
  check "Brim wrote the pairing link" ($link -like 'brim://pair?v=1&*')
  $pw = window 'BrimPairing'
  check "the pairing window is open" ($pw -ne [IntPtr]::Zero)
  $lan = open_to_lan
  check "while pairing, Brim listens on loopback only ($($lan -join ', '))" (-not $lan)
  Start-Sleep -Milliseconds 600
  if ($pw -ne [IntPtr]::Zero) {
    $bmp = shot $pw 'pairing'
    if (Test-Path $Zxing) {
      $raw = [byte[]]::new($bmp.Width * $bmp.Height)
      for ($y = 0; $y -lt $bmp.Height; $y++) { for ($x = 0; $x -lt $bmp.Width; $x++) { $c = $bmp.GetPixel($x, $y); $raw[$y * $bmp.Width + $x] = [byte](($c.R * 299 + $c.G * 587 + $c.B * 114) / 1000) } }
      [IO.File]::WriteAllBytes("$out\pairing.raw", $raw)
      $read = node "$PSScriptRoot\qr-decode.js" "$out\pairing.raw" $bmp.Width $bmp.Height $Zxing 2>&1
      Remove-Item "$out\pairing.raw"
      check "the QR code on screen reads back as the link" ("$read" -eq $link)
    } else { "  skip QR read-back ($Zxing not found)" }
    $bmp.Dispose()
  }
  if (-not $link) { throw 'no pairing link, so no phone can pair' }
  $q = [Web.HttpUtility]::ParseQueryString(([Uri]$link).Query)
  $script:port = [int]$q['p']; $script:brim = unb64 $q['k']; $secret = unb64 $q['s']
  check "the link carries Brim's key, a 16-byte secret and 127.0.0.1" ($script:brim.Length -eq 64 -and $secret.Length -eq 16 -and $q['h'] -eq '127.0.0.1')

  'Pairing'
  $wrong = [byte[]]::new(16)
  check "a wrong secret is refused" ($null -eq (connect 'pair' $wrong))
  $a = connect 'pair' $secret; $links += $a
  check "the right secret gets a welcome from $($a.Welcome.name)" ($a -and $a.Welcome.name -eq $env:COMPUTERNAME)
  check "a stage-1 phone gets the stage-1 welcome (no v, no caps)" ($a -and $null -eq $a.Welcome.caps -and $null -eq $a.Welcome.v)
  Start-Sleep -Milliseconds 700
  if ($pw -ne [IntPtr]::Zero -and (window 'BrimPairing') -ne [IntPtr]::Zero) { shot (window 'BrimPairing') 'paired' | ForEach-Object Dispose }
  Start-Sleep -Milliseconds 2000
  check "the pairing window closed" ((window 'BrimPairing') -eq [IntPtr]::Zero)
  $stored = if (Test-Path $store) { Get-Content $store -Raw } else { '' }
  check "companion.txt keeps Brim's key and the phone" ($stored -match '(?m)^key=' -and $stored -match "(?m)^phone=$([regex]::Escape((b64 $script:me))) .+ Fake Pixel")
  check "and not the pair key in the clear" (-not $stored.Contains((b64 $a.PairKey)))
  check "the log says paired" ((logged) -match 'companion: paired')

  'Messages'
  seal $a @{ t = 'battery'; level = 82; charging = $false }
  Start-Sleep -Milliseconds 400
  shot (window 'BrimWindow') 'connected' | ForEach-Object Dispose
  seal $a @{ t = 'ping' }
  check "a ping gets a pong" ($null -ne (expect $a 'pong'))
  Start-Sleep -Milliseconds 2500
  seal $a @{ t = 'notif'; key = '0|com.example.chat|1|null|10001'; pkg = 'com.example.chat'; app = 'Chat'; title = 'Sam'; text = 'Are we still on for six?'; when = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds(); icon = (b64 (icon_png)); actions = @('Reply', 'Mark as read'); reply = 0 }
  Start-Sleep -Milliseconds 900
  shot (window 'BrimWindow') 'notification' | ForEach-Object Dispose
  check "the log shows the notification" ((logged) -match 'companion: notification from com.example.chat')
  # The toast's close button: 23 DIPs in from its right end, 19 down.
  # A real pointer move can drop a posted press, so one more try before calling it a failure.
  click_dip (350 + 190 - 23) 19
  $d = expect $a 'dismiss' 2000
  if (-not $d) { click_dip (350 + 190 - 23) 19; $d = expect $a 'dismiss' 2000 }
  check "closing the toast tells the phone to dismiss it" ($d -and $d.key -eq '0|com.example.chat|1|null|10001')
  Start-Sleep -Milliseconds 800
  seal $a @{ t = 'notif'; key = 'k2'; pkg = 'com.example.mail'; app = 'Mail'; title = 'Removed on the phone'; text = 'This one goes away by itself.'; when = 0 }
  Start-Sleep -Milliseconds 700
  seal $a @{ t = 'removed'; key = 'k2' }
  Start-Sleep -Milliseconds 900
  shot (window 'BrimWindow') 'removed' | ForEach-Object Dispose
  seal $a @{ t = 'media'; title = 'Phone song'; artist = 'Fake Band'; album = 'Loopback'; playing = $true; pos = 12; dur = 200 }
  Start-Sleep -Milliseconds 1500
  shot (window 'BrimWindow') 'media' | ForEach-Object Dispose
  check "Brim is still running" (-not $script:proc.HasExited)

  'Resuming'
  check "pairing again without the window is refused" ($null -eq (connect 'pair' $secret))
  check "a resume with the wrong key is refused" ($null -eq (connect 'resume' ([byte[]]::new(32))))
  $b = connect 'resume' $a.PairKey 'Fake Pixel'; $links += $b
  check "a resume with the pair key gets a welcome" ($null -ne $b)
  check "and the older link is closed" (closed $a)
  seal $b @{ t = 'ping' }
  check "the new link answers" ($null -ne (expect $b 'pong'))
  hangup $b
  launch
  check "after a restart Brim listens for the paired phone" ((logged) -match 'companion: listening on 127\.0\.0\.1')
  $c = connect 'resume' $a.PairKey; $links += $c
  check "and the phone resumes" ($null -ne $c)
  # The tray menu's Phone section, with Share clipboard off.
  if ($c) { seal $c @{ t = 'battery'; level = 15; charging = $true }; Start-Sleep -Milliseconds 500 }
  [F]::PostMessageW((window 'BrimWindow'), 0x8014, [IntPtr]0, [IntPtr]0x205) | Out-Null
  Start-Sleep -Milliseconds 900
  $sb = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $m = New-Object Drawing.Bitmap $sb.Width, $sb.Height; $g = [Drawing.Graphics]::FromImage($m); $g.CopyFromScreen(0, 0, 0, 0, $m.Size); $g.Dispose(); $m.Save("$out\menu.png"); $m.Dispose()
  [F]::PostMessageW((window 'BrimWindow'), 0x0100, [IntPtr]0x1B, [IntPtr]1) | Out-Null
  Start-Sleep -Milliseconds 400

  'Stage 2, Share clipboard off'
  $all = @('reply', 'clip', 'file', 'settings')
  $d = connect 'resume' $a.PairKey 'Fake Pixel' $all 2; $links += $d
  check "a stage-2 phone gets v2 and caps" ($d -and $d.Welcome.v -eq 2 -and $d.Welcome.caps -contains 'file' -and $d.Welcome.caps -contains 'reply')
  check "without clip while Share clipboard is off" ($d -and $d.Welcome.caps -notcontains 'clip')
  Set-Clipboard 'brim test: before'
  seal $d @{ t = 'clip'; text = 'brim test: should not land' }
  Start-Sleep -Milliseconds 800
  check "the phone's clip is ignored" ((Get-Clipboard -Raw) -eq 'brim test: before')
  Set-Clipboard 'brim test: should not leave'
  check "and the PC's clipboard isn't sent" ($null -eq (expect $d 'clip' 1500))

  # Brim's settings from the phone (#56): the rows, a switch changed, and something no row offers.
  check "caps include settings" ($d -and $d.Welcome.caps -contains 'settings')
  seal $d @{ t = 'settings_get' }
  $set = expect $d 'settings' 4000
  $rows = @($set.sections | ForEach-Object { $_.rows })
  $ears = $rows | Where-Object { $_.k -eq 'switch' -and $_.label -eq 'Flared ears' } | Select-Object -First 1
  check "the phone gets the settings ($(@($set.sections).Count) sections, $($rows.Count) rows)" ($set -and $rows.Count -gt 10 -and $ears)
  check "with no buttons" (-not ($rows | Where-Object { $_.k -notin 'group', 'info', 'switch', 'choice', 'slider' }))
  if ($ears) {
    seal $d @{ t = 'set'; id = $ears.id; value = [int](-not $ears.on) }
    $again = expect $d 'settings' 4000
    $now = @($again.sections | ForEach-Object { $_.rows }) | Where-Object { $_.id -eq $ears.id } | Select-Object -First 1
    check "a switch changed from the phone comes back changed" ($now -and $now.on -ne $ears.on)
    Start-Sleep -Milliseconds 300
    check "and settings.txt has it" ((Get-Content $settings -Raw) -match "(?m)^ears=$([int](-not $ears.on))")
    seal $d @{ t = 'set'; id = $ears.id; value = [int]$ears.on }
    $null = expect $d 'settings' 4000
  }
  $before = Get-Content $settings -Raw
  seal $d @{ t = 'set'; id = 62; value = 0 }
  Start-Sleep -Milliseconds 800
  check "a button (Forget phone) can't be pressed from the phone" ((Test-Path $store) -and (Get-Content $settings -Raw) -eq $before -and (Get-Content $store -Raw) -match '(?m)^phone=')

  # Every phone message in the protocol's examples (protocol/vectors/messages.jsonl), as the spec
  # writes it, where Brim listed its cap. Not the ones that change something: `set` (settings),
  # `clip` (the clipboard), `make_primary` and the file messages (the shelf); other steps cover those.
  $examples = Get-Content "$PSScriptRoot\..\..\protocol\vectors\messages.jsonl" | ForEach-Object { $_ | ConvertFrom-Json } |
    Where-Object { $_.from -eq 'phone' -and $_.msg.t -notin 'hello', 'set', 'clip', 'make_primary', 'file', 'file_end', 'file_cancel' -and ($null -eq $_.cap -or $d.Welcome.caps -contains $_.cap) }
  foreach ($x in $examples) { seal $d $x.msg }
  check "every example phone message ($(@($examples).Count), $(($examples | ForEach-Object { $_.msg.t } | Select-Object -Unique) -join ', ')) is taken and the link stays up" ($null -ne (expect $d 'pong' 4000) -and -not $script:proc.HasExited)
  hangup $d

  'Stage 2, Share clipboard on'
  test_settings "toast_style=bell`npage=5`nkeep_history=1`nopen_on=hover`nphone_clipboard=1`n"
  launch
  $e = connect 'resume' $a.PairKey 'Fake Pixel' $all 2; $links += $e
  check "with Share clipboard on, caps include clip" ($e -and $e.Welcome.caps -contains 'clip')
  $lan = open_to_lan
  check "paired, Brim still listens on loopback only ($($lan -join ', '))" (-not $lan)
  if (-not $e) { throw 'the stage-2 phone could not resume' }

  # A reply from the notifications page, with the first emoji in the row.
  seal $e @{ t = 'notif'; key = 'chat|reply'; pkg = 'com.example.chat'; app = 'Chat'; title = 'Sam'; text = 'Dinner at six?'; when = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds(); icon = (b64 (icon_png)); actions = @('Reply', 'Mark as read'); reply = 0 }
  Start-Sleep -Seconds 7
  $h = window 'BrimWindow'; $r = rect $h; $sc = ($r.r - $r.l) / 700; $cx = 350
  function point_dip($x, $y) { [F]::PostMessageW((window 'BrimWindow'), 0x0200, [IntPtr]0, [IntPtr](((([int]($y * $sc)) -band 0xFFFF) -shl 16) -bor (([int]($x * $sc)) -band 0xFFFF))) | Out-Null }
  # The real pointer is somewhere else, so Windows tells Brim it left and the panel closes 250 ms
  # later. Moves every 80 ms keep it open, as a pointer resting on it would.
  function stay($x, $y, [int]$ms) { $end = [DateTime]::Now.AddMilliseconds($ms); do { point_dip $x $y; Start-Sleep -Milliseconds 80 } while ([DateTime]::Now -lt $end) }
  $row = 38 + 10.5
  stay $cx 12 400; stay $cx 14 1500
  shot $h 's2-1-page' | ForEach-Object Dispose
  # Hovering the row shows its reply and close buttons; a click on the row itself would open it.
  stay ($cx + 195) $row 500; click_dip ($cx + 195) $row; stay ($cx + 195) $row 900; shot $h 's2-2-reply-open' | ForEach-Object Dispose
  click_dip ($cx + 75) 79; stay ($cx + 75) 79 700; shot $h 's2-3-emoji-row' | ForEach-Object Dispose
  click_dip ($cx - 117) 110; stay ($cx - 117) 110 300
  foreach ($ch in ' see you'.ToCharArray()) { [F]::PostMessageW($h, 0x0102, [IntPtr][int]$ch, [IntPtr]1) | Out-Null; point_dip ($cx - 117) 110; Start-Sleep -Milliseconds 30 }
  stay ($cx - 117) 110 400; shot $h 's2-4-typed' | ForEach-Object Dispose
  [F]::PostMessageW($h, 0x0100, [IntPtr]0x0D, [IntPtr]1) | Out-Null
  $act = expect $e 'action' 4000
  check "the reply reaches the phone as action 0 on its key" ($act -and $act.key -eq 'chat|reply' -and $act.i -eq 0)
  check "carrying an emoji and the text ('$($act.text)')" ($act -and $act.text.EndsWith(' see you') -and $act.text.Length -gt ' see you'.Length)

  # The phone's clipboard to the PC.
  $fromPhone = "brim test: from the phone $([char]0x2713)"
  seal $e @{ t = 'clip'; text = $fromPhone }
  Start-Sleep -Milliseconds 900
  check "the phone's clip lands on the PC's clipboard" ((Get-Clipboard -Raw) -eq $fromPhone)
  check "marked not for the cloud clipboard" ([Windows.Forms.Clipboard]::GetDataObject().GetFormats() -contains 'CanUploadToCloudClipboard')
  check "and isn't sent back" ($null -eq (expect $e 'clip' 1500))
  Start-Sleep -Milliseconds 600
  shot (window 'BrimWindow') 's2-5-copied' | ForEach-Object Dispose

  # The PC's clipboard to the phone.
  Set-Clipboard 'brim test: from the PC 42'
  $cl = expect $e 'clip' 3000
  check "a copy on the PC reaches the phone" ($cl -and $cl.text -eq 'brim test: from the PC 42')
  Set-Clipboard 'brim test: from the PC 42'
  check "the same text again isn't sent twice" ($null -eq (expect $e 'clip' 1500))
  set_clip_data @{ 'UnicodeText' = 'brim test: a password'; 'ExcludeClipboardContentFromMonitorProcessing' = [IO.MemoryStream]::new([byte[]]@(0)) }
  check "text marked ExcludeClipboardContentFromMonitorProcessing stays" ($null -eq (expect $e 'clip' 1500))
  set_clip_data @{ 'UnicodeText' = 'brim test: another password'; 'CanUploadToCloudClipboard' = [IO.MemoryStream]::new([byte[]]@(0, 0, 0, 0)) }
  check "text marked CanUploadToCloudClipboard=0 stays" ($null -eq (expect $e 'clip' 1500))
  set_clip_data @{ 'UnicodeText' = 'brim test: a third password'; 'CanIncludeInClipboardHistory' = [IO.MemoryStream]::new([byte[]]@(0, 0, 0, 0)) }
  check "text marked CanIncludeInClipboardHistory=0 stays" ($null -eq (expect $e 'clip' 1500))
  Set-Clipboard 'brim test: plain again'
  $cl = expect $e 'clip' 3000
  check "plain text after them still goes" ($cl -and $cl.text -eq 'brim test: plain again')

  # Files onto the shelf.
  $bytes = [byte[]]::new(150000); [Random]::new(5).NextBytes($bytes)
  seal $e @{ t = 'file'; id = 7; name = '..\..\evil.lnk'; size = $bytes.Length }
  $ok = expect $e 'file_ok' 3000
  check "a file is accepted" ($ok -and $ok.id -eq 7)
  send_chunks $e 7 $bytes
  seal $e @{ t = 'file_end'; id = 7 }
  $done = expect $e 'file_done' 5000
  check "and arrives whole" ($done -and $done.id -eq 7)
  Start-Sleep -Milliseconds 1200
  shot (window 'BrimWindow') 's2-6-shelf' | ForEach-Object Dispose
  $new = @(Get-ChildItem $shelfDir -Force | Where-Object { $_.Name -notin $shelfBefore -and $_.Name -notlike '.brim-*' })
  check "one new file, inside the shelf folder, with a safe name ($($new.Name -join ', '))" ($new.Count -eq 1 -and $new[0].Name -notmatch '[\\/]' -and $new[0].Name.EndsWith('.lnk_'))
  if ($new.Count -eq 1) {
    check "its bytes match" ([Linq.Enumerable]::SequenceEqual([IO.File]::ReadAllBytes($new[0].FullName), $bytes))
    check "it has the Mark of the Web" ((Get-Content $new[0].FullName -Stream Zone.Identifier -ErrorAction SilentlyContinue) -contains 'ZoneId=3')
    check "and it's on the shelf" ((Get-Content "$data\shelf.txt" -Raw) -match [regex]::Escape($new[0].Name))
  }
  seal $e @{ t = 'file'; id = 8; name = 'huge.bin'; size = 3GB }
  $no = expect $e 'file_no' 3000
  check "a 3 GB file is refused ($($no.why))" ($no -and $no.id -eq 8)
  seal $e @{ t = 'file'; id = 9; name = 'gap.bin'; size = 10 }
  $null = expect $e 'file_ok' 3000
  seal_raw $e (chunk 9 5 ([byte[]]@(1, 2, 3)))
  $no = expect $e 'file_no' 3000
  check "a chunk out of order ends that transfer ($($no.why))" ($no -and $no.id -eq 9)
  seal $e @{ t = 'file'; id = 10; name = 'dropped.bin'; size = 200000 }
  $null = expect $e 'file_ok' 3000
  seal_raw $e (chunk 10 0 ([byte[]]::new(1000)))
  Start-Sleep -Milliseconds 400
  check "a transfer in flight has a .part file" ((parts).Count -eq 1)
  hangup $e
  Start-Sleep -Milliseconds 1500
  check "which is gone when the link drops" ((parts).Count -eq 0)
  check "Brim is still running" (-not $script:proc.HasExited)

  'Several phones (#66)'
  $withPrimary = @('reply', 'clip', 'file', 'settings', 'primary')
  $pixel = @{ Key = $script:phone; Me = $script:me }
  $galaxy = @{ Key = (newkey) }; $galaxy.Me = pub $galaxy.Key
  function as_phone($p) { $script:phone = $p.Key; $script:me = $p.Me }
  Remove-Item $linkFile -ErrorAction SilentlyContinue
  launch -Pair
  for ($i = 0; $i -lt 20 -and -not (Test-Path $linkFile); $i++) { Start-Sleep -Milliseconds 250 }
  $q2 = [Web.HttpUtility]::ParseQueryString(([Uri](Get-Content $linkFile -Raw).Trim()).Query)
  as_phone $pixel
  $p1 = connect 'resume' $a.PairKey 'Fake Pixel' $withPrimary; $links += $p1
  $pm = if ($p1) { expect $p1 'primary' } else { $null }
  check "a phone with the primary cap hears it's the primary of one ($($pm | ConvertTo-Json -Compress))" ($pm -and $pm.on -eq $true -and $pm.count -eq 1)
  check "and caps include primary" ($p1 -and $p1.Welcome.v -eq 2 -and $p1.Welcome.caps -contains 'primary')
  as_phone $galaxy
  $p2 = connect 'pair' (unb64 $q2['s']) 'Fake Galaxy' $withPrimary; $links += $p2
  as_phone $pixel
  check "a second phone pairs" ($null -ne $p2)
  if (-not ($p1 -and $p2)) { throw 'two phones could not connect' }
  $pm2 = expect $p2 'primary'
  check "the second phone isn't primary, of two" ($pm2 -and $pm2.on -eq $false -and $pm2.count -eq 2)
  $pm = expect $p1 'primary'
  check "the first still is, and hears there are two" ($pm -and $pm.on -eq $true -and $pm.count -eq 2)
  $stored = Get-Content $store -Raw
  check "companion.txt keeps both phones" (([regex]::Matches($stored, '(?m)^phone=')).Count -eq 2 -and $stored -match 'Fake Pixel' -and $stored -match 'Fake Galaxy')
  check "the first phone's link is still open" (-not (closed $p1))
  seal $p1 @{ t = 'ping' }; seal $p2 @{ t = 'ping' }
  check "both links answer" ($null -ne (expect $p1 'pong') -and $null -ne (expect $p2 'pong'))

  Set-Clipboard 'brim test: for the primary'
  $c1 = expect $p1 'clip' 3000
  check "a copy on the PC goes to the primary" ($c1 -and $c1.text -eq 'brim test: for the primary')
  check "and not to the other phone" ($null -eq (expect $p2 'clip' 1500))

  seal $p2 @{ t = 'make_primary' }
  $pm2 = expect $p2 'primary'; $pm = expect $p1 'primary'
  check "make_primary from the second phone moves it ($($pm2.on), $($pm.on))" ($pm2 -and $pm2.on -eq $true -and $pm -and $pm.on -eq $false)
  Start-Sleep -Milliseconds 300
  check "companion.txt remembers the pick" ((Get-Content $store -Raw) -match "(?m)^primary=$([regex]::Escape((b64 $galaxy.Me)))")
  Set-Clipboard 'brim test: for the new primary'
  $c2 = expect $p2 'clip' 3000
  check "now the clipboard goes to the second phone" ($c2 -and $c2.text -eq 'brim test: for the new primary')
  check "and not to the first" ($null -eq (expect $p1 'clip' 1500))

  $same = '0|com.example.chat|1|null|20002'
  $toasts = ([regex]::Matches((logged), 'companion: notification from com\.example\.chat')).Count
  seal $p1 @{ t = 'notif'; key = $same; pkg = 'com.example.chat'; app = 'Chat'; title = 'Sam'; text = 'To both phones'; when = 0 }
  seal $p2 @{ t = 'notif'; key = $same; pkg = 'com.example.chat'; app = 'Chat'; title = 'Sam'; text = 'To both phones'; when = 0 }
  Start-Sleep -Milliseconds 900
  shot (window 'BrimWindow') 'multi-1-notification' | ForEach-Object Dispose
  check "the same notification on two phones is two toasts" (([regex]::Matches((logged), 'companion: notification from com\.example\.chat')).Count -eq $toasts + 2)

  # The settings window's Primary phone choice, reached the way the phone reaches any setting.
  seal $p1 @{ t = 'settings_get' }
  $set = expect $p1 'settings' 4000
  $choice = @($set.sections | Where-Object { $_.name -eq 'Phone' } | ForEach-Object { $_.rows }) | Where-Object { $_.k -eq 'choice' -and $_.label -eq 'Primary phone' } | Select-Object -First 1
  check "the Phone section has a Primary phone choice ($($choice.options -join ', '); $($choice.index))" ($choice -and $choice.options.Count -eq 2 -and $choice.options[$choice.index] -eq 'Fake Galaxy')
  if ($choice) {
    seal $p1 @{ t = 'set'; id = $choice.id; value = [array]::IndexOf($choice.options, 'Fake Pixel') }
    $pm = expect $p1 'primary' 4000
    check "picking the first phone there makes it primary again" ($pm -and $pm.on -eq $true)
  }
  hangup $p1; hangup $p2
  launch
  $p1 = connect 'resume' $a.PairKey 'Fake Pixel' $withPrimary; $links += $p1
  $pm = if ($p1) { expect $p1 'primary' } else { $null }
  check "after a restart the pick holds, with both still paired" ($pm -and $pm.on -eq $true -and $pm.count -eq 2)
  as_phone $galaxy
  $p2 = connect 'resume' $p2.PairKey 'Fake Galaxy' @('reply', 'clip', 'file', 'settings'); $links += $p2
  as_phone $pixel
  check "a phone without the primary cap still resumes alongside" ($p2 -and $p2.Welcome.v -eq 2)
  check "and hears nothing about primaries" ($p2 -and $null -eq (expect $p2 'primary' 1500))
  check "Brim is still running" (-not $script:proc.HasExited)
} finally {
  foreach ($l in $links) { hangup $l }
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  if ($null -ne $clipBefore) { Set-Clipboard $clipBefore } else { Set-Clipboard $null }
  Remove-Item $linkFile -ErrorAction SilentlyContinue
  "log:"; (logged) -split "`n" | Where-Object { $_ -match 'companion' } | ForEach-Object { "  $_" }
  Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
  "the test's data folder removed and the clipboard's text put back; shots in $out"
}
if ($script:fails) { "$script:fails check(s) failed"; exit 1 } else { 'all checks passed' }
