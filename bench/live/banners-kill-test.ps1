# #44: banners come back when Brim is killed. With a test app ID only. Backs up settings.txt, then:
# switch off (no watchdog process), switch on and one toast (Brim turns the app's banner off and a
# `brim.exe --watch-banners` watchdog appears), Brim killed by its own PID (the watchdog puts the
# banner back and ends), then started again, a toast and WM_CLOSE (clean quit: the watchdog ends
# too). Prints PASS/FAIL per step. Restores settings.txt and removes everything the test made.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe')
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class K {
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
}
'@
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$test = 'Test.BrimBannerKill'
$aumKey = "HKCU:\Software\Classes\AppUserModelId\$test"
$setKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\$test"
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"
$backup = Join-Path $PSScriptRoot 'settings.txt.bak'
$fails = 0
function toast($text, $tag) {
  $d = New-Object Windows.Data.Xml.Dom.XmlDocument
  $d.LoadXml("<toast><visual><binding template=`"ToastGeneric`"><text>$text</text><text>Banner kill check</text></binding></visual></toast>")
  $t = New-Object Windows.UI.Notifications.ToastNotification $d; $t.Tag = $tag; $t.Group = 'test'
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($test).Show($t)
}
function banner { $v = (Get-ItemProperty $setKey -ErrorAction SilentlyContinue).ShowBanner; if ($null -eq $v) { '(none)' } else { "$v" } }
function watchdogs { @(Get-CimInstance Win32_Process -Filter "Name='brim.exe'" | Where-Object { $_.CommandLine -like '*--watch-banners*' }) }
function brim-pid { $h = [K]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { return 0 }; $p = 0; [K]::GetWindowThreadProcessId($h, [ref]$p) | Out-Null; $p }
function check($what, $ok) { if ($ok) { "PASS  $what" } else { "FAIL  $what"; $script:fails++ } }
function wait-for($seconds, $cond) { $end = (Get-Date).AddSeconds($seconds); while ((Get-Date) -lt $end) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 200 }; [bool](& $cond) }
# A killed Brim can take a while to let go of its single-instance mutex, so wait for it to be gone,
# and make sure the new one really started.
function stop-brim { $p = Get-Process brim -ErrorAction SilentlyContinue; $p | Stop-Process -Force; $p | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue }
function start-brim {
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  if (-not (wait-for 25 { (brim-pid) -ne 0 })) { throw 'Brim did not start' }
  Start-Sleep -Seconds 5
}
function set-switch($on) { ((Get-Content $settings) | Where-Object { $_ -notlike 'banners=*' }) + "banners=$on" | Set-Content $settings }
Copy-Item $settings $backup -Force
try {
  New-Item $aumKey -Force | Out-Null
  Set-ItemProperty $aumKey DisplayName 'Banner kill test'
  stop-brim

  "switch off"
  set-switch 0; start-brim
  toast 'Zero: switch off' 'zero'; Start-Sleep -Seconds 4
  check "no watchdog while the switch is off ($(@(watchdogs).Count))" (@(watchdogs).Count -eq 0)
  check "banner untouched: $(banner)" ((banner) -eq '(none)')
  stop-brim

  "switch on, then kill Brim by its PID"
  set-switch 1; start-brim
  toast 'One: first from this app' 'one'; Start-Sleep -Seconds 4
  check "banner off: $(banner)" ((banner) -eq '0')
  check "one watchdog ($(@(watchdogs).Count))" (@(watchdogs).Count -eq 1)
  $id = brim-pid; "  Brim PID $id, watchdog $(@(watchdogs).ProcessId)"
  $killed = Get-Date; Stop-Process -Id $id -Force
  check "banner back after the kill: $(banner)" (wait-for 20 { (banner) -eq '(none)' })
  "  banner back {0:n1} s after the kill" -f ((Get-Date) - $killed).TotalSeconds
  check 'watchdog ended' (wait-for 5 { @(watchdogs).Count -eq 0 })
  Wait-Process -Id $id -Timeout 30 -ErrorAction SilentlyContinue
  "  Brim gone {0:n1} s after the kill" -f ((Get-Date) - $killed).TotalSeconds
  $line = (Get-Content "$data\banners.txt" -ErrorAction SilentlyContinue | Where-Object { $_ -like "$test*" }) -join ' '
  check "banners.txt says known: $line" ($line -like "*`tknown")

  "start again, then a clean quit"
  start-brim
  toast 'Two: again' 'two'; Start-Sleep -Seconds 4
  check "banner off again: $(banner)" ((banner) -eq '0')
  check "one watchdog ($(@(watchdogs).Count))" (@(watchdogs).Count -eq 1)
  [K]::PostMessageW([K]::FindWindowW('BrimWindow', [NullString]::Value), 0x0010, [IntPtr]0, [IntPtr]0) | Out-Null   # WM_CLOSE
  check "banner back after quit: $(banner)" (wait-for 3 { (banner) -eq '(none)' })
  check 'watchdog ended after quit' (wait-for 3 { @(watchdogs).Count -eq 0 })
  check 'no brim.exe left' (wait-for 3 { -not (Get-Process brim -ErrorAction SilentlyContinue) })
} finally {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Copy-Item $backup $settings -Force
  Remove-Item $setKey -Recurse -Force -ErrorAction SilentlyContinue
  Remove-Item $aumKey -Recurse -Force -ErrorAction SilentlyContinue
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($test) } catch {}
}
"--- brim.log"
Get-Content "$data\brim.log" -Tail 40 | Select-String 'banners'
if ($fails) { "FAILED: $fails" } else { 'ALL PASSED' }
