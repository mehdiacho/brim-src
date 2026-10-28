# "Hide Windows banners" end to end, with a test app ID only. Backs up settings.txt, turns the switch
# on, then: toast 1 (first from the app: Windows' banner still shows, Brim turns it off), toast 2
# (only Brim), hide/show Brim through its hotkey message (banners back, then off again), a reminder
# that must stay up, removed from the notification centre (Brim drops it), then WM_CLOSE (banners
# back). Then started again, toast 4 turns the banner off, and Brim alone is killed: its banner guard
# must put the banner back. Restores settings.txt and removes everything the test made. Prints the
# registry each step.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe')
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class B {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
}
'@
[B]::SetProcessDPIAware() | Out-Null
$sw = [B]::GetSystemMetrics(0); $sh = [B]::GetSystemMetrics(1)
function shot($name) {
  $b = New-Object Drawing.Bitmap $sw, $sh; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0, 0, 0, 0, $b.Size); $g.Dispose()
  $s = New-Object Drawing.Bitmap ([int]($sw / 2)), ([int]($sh / 2)); $g = [Drawing.Graphics]::FromImage($s); $g.DrawImage($b, 0, 0, $s.Width, $s.Height); $g.Dispose()
  $s.Save((Join-Path $PSScriptRoot "bb-$name.png")); $b.Dispose(); $s.Dispose()
}
function brim { $h = [B]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$test = 'Brim.BannerTest'
$aumKey = "HKCU:\Software\Classes\AppUserModelId\$test"
$setKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\$test"
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"
$backup = Join-Path $PSScriptRoot 'settings.txt.bak'
function toast($xml, $tag) {
  $d = New-Object Windows.Data.Xml.Dom.XmlDocument; $d.LoadXml($xml)
  $t = New-Object Windows.UI.Notifications.ToastNotification $d; $t.Tag = $tag; $t.Group = 'test'
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($test).Show($t)
}
function plain($text) { "<toast><visual><binding template=`"ToastGeneric`"><text>$text</text><text>Banner check</text></binding></visual></toast>" }
function state($step) {
  $v = (Get-ItemProperty $setKey -ErrorAction SilentlyContinue).ShowBanner
  $line = if (Test-Path "$data\banners.txt") { (Get-Content "$data\banners.txt" | Where-Object { $_ -like "$test*" }) -join ' ' } else { '(no banners.txt)' }
  "{0,-28} ShowBanner={1,-6} banners.txt: {2}" -f $step, $(if ($null -eq $v) { '(none)' } else { $v }), $line
}
Copy-Item $settings $backup -Force
try {
  New-Item $aumKey -Force | Out-Null
  Set-ItemProperty $aumKey DisplayName 'Banner test'
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  ((Get-Content $settings) | Where-Object { $_ -notlike 'banners=*' }) + 'banners=1' | Set-Content $settings
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  Start-Sleep -Seconds 5
  state 'started, switch on'

  toast (plain 'One: first from this app') 'one'
  Start-Sleep -Seconds 3.5; shot '1-first'
  Start-Sleep -Seconds 3
  state 'after toast 1'

  toast (plain 'Two: Brim only') 'two'
  Start-Sleep -Seconds 3.5; shot '2-second'
  Start-Sleep -Seconds 4

  [B]::PostMessageW((brim), 0x0312, [IntPtr]1, [IntPtr]0) | Out-Null   # WM_HOTKEY: hide
  Start-Sleep -Seconds 4
  state 'Brim hidden'
  [B]::PostMessageW((brim), 0x0312, [IntPtr]1, [IntPtr]0) | Out-Null   # show again
  Start-Sleep -Seconds 4
  state 'Brim shown again'

  toast "<toast scenario=`"reminder`"><visual><binding template=`"ToastGeneric`"><text>Three: reminder</text><text>Stays up</text></binding></visual><actions><action content=`"Dismiss`" arguments=`"dismiss`" activationType=`"system`"/></actions></toast>" 'three'
  Start-Sleep -Seconds 3.5; shot '3-reminder'
  Start-Sleep -Seconds 10; shot '4-reminder-later'
  [Windows.UI.Notifications.ToastNotificationManager]::History.Remove('three', 'test', $test)
  Start-Sleep -Seconds 4.5; shot '5-reminder-removed'

  [B]::PostMessageW((brim), 0x0010, [IntPtr]0, [IntPtr]0) | Out-Null   # WM_CLOSE
  Start-Sleep -Seconds 2
  "brim running after WM_CLOSE: $([bool](Get-Process brim -ErrorAction SilentlyContinue))"
  state 'after quit'

  # Killed rather than quit: only the guard can put the banner back.
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  Start-Sleep -Seconds 5
  toast (plain 'Four: before the kill') 'four'
  Start-Sleep -Seconds 4
  state 'after toast 4'
  $brimPid = 0; [B]::GetWindowThreadProcessId((brim), [ref]$brimPid) | Out-Null
  "guards running: $(@(Get-Process brim | Where-Object Id -ne $brimPid).Count)"
  Stop-Process -Id $brimPid -Force
  Start-Sleep -Seconds 2
  state 'after kill (guard)'
  $v = (Get-ItemProperty $setKey -ErrorAction SilentlyContinue).ShowBanner
  if ($v -eq 0) { 'FAIL: the banner is still off after Brim was killed' } else { 'ok: the guard put the banner back' }
  "brim processes left: $(@(Get-Process brim -ErrorAction SilentlyContinue).Count)"
  "--- banners.txt"; if (Test-Path "$data\banners.txt") { Get-Content "$data\banners.txt" }
} finally {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  Copy-Item $backup $settings -Force
  Remove-Item $setKey -Recurse -Force -ErrorAction SilentlyContinue
  Remove-Item $aumKey -Recurse -Force -ErrorAction SilentlyContinue
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($test) } catch {}
}
"--- brim.log"
Get-Content "$data\brim.log" -Tail 30 | Select-String 'notification|banners'
