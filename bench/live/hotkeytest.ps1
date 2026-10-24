Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class K {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint f, UIntPtr e);
}
"@
[K]::SetProcessDPIAware() | Out-Null
function chord {
  foreach ($k in 0x11, 0x12, 0x42) { [K]::keybd_event($k, 0, 0, [UIntPtr]::Zero) }
  foreach ($k in 0x42, 0x12, 0x11) { [K]::keybd_event($k, 0, 2, [UIntPtr]::Zero) }
}
function shot($name) {
  $b = New-Object Drawing.Bitmap 500, 60; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen(1030, 0, 0, 0, $b.Size); $b.Save("$PSScriptRoot\$name.png"); $g.Dispose()
}
$p = Get-Process brim
"brim windows: " + ($p | ForEach-Object MainWindowHandle)
shot 'hk-0'
chord; Start-Sleep -Milliseconds 500; shot 'hk-1'
chord; Start-Sleep -Milliseconds 700; shot 'hk-2'
