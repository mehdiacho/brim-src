# The Android companion end to end, with Mehdi's phone over wireless adb (docs/notes/android-companion.md).
# - A test Brim listens on 127.0.0.1 only, and `adb reverse` carries the phone's own 127.0.0.1 to it,
#   so the firewall never asks and nothing listens on the LAN.
# - The app (app.brim.companion, installed beforehand) opens the pairing link the way the camera
#   would and pairs, then gets notification access.
# - A notification posted on the phone shows as a toast; its close button clears it on the phone.
# - After Brim restarts, the phone reconnects by itself.
# Afterwards the app's notification access and data are cleared (it stays installed), the tunnel is
# removed, and settings.txt and companion.txt are restored. Needs PowerShell 7.
param(
  [string]$Exe = 'X:\Projects\brim\target\release\brim.exe',
  [string]$Adb = "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe"
)
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'phone-test.ps1 needs PowerShell 7 (pwsh).' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class P {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int l, t, r, b; }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
}
'@
[P]::SetProcessDPIAware() | Out-Null
$pkg = 'app.brim.companion'; $listener = "$pkg/$pkg.NotifyService"
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"; $store = "$data\companion.txt"; $logFile = "$data\brim.log"
$original = Get-Content $settings -Raw
$hadStore = Test-Path $store; if ($hadStore) { $storeBackup = Get-Content $store -Raw }
$out = "$PSScriptRoot\phone"; New-Item -ItemType Directory $out -Force | Out-Null
$linkFile = "$out\link.txt"
$script:fails = 0
function check($what, $ok) { if ($ok) { "  ok   $what" } else { "  FAIL $what"; $script:fails++ } }
function adb { & $Adb @args 2>&1 | Out-String }
function window($class) { [P]::FindWindowW($class, [NullString]::Value) }
function rect($h) { $r = New-Object P+RECT; [P]::GetWindowRect($h, [ref]$r) | Out-Null; $r }
function shot($h, $name) {
  $r = rect $h; $b = New-Object Drawing.Bitmap ($r.r - $r.l), ($r.b - $r.t); $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen($r.l, $r.t, 0, 0, $b.Size); $g.Dispose(); $b.Save("$out\$name.png"); $b.Dispose()
}
function phone_shot($name) { & $Adb exec-out screencap -p > "$out\$name.png" }
function logged {
  if (-not (Test-Path $logFile)) { return '' }
  $b = [IO.File]::ReadAllBytes($logFile); $from = [Math]::Min($script:logStart, $b.Length)
  [Text.Encoding]::UTF8.GetString($b, $from, $b.Length - $from)
}
function wait_log($pattern, [int]$seconds) {
  for ($i = 0; $i -lt $seconds * 4; $i++) { if ((logged) -match $pattern) { return $true }; Start-Sleep -Milliseconds 250 }
  $false
}
function launch([switch]$Pair) {
  $env:BRIM_LOG = '1'; $env:BRIM_COMPANION_BIND = '127.0.0.1'
  if ($Pair) { $env:BRIM_COMPANION_TEST = $linkFile } else { Remove-Item Env:BRIM_COMPANION_TEST -ErrorAction SilentlyContinue }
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
# Post a click to BrimWindow at window DIPs, as fake-phone.ps1 does.
function click_dip($x, $y) {
  $h = window 'BrimWindow'; $r = rect $h; $s = ($r.r - $r.l) / 700
  $l = [IntPtr](((([int]($y * $s)) -band 0xFFFF) -shl 16) -bor (([int]($x * $s)) -band 0xFFFF))
  [P]::PostMessageW($h, 0x0200, [IntPtr]0, $l) | Out-Null; Start-Sleep -Milliseconds 200
  [P]::PostMessageW($h, 0x0201, [IntPtr]1, $l) | Out-Null; [P]::PostMessageW($h, 0x0202, [IntPtr]0, $l) | Out-Null
}
function listening { ((adb shell dumpsys notification) -split 'Live notification listeners')[1] -split 'Snoozed' | Select-Object -First 1 | Select-String -Quiet $pkg }
# Live notifications only: dumpsys also lists removed ones in its archive.
function on_phone { (adb shell cmd notification list) -match '\|brimtest\|' }

if ((adb shell pm list packages $pkg) -notmatch [regex]::Escape("package:$pkg")) { throw "$pkg isn't installed on the phone" }
$port = $null
try {
  $script:logStart = if (Test-Path $logFile) { (Get-Item $logFile).Length } else { 0 }
  Remove-Item $store, $linkFile -ErrorAction SilentlyContinue
  $text = ($original -replace '(?m)^(toast_style|notch_edge|notch_x)=.*\r?\n', '') + "toast_style=notch`n"
  Set-Content $settings $text -NoNewline
  adb shell input keyevent KEYCODE_WAKEUP | Out-Null
  launch -Pair

  'Pairing'
  for ($i = 0; $i -lt 20 -and -not (Test-Path $linkFile); $i++) { Start-Sleep -Milliseconds 250 }
  $link = if (Test-Path $linkFile) { (Get-Content $linkFile -Raw).Trim() } else { '' }
  if (-not $link) { throw 'Brim wrote no pairing link' }
  $port = [int]([Web.HttpUtility]::ParseQueryString(([Uri]$link).Query)['p'])
  check "adb reverse carries the phone's port $port to Brim" ((adb reverse "tcp:$port" "tcp:$port") -notmatch 'error')
  Start-Sleep -Milliseconds 500
  shot (window 'BrimPairing') 'pairing'
  # What the camera does after reading the QR code: open the link in the app.
  adb shell am start -a android.intent.action.VIEW -d "'$link'" $pkg | Out-Null
  check "the phone pairs" (wait_log 'companion: paired' 20)
  Start-Sleep -Milliseconds 1500
  phone_shot 'app-paired'
  check "the pairing window closed" ((window 'BrimPairing') -eq [IntPtr]::Zero)
  $kept = if (Test-Path $store) { Get-Content $store -Raw } else { '' }
  check "companion.txt keeps the phone" ($kept -match '(?m)^phone=')
  shot (window 'BrimWindow') 'connected'
  # Grant access with the app running: granted while it's stopped (fresh install, or after
  # `pm clear`), HyperOS lists the listener as enabled but never binds it.
  adb shell cmd notification disallow_listener $listener | Out-Null
  adb shell cmd notification allow_listener $listener | Out-Null
  $bound = $false
  for ($i = 0; $i -lt 20 -and -not $bound; $i++) { Start-Sleep -Milliseconds 500; $bound = listening }
  check "the app's notification listener is running" $bound

  'A notification'
  Start-Sleep -Milliseconds 2500
  adb shell cmd notification post -t "'Brim test'" brimtest "'Hello from the phone'" | Out-Null
  check "it reaches Brim" (wait_log 'companion: notification from com.android.shell' 10)
  Start-Sleep -Milliseconds 700
  shot (window 'BrimWindow') 'notification'
  check "it's on the phone" (on_phone)
  # The toast's close button: 23 DIPs in from its right end, 19 down (as in fake-phone.ps1).
  click_dip (350 + 190 - 23) 19
  for ($i = 0; $i -lt 12 -and (on_phone); $i++) { Start-Sleep -Milliseconds 250 }
  if (on_phone) { click_dip (350 + 190 - 23) 19; Start-Sleep -Milliseconds 2500 }
  check "closing the toast clears it on the phone" (-not (on_phone))
  shot (window 'BrimWindow') 'dismissed'

  'Reconnecting'
  $script:logStart = (Get-Item $logFile).Length
  launch
  check "after a restart Brim listens again" (wait_log 'companion: listening on 127\.0\.0\.1' 5)
  # The app backs off up to a minute between tries; reopening it makes it try at once.
  adb shell am start -n "$pkg/.MainActivity" | Out-Null
  check "the phone reconnects" (wait_log 'companion: connected' 70)
  Start-Sleep -Milliseconds 1500
  phone_shot 'app-reconnected'
  shot (window 'BrimWindow') 'reconnected'
  check "Brim is still running" (-not $script:proc.HasExited)
} finally {
  adb shell cmd notification disallow_listener $listener | Out-Null
  adb shell pm clear $pkg | Out-Null
  if ($port) { adb reverse --remove "tcp:$port" | Out-Null }
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Set-Content $settings $original -NoNewline
  if ($hadStore) { Set-Content $store $storeBackup -NoNewline } else { Remove-Item $store -ErrorAction SilentlyContinue }
  Remove-Item $linkFile -ErrorAction SilentlyContinue
  "log:"; (logged) -split "`n" | Where-Object { $_ -match 'companion' } | ForEach-Object { "  $_" }
  "the app's access and data cleared, tunnel removed, settings.txt and companion.txt restored; shots in $out"
}
if ($script:fails) { "$script:fails check(s) failed"; exit 1 } else { 'all checks passed' }
