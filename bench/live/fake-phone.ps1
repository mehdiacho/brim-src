# The Android companion's Brim side, against a fake phone on loopback (docs/notes/android-companion.md).
# - Brim started with BRIM_COMPANION_TEST opens the pairing window and writes the link there; the
#   QR code drawn in the window decodes to the same link.
# - Pairing with the link's secret gets a sealed welcome; the window says so and closes, and
#   companion.txt keeps the phone (its key sealed with DPAPI).
# - A battery report, a ping, a notification (shown as a toast), its close button (the phone is
#   told to dismiss it), a notification the phone removes, and now playing.
# - Pairing again without the window, and a resume with the wrong key, are refused. A resume with
#   the pair key works and replaces the older link, and still works after Brim restarts.
# Listens on 127.0.0.1 only (BRIM_COMPANION_BIND), so the firewall never asks. Clicks are posted
# only to BrimWindow. Restores settings.txt and companion.txt. Needs PowerShell 7 (HKDF, AES-GCM).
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
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"; $store = "$data\companion.txt"; $logFile = "$data\brim.log"
$original = Get-Content $settings -Raw
$hadStore = Test-Path $store; if ($hadStore) { $storeBackup = Get-Content $store -Raw }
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
  $b = [IO.File]::ReadAllBytes($logFile); $from = [Math]::Min($script:logStart, $b.Length)
  [Text.Encoding]::UTF8.GetString($b, $from, $b.Length - $from)
}
function launch([switch]$Pair) {
  $env:BRIM_LOG = '1'; $env:BRIM_COMPANION_BIND = '127.0.0.1'
  if ($Pair) { $env:BRIM_COMPANION_TEST = $linkFile } else { Remove-Item Env:BRIM_COMPANION_TEST -ErrorAction SilentlyContinue }
  # A Brim still on its way out holds the single-instance mutex, and the new one would quit.
  for ($try = 0; $try -lt 3; $try++) {
    Get-Process brim -ErrorAction SilentlyContinue | ForEach-Object { $_.Kill(); $_.WaitForExit(5000) | Out-Null }
    Start-Sleep -Milliseconds 300
    $script:proc = Start-Process $Exe -PassThru
    Start-Sleep -Milliseconds 800
    if (-not $script:proc.HasExited) { break }
  }
  Remove-Item Env:BRIM_LOG, Env:BRIM_COMPANION_BIND, Env:BRIM_COMPANION_TEST -ErrorAction SilentlyContinue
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
function seal($L, $msg) {
  $p = utf8 ($msg | ConvertTo-Json -Compress -Depth 5); $c = [byte[]]::new($p.Length); $t = [byte[]]::new(16)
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
function connect($mode, [byte[]]$psk, [string]$name = 'Fake Pixel') {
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
  seal $L @{ t = 'hello'; name = $name; model = 'Fake'; v = 1 }
  $L.Welcome = expect $L 'welcome'
  if ($null -eq $L.Welcome) { $tcp.Dispose(); return $null }
  $L
}
function hangup($L) { if ($L) { $L.Tcp.Dispose() } }
# Brim hung up on this link (rather than just being quiet).
function closed($L) {
  $L.S.ReadTimeout = 1500
  try { $L.S.Read([byte[]]::new(1), 0, 1) -eq 0 } catch { $_.Exception.InnerException.SocketErrorCode -ne 'TimedOut' }
}
# A small solid PNG for the notification's icon.
function icon_png {
  $b = New-Object Drawing.Bitmap 48, 48; $g = [Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::FromArgb(255, 52, 168, 83)); $g.Dispose()
  $m = New-Object IO.MemoryStream; $b.Save($m, [Drawing.Imaging.ImageFormat]::Png); return , $m.ToArray()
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
  $text = ($original -replace '(?m)^(toast_style|notch_edge|notch_x)=.*\r?\n', '') + "toast_style=notch`n"
  Set-Content $settings $text -NoNewline
  launch -Pair

  'Pairing window'
  for ($i = 0; $i -lt 20 -and -not (Test-Path $linkFile); $i++) { Start-Sleep -Milliseconds 250 }
  $link = if (Test-Path $linkFile) { (Get-Content $linkFile -Raw).Trim() } else { '' }
  check "Brim wrote the pairing link" ($link -like 'brim://pair?v=1&*')
  $pw = window 'BrimPairing'
  check "the pairing window is open" ($pw -ne [IntPtr]::Zero)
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
  Start-Sleep -Milliseconds 700
  if ($pw -ne [IntPtr]::Zero -and (window 'BrimPairing') -ne [IntPtr]::Zero) { shot (window 'BrimPairing') 'paired' | ForEach-Object Dispose }
  Start-Sleep -Milliseconds 2000
  check "the pairing window closed" ((window 'BrimPairing') -eq [IntPtr]::Zero)
  $kept = if (Test-Path $store) { Get-Content $store -Raw } else { '' }
  check "companion.txt keeps Brim's key and the phone" ($kept -match '(?m)^key=' -and $kept -match "(?m)^phone=$([regex]::Escape((b64 $script:me))) .+ Fake Pixel")
  check "and not the pair key in the clear" (-not $kept.Contains((b64 $a.PairKey)))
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
  # The tray menu's Phone section, then Brim goes.
  if ($c) { seal $c @{ t = 'battery'; level = 15; charging = $true }; Start-Sleep -Milliseconds 500 }
  [F]::PostMessageW((window 'BrimWindow'), 0x8014, [IntPtr]0, [IntPtr]0x205) | Out-Null
  Start-Sleep -Milliseconds 900
  $sb = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $m = New-Object Drawing.Bitmap $sb.Width, $sb.Height; $g = [Drawing.Graphics]::FromImage($m); $g.CopyFromScreen(0, 0, 0, 0, $m.Size); $g.Dispose(); $m.Save("$out\menu.png"); $m.Dispose()
} finally {
  foreach ($l in $links) { hangup $l }
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Set-Content $settings $original -NoNewline
  if ($hadStore) { Set-Content $store $storeBackup -NoNewline } else { Remove-Item $store -ErrorAction SilentlyContinue }
  Remove-Item $linkFile -ErrorAction SilentlyContinue
  "log:"; (logged) -split "`n" | Where-Object { $_ -match 'companion' } | ForEach-Object { "  $_" }
  "settings.txt and companion.txt restored; shots in $out"
}
if ($script:fails) { "$script:fails check(s) failed"; exit 1 } else { 'all checks passed' }
