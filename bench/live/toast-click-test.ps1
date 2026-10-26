# Two toasts at once: A (buttons, protocol launches) then B (through a toast activator).
# Clicks A's first button, then B's body, screenshotting each. Cleans up after itself.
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
$test = 'Brim.ActivatorTest'
$key = "HKCU:\Software\Classes\AppUserModelId\$test"

try {
  New-Item $key -Force | Out-Null
  Set-ItemProperty $key DisplayName 'Activator test'
  Set-ItemProperty $key CustomActivator '{bebd6a5e-1b14-4a57-a195-c772d28b6d15}'

  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  [Q]::SetCursorPos(400, 900) | Out-Null
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  Start-Sleep -Seconds 4

  toast $ps @'
<toast launch="ms-calculator:" activationType="protocol"><visual><binding template="ToastGeneric"><text>Two buttons</text><text>The first opens Calculator, the second only puts this away.</text></binding></visual>
<actions><action content="Calculator" arguments="ms-calculator:" activationType="protocol"/><action content="Dismiss" arguments="dismiss" activationType="system"/></actions></toast>
'@
  toast $test @'
<toast launch="action=LaunchApp&amp;tag=brimtest"><visual><binding template="ToastGeneric"><text>Through the activator</text><text>Clicking this asks WhatsApp's activator to open WhatsApp.</text></binding></visual></toast>
'@
  Start-Sleep -Seconds 4.5   # one poll (3 s) plus the grow
  shot 'toast-a'
  [Q]::Click($cx - (px 57), (px 77))
  Start-Sleep -Seconds 1.5
  shot 'toast-b'
  [Q]::Click($cx, (px 30))
  Start-Sleep -Seconds 2
  [Q]::SetCursorPos(400, 900) | Out-Null
  "calculator: " + [bool](Get-Process CalculatorApp -ErrorAction SilentlyContinue)
  Start-Sleep -Seconds 1
} finally {
  Remove-Item $key -Recurse -Force -ErrorAction SilentlyContinue
  foreach ($a in $ps, $test) { try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($a) } catch {} }
  Get-Process CalculatorApp -ErrorAction SilentlyContinue | Stop-Process -Force
}
Get-Content "$env:LOCALAPPDATA\Brim\brim.log" -Tail 60 | Select-String 'notification'
