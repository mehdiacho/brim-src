# Read check only: no clicks, no typing. Shows the reply toast from a test app ID and prints what
# Brim logged reading it, then removes the app ID and the toast.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [switch]$NoActivator, [switch]$NoInput)
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type 'using System; using System.Runtime.InteropServices; public static class R { [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); [DllImport("user32.dll")] public static extern uint GetDpiForSystem(); [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i); }'
[R]::SetProcessDPIAware() | Out-Null
$sc = [R]::GetDpiForSystem() / 96.0; $cx = [int]([R]::GetSystemMetrics(0) / 2)
function shot($name) { $w = [int](460 * $sc); $h = [int](120 * $sc); $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($cx - [int]($w / 2), 0, 0, 0, $b.Size); $b.Save("$PSScriptRoot\$name.png"); $g.Dispose() }
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$test = if ($env:TEST_AUMID) { $env:TEST_AUMID } else { 'Brim.ReplyTest' }
$aumKey = "HKCU:\Software\Classes\AppUserModelId\$test"
$actions = if ($NoInput) { '<actions><action content="Like" arguments="like" activationType="background"/></actions>' } else {
  '<actions><input id="tb" type="text" placeHolderContent="Message Ann"/><action content="Send" arguments="reply" hint-inputId="tb" activationType="background"/><action content="Like" arguments="like" activationType="background"/></actions>' }
$xml = "<toast launch=`"open`"><visual><binding template=`"ToastGeneric`"><text>Ann</text><text>Are you coming tonight?</text></binding></visual>$actions</toast>"
try {
  New-Item $aumKey -Force | Out-Null
  Set-ItemProperty $aumKey DisplayName 'Reply test'
  if (-not $NoActivator) { Set-ItemProperty $aumKey CustomActivator '{6d1f3c2a-8b4e-4f7a-9c3d-2e5b7a9f1c40}' }
  if (-not (Get-Process brim -ErrorAction SilentlyContinue)) {
    $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG; Start-Sleep -Seconds 4
  }
  $d = New-Object Windows.Data.Xml.Dom.XmlDocument; $d.LoadXml($xml)
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($test).Show((New-Object Windows.UI.Notifications.ToastNotification $d))
  Start-Sleep -Seconds 4.5
  shot 'reply-read'
} finally {
  Remove-Item $aumKey -Recurse -Force -ErrorAction SilentlyContinue
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($test) } catch {}
}
Get-Content "$env:LOCALAPPDATA\Brim\brim.log" -Tail 6 | Select-String 'notification'
