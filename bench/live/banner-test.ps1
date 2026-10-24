# Does ShowBanner=0 (per app, as Settings writes it) stop Windows' banner straight away, and does
# Brim still get the notification? Uses only a test app ID; no real app's setting is touched.
# Toast 1 with banners on, toast 2 after ShowBanner=0. Screenshots the bottom-right corner and the
# notch each time, then removes the test app ID, its setting and its toasts.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type 'using System; using System.Runtime.InteropServices; public static class R { [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); [DllImport("user32.dll")] public static extern uint GetDpiForSystem(); [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i); }'
[R]::SetProcessDPIAware() | Out-Null
$sc = [R]::GetDpiForSystem() / 96.0
$sw = [R]::GetSystemMetrics(0); $sh = [R]::GetSystemMetrics(1); $cx = [int]($sw / 2)
function grab($name, $x, $y, $w, $h) { $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($x, $y, 0, 0, $b.Size); $b.Save("$PSScriptRoot\$name.png"); $g.Dispose() }
# Whole screen at half size: the taskbar is on the left here, so banners may not be bottom-right.
function shots($tag) {
  $b = New-Object Drawing.Bitmap $sw, $sh; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0, 0, 0, 0, $b.Size); $g.Dispose()
  $s = New-Object Drawing.Bitmap ([int]($sw / 2)), ([int]($sh / 2)); $g = [Drawing.Graphics]::FromImage($s); $g.DrawImage($b, 0, 0, $s.Width, $s.Height); $g.Dispose()
  $s.Save("$PSScriptRoot\banner-$tag-screen.png"); $b.Dispose(); $s.Dispose()
}
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$test = 'Brim.BannerTest'
$aumKey = "HKCU:\Software\Classes\AppUserModelId\$test"
$setKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\$test"
function toast($title) {
  $d = New-Object Windows.Data.Xml.Dom.XmlDocument
  $d.LoadXml("<toast><visual><binding template=`"ToastGeneric`"><text>$title</text><text>Banner check</text></binding></visual></toast>")
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($test).Show((New-Object Windows.UI.Notifications.ToastNotification $d))
}
try {
  New-Item $aumKey -Force | Out-Null
  Set-ItemProperty $aumKey DisplayName 'Banner test'
  toast 'One: banners on'
  Start-Sleep -Seconds 3.5
  shots 'on'
  Start-Sleep -Seconds 4
  if (-not (Test-Path $setKey)) { New-Item $setKey -Force | Out-Null }
  New-ItemProperty $setKey ShowBanner -Value 0 -PropertyType DWord -Force | Out-Null
  Start-Sleep -Seconds 1
  toast 'Two: banners off'
  Start-Sleep -Seconds 3.5
  shots 'off'
  Start-Sleep -Seconds 3
  $hist = [Windows.UI.Notifications.ToastNotificationManager]::History.GetHistory($test)
  "in Action Center: $($hist.Count)"
} finally {
  Remove-Item $setKey -Recurse -Force -ErrorAction SilentlyContinue
  Remove-Item $aumKey -Recurse -Force -ErrorAction SilentlyContinue
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($test) } catch {}
}
