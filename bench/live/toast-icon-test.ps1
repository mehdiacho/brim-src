# Icons: A carries an appLogoOverride image (percent-encoded file URL); B comes from an app ID
# whose only icon is its registered IconUri. Closes A with its close button, screenshots both.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe')
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Q {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern uint GetDpiForSystem();
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  public static void Click(int x, int y) { SetCursorPos(x, y); System.Threading.Thread.Sleep(120); mouse_event(2, 0, 0, 0, UIntPtr.Zero); System.Threading.Thread.Sleep(60); mouse_event(4, 0, 0, 0, UIntPtr.Zero); }
}
'@
[Q]::SetProcessDPIAware() | Out-Null
$s = [Q]::GetDpiForSystem() / 96.0
$cx = [int]([Q]::GetSystemMetrics(0) / 2)
function px([double]$dip) { [int]($dip * $s) }
function shot($name) {
  $w = px 460; $h = px 120
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen($cx - [int]($w / 2), 0, 0, 0, $b.Size); $b.Save("$PSScriptRoot\$name.png"); $g.Dispose()
}
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
function toast($aumid, $xml) {
  $d = New-Object Windows.Data.Xml.Dom.XmlDocument; $d.LoadXml($xml)
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($aumid).Show((New-Object Windows.UI.Notifications.ToastNotification $d))
}
$ps = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe'
$test = 'Brim.IconTest'
$key = "HKCU:\Software\Classes\AppUserModelId\$test"
$png = 'X:\Projects\brim\packaging\assets\Square150x150Logo.png'
try {
  New-Item $key -Force | Out-Null
  Set-ItemProperty $key DisplayName 'Icon test'
  Set-ItemProperty $key IconUri $png
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  [Q]::SetCursorPos(400, 900) | Out-Null
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  Start-Sleep -Seconds 4
  $enc = [Uri]::EscapeDataString($png)
  toast $ps "<toast><visual><binding template=`"ToastGeneric`"><image placement=`"appLogoOverride`" src=`"file:///$enc`"/><text>Logo override</text><text>The icon comes from the toast itself.</text></binding></visual></toast>"
  toast $test '<toast><visual><binding template="ToastGeneric"><text>Registered icon</text><text>The icon comes from the app ID registration.</text></binding></visual></toast>'
  Start-Sleep -Seconds 4.5
  shot 'icon-a'
  [Q]::Click($cx + (px 167), (px 19))
  Start-Sleep -Seconds 1.5
  shot 'icon-b'
  [Q]::Click($cx + (px 167), (px 19))
  Start-Sleep -Seconds 1
  [Q]::SetCursorPos(400, 900) | Out-Null
} finally {
  Remove-Item $key -Recurse -Force -ErrorAction SilentlyContinue
  foreach ($a in $ps, $test) { try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($a) } catch {} }
}
Get-Content "$env:LOCALAPPDATA\Brim\brim.log" -Tail 30 | Select-String 'notification'
