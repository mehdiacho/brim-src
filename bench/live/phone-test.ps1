# The Android companion end to end, with Mehdi's phone over wireless adb (docs/notes/android-companion.md).
# - A test Brim listens on 127.0.0.1 only, and `adb reverse` carries the phone's own 127.0.0.1 to it,
#   so the firewall never asks and nothing listens on the LAN.
# - The app's debug build (app.brim.companion.debug, installed beforehand) opens the pairing link the way the camera
#   would and pairs, then gets notification access.
# - A notification posted on the phone shows as a toast; its close button clears it on the phone.
# - After Brim restarts, the phone reconnects by itself.
# - Stage 2 (issue #40), with Share clipboard on: text shared to "Send to PC" lands on the PC's
#   clipboard, a copy on the PC goes to the phone, and a file shared to "Send to PC" reaches the
#   shelf folder whole (through a media-store URI, or the debug build's own folder where the shell
#   can't grant one, as on the emulator).
# -Apk installs that build first (HyperOS may ask on the phone for Install to be tapped; the NAS
# emulator, -Serial 192.168.0.2:5555, never asks).
# The test Brim keeps its files in a folder of its own (BRIM_DATA, under TEMP, seeded with a copy of
# settings.txt), so Mehdi's settings, history, shelf and paired phone are never touched. Afterwards
# the app's notification access and data are cleared (it stays installed), the tunnel is removed,
# the test's folder and its file on the phone are deleted, and the clipboard's text is put back.
# Needs PowerShell 7.
param(
  [string]$Exe = 'X:\Projects\brim\target\release\brim.exe',
  [string]$Adb = "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe",
  [string]$Apk,
  # Which device, when more than one is connected: the NAS emulator is 192.168.0.2:5555.
  [string]$Serial
)
# pwsh from the Store can't see %LOCALAPPDATA%\Android (package virtualization): use the copy.
if (-not (Test-Path $Adb)) { $Adb = 'X:\ai.tools\bin\platform-tools\adb.exe' }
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
# The debug build: its own package beside the everyday app, so this test's `pm clear` can't cost the
# phone its real pairing. Its classes keep the app's namespace, so activities are named in full.
$pkg = 'app.brim.companion.debug'; $cls = 'app.brim.companion'; $listener = "$pkg/$cls.NotifyService"
# Mehdi's settings are only read, as the starting point for the test's own.
$original = Get-Content "$env:LOCALAPPDATA\Brim\settings.txt" -Raw
$data = Join-Path ([IO.Path]::GetTempPath()) "brim-phone-test-$PID"
Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue; New-Item -ItemType Directory $data | Out-Null
$settings = "$data\settings.txt"; $store = "$data\companion.txt"; $logFile = "$data\brim.log"
$shelfDir = "$data\Shelf"; $shelfBefore = @()
$clipBefore = Get-Clipboard -Raw
$phoneFile = '/sdcard/Download/brim-phone-test.bin'
$out = "$PSScriptRoot\phone"; New-Item -ItemType Directory $out -Force | Out-Null
$linkFile = "$out\link.txt"
$script:fails = 0
function check($what, $ok) { if ($ok) { "  ok   $what" } else { "  FAIL $what"; $script:fails++ } }
$device = if ($Serial) { @('-s', $Serial) } else { @() }
function adb { & $Adb @device @args 2>&1 | Out-String }
function window($class) { [P]::FindWindowW($class, [NullString]::Value) }
function rect($h) { $r = New-Object P+RECT; [P]::GetWindowRect($h, [ref]$r) | Out-Null; $r }
function shot($h, $name) {
  $r = rect $h; $b = New-Object Drawing.Bitmap ($r.r - $r.l), ($r.b - $r.t); $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen($r.l, $r.t, 0, 0, $b.Size); $g.Dispose(); $b.Save("$out\$name.png"); $b.Dispose()
}
function phone_shot($name) { & $Adb @device exec-out screencap -p > "$out\$name.png" }
function logged {
  if (-not (Test-Path $logFile)) { return '' }
  # Brim has the log open for writing, so read it sharing that.
  $f = [IO.File]::Open($logFile, 'Open', 'Read', 'ReadWrite'); $b = [byte[]]::new($f.Length); [void]$f.Read($b, 0, $b.Length); $f.Close(); $from = [Math]::Min($script:logStart, $b.Length)
  [Text.Encoding]::UTF8.GetString($b, $from, $b.Length - $from)
}
function wait_log($pattern, [int]$seconds) {
  for ($i = 0; $i -lt $seconds * 4; $i++) { if ((logged) -match $pattern) { return $true }; Start-Sleep -Milliseconds 250 }
  $false
}
# Settings for the test Brim: Mehdi's, with these keys replaced. The clicks use the pill's layout,
# and a test build must never update itself.
function test_settings([string]$extra) {
  $keys = 'toast_style|notch_edge|notch_x|shape|auto_download|auto_install|banners|phone_clipboard'
  Set-Content $settings (($original -replace "(?m)^($keys)=.*\r?\n", '') + "shape=pill`nauto_download=0`nauto_install=0`nbanners=0`ntoast_style=notch`n$extra") -NoNewline
}
function launch([switch]$Pair) {
  $env:BRIM_LOG = '1'; $env:BRIM_COMPANION_BIND = '127.0.0.1'; $env:BRIM_DATA = $data; $env:BRIM_NO_WINDOWS_NOTIFICATIONS = '1'
  if ($Pair) { $env:BRIM_COMPANION_TEST = $linkFile } else { Remove-Item Env:BRIM_COMPANION_TEST -ErrorAction SilentlyContinue }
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
# Post a click to BrimWindow at window DIPs, as fake-phone.ps1 does.
function click_dip($x, $y) {
  $h = window 'BrimWindow'; $r = rect $h; $s = ($r.r - $r.l) / 700
  $l = [IntPtr](((([int]($y * $s)) -band 0xFFFF) -shl 16) -bor (([int]($x * $s)) -band 0xFFFF))
  [P]::PostMessageW($h, 0x0200, [IntPtr]0, $l) | Out-Null; Start-Sleep -Milliseconds 200
  [P]::PostMessageW($h, 0x0201, [IntPtr]1, $l) | Out-Null; [P]::PostMessageW($h, 0x0202, [IntPtr]0, $l) | Out-Null
}
function listening { ((adb shell dumpsys notification) -split 'Live notification listeners')[1] -split 'Snoozed' | Select-Object -First 1 | Select-String -Quiet $pkg }
# Tap the middle of the first on-screen view whose text matches $pattern, scrolling down for it if
# need be. A slow emulator's "isn't responding" dialog is waited out first, so the tap lands on the app.
function tap_text($pattern) {
  # uiautomator writes UTF-8 (the app's ▸ and ▾ among it); read it as that, whatever the console says.
  [Console]::OutputEncoding = [Text.Encoding]::UTF8
  # From the top, so a view above the first one shown is found too.
  1..3 | ForEach-Object { adb shell input swipe 500 700 500 1700 200 | Out-Null }
  Start-Sleep -Milliseconds 600
  for ($i = 0; $i -lt 10; $i++) {
    adb shell am broadcast -a android.intent.action.CLOSE_SYSTEM_DIALOGS | Out-Null
    adb shell uiautomator dump /data/local/tmp/brim-ui.xml | Out-Null
    # A busy emulator can fail the dump and leave no file: look again rather than stop the test.
    $raw = adb shell cat /data/local/tmp/brim-ui.xml
    if ($raw -notmatch '<hierarchy') { Start-Sleep -Seconds 2; continue }
    $xml = [xml]$raw
    $wait =$xml.SelectNodes('//node') | Where-Object { $_.'resource-id' -eq 'android:id/aerr_wait' } | Select-Object -First 1
    if ($wait -and $wait.bounds -match '\[(\d+),(\d+)\]\[(\d+),(\d+)\]') {
      adb shell input tap ([int](([int]$Matches[1] + [int]$Matches[3]) / 2)) ([int](([int]$Matches[2] + [int]$Matches[4]) / 2)) | Out-Null
      Start-Sleep -Milliseconds 800
      continue
    }
    # A clickable Compose row reports its children's text merged, so a label may be followed by its note.
    $node = $xml.SelectNodes('//node') | Where-Object { $_.text -cmatch $pattern -or $_.'content-desc' -cmatch $pattern } | Select-Object -First 1
    if ($node -and $node.bounds -match '\[(\d+),(\d+)\]\[(\d+),(\d+)\]') {
      Write-Host "       tapping '$($node.text)$($node.'content-desc')' at $($node.bounds)"
      adb shell input tap ([int](([int]$Matches[1] + [int]$Matches[3]) / 2)) ([int](([int]$Matches[2] + [int]$Matches[4]) / 2)) | Out-Null
      Start-Sleep -Milliseconds 800
      return $true
    }
    # The first few misses wait for Brim's settings to arrive; then scroll, slowly enough not to fling.
    if ($i -ge 3) { adb shell input swipe 500 1500 500 1000 800 | Out-Null }
    Start-Sleep -Milliseconds 1000
  }
  $false
}
# Live notifications only: dumpsys also lists removed ones in its archive.
function on_phone { (adb shell cmd notification list) -match '\|brimtest\|' }

if ($Apk) {
  "installing $Apk (tap Install on the phone if it asks)"
  $r = adb install -r $Apk
  # Each CI run signs debug builds with its own throwaway key. Only the test build is ever removed.
  if ($r -match 'INSTALL_FAILED_UPDATE_INCOMPATIBLE') { adb uninstall $pkg | Out-Null; $r = adb install -r $Apk }
  if ($r -notmatch 'Success') { throw "the app didn't install: $r" }
}
if ((adb shell pm list packages $pkg) -notmatch [regex]::Escape("package:$pkg")) { throw "$pkg isn't installed on the phone" }
$port = $null
try {
  $script:logStart = if (Test-Path $logFile) { (Get-Item $logFile).Length } else { 0 }
  Remove-Item $linkFile -ErrorAction SilentlyContinue
  test_settings ''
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
  $stored = if (Test-Path $store) { Get-Content $store -Raw } else { '' }
  check "companion.txt keeps the phone" ($stored -match '(?m)^phone=')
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
  adb shell am start -n "$pkg/$cls.MainActivity" | Out-Null
  check "the phone reconnects" (wait_log 'companion: connected' 70)
  Start-Sleep -Milliseconds 1500
  phone_shot 'app-reconnected'
  shot (window 'BrimWindow') 'reconnected'
  check "Brim is still running" (-not $script:proc.HasExited)

  # What a phone's cleaner does (HyperOS's OneKeyClean, SwipeUpClean): the pairing has to outlive it.
  'Force-stopped by the phone'
  $phonesBefore = @((Get-Content $store) -match '^phone=').Count
  $script:logStart = (Get-Item $logFile).Length
  adb shell am force-stop $pkg | Out-Null
  check "Brim sees the link drop" (wait_log 'companion: .*closed' 15)
  # Not a pass or fail: says whether anything brings it back before the app is opened.
  Start-Sleep -Seconds 20
  "       on its own after 20 s: connected=$((logged) -match 'companion: connected') listener=$([bool](listening))"
  # Android may already have brought it back (stock does; HyperOS may not), so an earlier line counts.
  adb shell am start -n "$pkg/$cls.MainActivity" | Out-Null
  check "it's connected once the app is open, with no new pairing" (wait_log 'companion: connected' 30)
  check "Brim still has the same one phone" (@((Get-Content $store) -match '^phone=').Count -eq $phonesBefore)
  $bound = $false
  for ($i = 0; $i -lt 40 -and -not $bound; $i++) { $bound = [bool](listening); if (-not $bound) { Start-Sleep -Milliseconds 500 } }
  check "the notification listener comes back" $bound
  phone_shot 'app-after-force-stop'
  check "Brim is still running" (-not $script:proc.HasExited)

  'Stage 2'
  $script:logStart = (Get-Item $logFile).Length
  test_settings "phone_clipboard=1`n"
  launch
  adb shell am start -n "$pkg/$cls.MainActivity" | Out-Null
  check "the phone reconnects with Share clipboard on" (wait_log 'companion: connected' 70)
  Start-Sleep -Milliseconds 1500
  phone_shot 'app-stage2'
  # Text shared from any app to "Send to PC".
  $fromPhone = "brim phone test $(Get-Random -Maximum 100000)"
  adb shell am start -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT "'$fromPhone'" -n "$pkg/$cls.ShareActivity" | Out-Null
  check "shared text reaches Brim" (wait_log 'companion: clip from the phone' 10)
  Start-Sleep -Milliseconds 800
  check "and lands on the PC's clipboard" ((Get-Clipboard -Raw) -eq $fromPhone)
  shot (window 'BrimWindow') 'clip-from-phone'
  # A copy on the PC.
  $script:logStart = (Get-Item $logFile).Length
  Set-Clipboard "brim phone test from the PC $(Get-Random -Maximum 100000)"
  check "a copy on the PC is sent to the phone" (wait_log 'companion: clip sent' 5)
  # A file shared to "Send to PC". First through the media store, as a gallery or file manager
  # would. The shell may not be allowed to grant the app that URI (the emulator refuses), so then
  # the debug build's own folder (run-as) and a file:// URI, which reaches the same transfer code.
  $bytes = [byte[]]::new(300000); [Random]::new(9).NextBytes($bytes)
  $local = "$out\brim-phone-test.bin"; [IO.File]::WriteAllBytes($local, $bytes)
  adb push $local $phoneFile | Out-Null
  adb shell am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d "file://$phoneFile" | Out-Null
  $id = $null
  for ($i = 0; $i -lt 10 -and -not $id; $i++) {
    Start-Sleep -Milliseconds 500
    $q = adb shell content query --uri content://media/external/file --projection _id --where '"_display_name=''brim-phone-test.bin''"'
    if ($q -match '_id=(\d+)') { $id = $Matches[1] }
  }
  $script:logStart = (Get-Item $logFile).Length
  $via = $null
  if ($id) {
    adb shell am start -a android.intent.action.SEND -t application/octet-stream --grant-read-uri-permission --eu android.intent.extra.STREAM "content://media/external/file/$id" -n "$pkg/$cls.ShareActivity" | Out-Null
    if (wait_log 'companion: file \d+ coming' 8) { $via = 'a media-store URI' }
  }
  if (-not $via) {
    adb push $local /data/local/tmp/brim-phone-test.bin | Out-Null
    adb shell chmod 644 /data/local/tmp/brim-phone-test.bin | Out-Null
    adb shell run-as $pkg cp /data/local/tmp/brim-phone-test.bin files/brim-phone-test.bin | Out-Null
    adb shell am start -a android.intent.action.SEND -t application/octet-stream --eu android.intent.extra.STREAM "file:///data/user/0/$pkg/files/brim-phone-test.bin" -n "$pkg/$cls.ShareActivity" | Out-Null
    if (wait_log 'companion: file \d+ coming' 8) { $via = "the app's own folder (run-as)" }
  }
  Start-Sleep -Milliseconds 800
  phone_shot 'share-sheet'
  check "a shared file starts for Brim (via $via)" $via
  if ($via) {
    check "the file reaches the shelf" (wait_log 'companion: file \d+ on the shelf' 30)
    Start-Sleep -Milliseconds 1200
    shot (window 'BrimWindow') 'file-on-shelf'
    phone_shot 'share-done'
    $new = @(Get-ChildItem $shelfDir -Force | Where-Object { $_.Name -notin $shelfBefore -and $_.Name -notlike '.brim-*' })
    check "one new file, whole ($($new.Name -join ', '))" ($new.Count -eq 1 -and [Linq.Enumerable]::SequenceEqual([IO.File]::ReadAllBytes($new[0].FullName), $bytes))
    check "with the Mark of the Web" ($new.Count -eq 1 -and (Get-Content $new[0].FullName -Stream Zone.Identifier -ErrorAction SilentlyContinue) -contains 'ZoneId=3')
  }

  # The app's own screen shows Brim's settings (#56): open Notch, flip Flared ears, see it land.
  adb shell am start -n "$pkg/$cls.MainActivity" | Out-Null
  check "the app's screen asks Brim for its settings" (wait_log 'companion: settings asked for' 10)
  $earsBefore = [regex]::Match((Get-Content $settings -Raw), '(?m)^ears=(\d)').Groups[1].Value
  check "the Notch section opens" (tap_text '(^|\s)Notch$')
  check "and Flared ears changes on the PC" ((tap_text '^Flared ears') -and (wait_log 'companion: setting \d+ changed from the phone' 10))
  Start-Sleep -Milliseconds 500
  $earsAfter = [regex]::Match((Get-Content $settings -Raw), '(?m)^ears=(\d)').Groups[1].Value
  check "settings.txt has the new value (ears $earsBefore -> $earsAfter)" ($earsAfter -ne '' -and $earsAfter -ne $earsBefore)
  phone_shot 'control-centre'
  check "Brim is still running" (-not $script:proc.HasExited)
} finally {
  adb shell cmd notification disallow_listener $listener | Out-Null
  if ($pkg -notlike '*.debug') { throw "won't clear ${pkg}: only the test build" }
  adb shell pm clear $pkg | Out-Null
  if ($port) { adb reverse --remove "tcp:$port" | Out-Null }
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  if ($null -ne $clipBefore) { Set-Clipboard $clipBefore } else { Set-Clipboard $null }
  adb shell rm -f $phoneFile /data/local/tmp/brim-phone-test.bin /data/local/tmp/brim-ui.xml | Out-Null
  Remove-Item $linkFile, "$out\brim-phone-test.bin" -ErrorAction SilentlyContinue
  "log:"; (logged) -split "`n" | Where-Object { $_ -match 'companion' } | ForEach-Object { "  $_" }
  Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
  "the app's access and data cleared, tunnel removed, the test's folder removed, clipboard text put back; shots in $out"
}
if ($script:fails) { "$script:fails check(s) failed"; exit 1 } else { 'all checks passed' }
