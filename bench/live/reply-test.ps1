# Replies: a test app ID whose CustomActivator is the probe activator (a local COM server that
# logs what it's handed). Toast A: open the reply box, type, Enter. Toast B: open it, Esc, then the
# Like button (which carries the empty box). Screenshots each step; cleans up after.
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
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  public static void Click(int x, int y) { SetCursorPos(x, y); System.Threading.Thread.Sleep(120); mouse_event(2, 0, 0, 0, UIntPtr.Zero); System.Threading.Thread.Sleep(60); mouse_event(4, 0, 0, 0, UIntPtr.Zero); }
}
'@
[Q]::SetProcessDPIAware() | Out-Null
$s = [Q]::GetDpiForSystem() / 96.0
$cx = [int]([Q]::GetSystemMetrics(0) / 2)
function px([double]$dip) { [int]($dip * $s) }
# Keys go to Brim's window only, never to whatever is in front.
function brim { $h = [Q]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function type-brim([string]$text) { $h = brim; foreach ($c in $text.ToCharArray()) { [Q]::PostMessageW($h, 0x0102, [IntPtr][int]$c, [IntPtr]1) | Out-Null; Start-Sleep -Milliseconds 15 } }
function key-brim([int]$vk) { [Q]::PostMessageW((brim), 0x0100, [IntPtr]$vk, [IntPtr]1) | Out-Null }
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
$clsid = '{6d1f3c2a-8b4e-4f7a-9c3d-2e5b7a9f1c40}'
$probe = "$PSScriptRoot\activator-probe\target\release\activator-probe.exe"
$log = "$PSScriptRoot\activator-probe\target\release\probe.log"
$test = 'Brim.ReplyTest'
$aumKey = "HKCU:\Software\Classes\AppUserModelId\$test"
$clsKey = "HKCU:\Software\Classes\CLSID\$clsid"
$xmlFor = { param($who, $tag) @"
<toast launch="open-$tag"><visual><binding template="ToastGeneric"><text>$who</text><text>Are you coming tonight?</text></binding></visual>
<actions><input id="tb" type="text" placeHolderContent="Message $who"/>
<action content="Send" arguments="reply-$tag" hint-inputId="tb" activationType="background"/>
<action content="Like" arguments="like-$tag" activationType="background"/></actions></toast>
"@ }
try {
  Remove-Item $log -ErrorAction SilentlyContinue
  New-Item $aumKey -Force | Out-Null
  Set-ItemProperty $aumKey DisplayName 'Reply test'
  Set-ItemProperty $aumKey CustomActivator $clsid
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  [Q]::SetCursorPos(400, 900) | Out-Null
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  Start-Sleep -Seconds 4

  # A: reply and send. The probe registers its class while it runs, so COM finds it with no
  # registry entry; it exits after one call.
  Start-Process $probe; Start-Sleep -Milliseconds 800
  toast $test (& $xmlFor 'Ann' 'a')
  Start-Sleep -Seconds 4.5
  shot 'reply-1-row'
  [Q]::Click($cx - (px 57), (px 79))
  Start-Sleep -Milliseconds 600
  shot 'reply-2-open'
  type-brim ('On my way, ten minutes ' + [char]::ConvertFromUtf32(0x1F642))
  Start-Sleep -Milliseconds 400
  shot 'reply-3-typed'
  key-brim 0x0D
  Start-Sleep -Seconds 2.5
  shot 'reply-4-sent'

  # B: open, Esc closes the box and leaves the toast; Like then carries the empty box.
  Start-Process $probe; Start-Sleep -Milliseconds 800
  toast $test (& $xmlFor 'Ben' 'b')
  Start-Sleep -Seconds 4.5
  [Q]::Click($cx - (px 57), (px 79))
  Start-Sleep -Milliseconds 500
  type-brim 'draft'; Start-Sleep -Milliseconds 300; shot 'reply-5-draft'; key-brim 0x1B
  Start-Sleep -Milliseconds 500
  shot 'reply-6-esc'
  [Q]::Click($cx + (px 92), (px 79))
  Start-Sleep -Seconds 2.5
  [Q]::SetCursorPos(400, 900) | Out-Null
} finally {
  Remove-Item $aumKey -Recurse -Force -ErrorAction SilentlyContinue
  Get-Process activator-probe -ErrorAction SilentlyContinue | Stop-Process -Force
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($test) } catch {}
}
'--- probe.log'
if (Test-Path $log) { Get-Content $log } else { '(nothing received)' }
'--- brim.log'
Get-Content "$env:LOCALAPPDATA\Brim\brim.log" -Tail 40 | Select-String 'notification'
