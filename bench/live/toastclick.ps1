# Raise a local toast, wait for Brim to mirror it, click it, and check it went away.
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class T {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
}
"@
[T]::SetProcessDPIAware() | Out-Null
function shot($name) {
  $b = New-Object Drawing.Bitmap 800, 140; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen(880, 0, 0, 0, $b.Size); $b.Save("$PSScriptRoot\$name.png"); $g.Dispose()
}
[T]::SetCursorPos(400, 900) | Out-Null
powershell.exe -NoProfile -Command {
    [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
    $xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02)
    $t = $xml.GetElementsByTagName('text')
    $t.Item(0).AppendChild($xml.CreateTextNode('Brim test')) | Out-Null
    $t.Item(1).AppendChild($xml.CreateTextNode('Click me to put me away')) | Out-Null
    $id = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe'
    [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($id).Show([Windows.UI.Notifications.ToastNotification]::new($xml))
}
# Brim polls notifications every 3 s.
for ($i = 0; $i -lt 16; $i++) { Start-Sleep -Milliseconds 250; shot 'tc-wait' }
shot 'tc-before'
[T]::SetCursorPos(1280, 40) | Out-Null; Start-Sleep -Milliseconds 150
[T]::mouse_event(2,0,0,0,[IntPtr]::Zero); [T]::mouse_event(4,0,0,0,[IntPtr]::Zero)
Start-Sleep -Milliseconds 600
shot 'tc-after'
[T]::SetCursorPos(400, 900) | Out-Null
