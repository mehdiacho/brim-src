# N1, the phone notch spike (#77), on Mehdi's phone over adb: the questions docs/android-notch.md
# leaves open for approach A, answered from the debug app's own log (files/notch-spike.log) and
# screenshots. Needs a debug build of brim-android with the spike (branch claude/notch-spike or
# later); no PC Brim.
# - The ring and lip show around the camera hole (screenshot), or the log says why not (a refused
#   window is how HyperOS's extra "pop-up windows" permission would show).
# - A tap on the ring, inside the status bar: does the app get it, or does the shade open?
# - A tap on the lip, below the status bar: does the app get it?
# - -LockScreen: the screen off and on again; does the ring show on the lock screen? Unlocking is
#   by hand if the phone has a PIN.
# - -Accessibility: the same ring as an accessibility overlay. Does it sit above the status bar and
#   take a tap there? (Feeds N6, #86.)
# Full-screen video and a night's battery are by hand; the script says how at the end.
# adb is for this test only (#58). Everything it changes on the phone is put back: notification
# access, the overlay permission, the accessibility services and the spike's switch.
# Needs PowerShell 7.
param(
  [string]$Adb = "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe",
  [string]$Apk,
  [string]$Serial,
  [switch]$LockScreen,
  [switch]$Accessibility
)
if (-not (Test-Path $Adb)) { $Adb = 'X:\ai.tools\bin\platform-tools\adb.exe' }
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'notch-spike-test.ps1 needs PowerShell 7 (pwsh).' }
$ErrorActionPreference = 'Stop'
$pkg = 'app.brim.companion.debug'; $cls = 'app.brim.companion'; $listener = "$pkg/$cls.NotifyService"; $a11y = "$pkg/$cls.SpikeAccessibility"
$device = if ($Serial) { @('-s', $Serial) } else { @() }
function adb { & $Adb @device @args 2>&1 | Out-String }
$out = "$PSScriptRoot\notch-spike"; New-Item -ItemType Directory $out -Force | Out-Null
function phone_shot($name) { & $Adb @device exec-out screencap -p > "$out\$name.png" }
function spike_log { adb shell run-as $pkg cat files/notch-spike.log }
function spike($on) { adb shell am broadcast -a "$cls.NOTCH_SPIKE" -n "$pkg/$cls.SpikeReceiver" --ez on $(if ($on) { 'true' } else { 'false' }) | Out-Null }
function shade_open { (adb shell dumpsys window) -match 'mCurrentFocus=.*(NotificationShade|StatusBar)' }
$script:answers = [ordered]@{}
function answer($q, $a) { $script:answers[$q] = $a; "  $q`: $a" }

if ($Apk) { "installing $Apk (tap Install on the phone if it asks)"; adb install -r $Apk }
if (-not ((adb shell pm list packages $pkg) -match $pkg)) { throw "$pkg isn't installed" }
if (-not ((adb shell run-as $pkg id) -match 'uid=')) { throw "$pkg isn't a debug build: the spike is only in debug builds" }

# What to put back afterwards.
$hadListener = (adb shell cmd notification list_listeners 2>$null) -match [regex]::Escape($listener) -or ((adb shell settings get secure enabled_notification_listeners) -match [regex]::Escape($listener))
$overlayBefore = ((adb shell appops get $pkg SYSTEM_ALERT_WINDOW) -replace '\s+', ' ').Trim()
$a11yBefore = (adb shell settings get secure enabled_accessibility_services).Trim()
$a11yOnBefore = (adb shell settings get secure accessibility_enabled).Trim()
try {
  adb shell run-as $pkg rm -f files/notch-spike.log | Out-Null
  adb shell cmd notification allow_listener $listener | Out-Null
  adb shell appops set $pkg SYSTEM_ALERT_WINDOW allow | Out-Null
  adb shell am start -n "$pkg/$cls.MainActivity" | Out-Null
  Start-Sleep -Seconds 3
  adb shell input keyevent KEYCODE_HOME | Out-Null
  Start-Sleep -Seconds 1

  'The ring (app overlay)'
  spike $true
  Start-Sleep -Seconds 3
  phone_shot '1-resting'
  $log = spike_log
  if ($log -match 'overlay: add refused: (.+)') { answer 'Overlay window' "refused ($($Matches[1].Trim())): an extra OEM permission, or the overlay one, is missing" }
  $m = [regex]::Match($log, 'overlay: added, window (-?\d+),(-?\d+) (\d+)x(\d+) px, hole (\S+)')
  if (-not $m.Success) { throw "the ring wasn't added; the log says:`n$log" }
  $x = [int]$m.Groups[1].Value; $w = [int]$m.Groups[3].Value; $h = [int]$m.Groups[4].Value
  answer 'Overlay window' "added at $x,$($m.Groups[2].Value), ${w}x$h px; hole $($m.Groups[5].Value) (see 1-resting.png)"
  $sb = [regex]::Matches($log, 'overlay: status bar shown, height (\d+) px') | Select-Object -Last 1
  $bar = if ($sb) { [int]$sb.Groups[1].Value } else { [int]($h * 0.7) }
  $cx = $x + [int]($w / 2)

  'A tap on the ring, inside the status bar'
  $before = ([regex]::Matches((spike_log), 'overlay: tap')).Count
  adb shell input tap $cx ([int]($bar / 2)) | Out-Null
  Start-Sleep -Milliseconds 1200
  phone_shot '2-tap-ring'
  $got = ([regex]::Matches((spike_log), 'overlay: tap \d+ on the ring')).Count -gt 0 -and ([regex]::Matches((spike_log), 'overlay: tap')).Count -gt $before
  $shade = [bool](shade_open)
  answer 'Tap on the ring (inside the status bar)' $(if ($got) { 'reaches the app' } elseif ($shade) { 'the status bar takes it: the shade opened' } else { 'reaches neither (nothing logged, no shade)' })
  adb shell cmd statusbar collapse | Out-Null
  Start-Sleep -Milliseconds 800

  'A tap on the lip, below the status bar'
  $before = ([regex]::Matches((spike_log), 'overlay: tap')).Count
  adb shell input tap $cx ($bar + [int](($h - $bar) / 2)) | Out-Null
  Start-Sleep -Milliseconds 1200
  phone_shot '3-tap-lip'
  $got = ([regex]::Matches((spike_log), 'overlay: tap')).Count -gt $before
  answer 'Tap on the lip (below the status bar)' $(if ($got) { 'reaches the app' } else { 'not received' })
  adb shell cmd statusbar collapse | Out-Null

  if ($LockScreen) {
    'The lock screen'
    adb shell input keyevent KEYCODE_POWER | Out-Null
    Start-Sleep -Seconds 2
    adb shell input keyevent KEYCODE_WAKEUP | Out-Null
    Start-Sleep -Seconds 2
    phone_shot '4-lock-screen'
    answer 'Ring on the lock screen' 'see 4-lock-screen.png (the log has the keyguard state at screen on)'
    "  unlock the phone now if it has a PIN (waiting up to 60 s)"
    $until = (Get-Date).AddSeconds(60)
    while ((Get-Date) -lt $until -and -not ((spike_log) -match 'USER_PRESENT')) { Start-Sleep -Seconds 2 }
    adb shell wm dismiss-keyguard | Out-Null
  }

  if ($Accessibility) {
    'The accessibility overlay'
    $list = if ($a11yBefore -and $a11yBefore -ne 'null') { "${a11yBefore}:$a11y" } else { $a11y }
    adb shell settings put secure enabled_accessibility_services $list | Out-Null
    adb shell settings put secure accessibility_enabled 1 | Out-Null
    Start-Sleep -Seconds 3
    phone_shot '5-accessibility'
    $log = spike_log
    $m = [regex]::Match($log, 'accessibility: added, window (-?\d+),(-?\d+) (\d+)x(\d+) px')
    if ($log -match 'accessibility: add refused: (.+)') { answer 'Accessibility overlay' "refused ($($Matches[1].Trim()))" }
    elseif (-not $m.Success) { answer 'Accessibility overlay' 'not added (did Android start the service? On a sideloaded install, Allow restricted settings may be needed)' }
    else {
      answer 'Accessibility overlay' 'added; above or below the status bar: compare 5-accessibility.png with 1-resting.png'
      $before = ([regex]::Matches($log, 'accessibility: tap')).Count
      adb shell input tap ($([int]$m.Groups[1].Value) + [int]($([int]$m.Groups[3].Value) / 2)) ([int]($bar / 2)) | Out-Null
      Start-Sleep -Milliseconds 1200
      phone_shot '6-accessibility-tap'
      $got = ([regex]::Matches((spike_log), 'accessibility: tap')).Count -gt $before
      answer 'Tap on the accessibility ring (inside the status bar)' $(if ($got) { 'reaches the app' } elseif (shade_open) { 'the status bar takes it' } else { 'not received' })
      adb shell cmd statusbar collapse | Out-Null
    }
  }
} finally {
  spike $false
  Start-Sleep -Milliseconds 500
  spike_log | Set-Content "$out\notch-spike.log"
  # Put back what was there.
  adb shell settings put secure enabled_accessibility_services $(if ($a11yBefore -and $a11yBefore -ne 'null') { $a11yBefore } else { '""' }) | Out-Null
  if ($a11yOnBefore -and $a11yOnBefore -ne 'null') { adb shell settings put secure accessibility_enabled $a11yOnBefore | Out-Null }
  adb shell appops set $pkg SYSTEM_ALERT_WINDOW $(if ($overlayBefore -match 'allow') { 'allow' } else { 'default' }) | Out-Null
  if (-not $hadListener) { adb shell cmd notification disallow_listener $listener | Out-Null }
}

"`nAnswers (#77):"
$answers.GetEnumerator() | ForEach-Object { "- $($_.Key): $($_.Value)" }
@"

By hand, for the rest of #77:
- Full screen: switch the ring on in the app (Notch test card), play a video full screen, and see
  whether the ring hides; the log says "status bar hidden (full screen)" when the app saw it.
- HyperOS's "Display pop-up windows while running in the background": if the ring didn't show,
  turn it on under App info > Other permissions and run again.
- A night's battery: switch the ring on, unplug, and next morning run
  adb shell dumpsys batterystats $pkg (tests only), then switch it off.
Screenshots and the log are in $out.
"@
