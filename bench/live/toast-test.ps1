# Smoke test: start the clone, raise one local toast, grab the top of the screen, stop the clone.
param([string] $Shot = "$PSScriptRoot\notch-toast.png")
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$env:NOTCH_LOG = '1'
$log = "$env:LOCALAPPDATA\Notch\notch.log"
Remove-Item $log -ErrorAction SilentlyContinue
$p = Start-Process X:\Projects\windows-notch\target\release\notch.exe -PassThru
Start-Sleep 5

# Windows PowerShell 5 can raise a toast under its own AppUserModelID.
powershell.exe -NoProfile -Command {
    [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
    $xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02)
    $t = $xml.GetElementsByTagName('text')
    $t.Item(0).AppendChild($xml.CreateTextNode('Notch test')) | Out-Null
    $t.Item(1).AppendChild($xml.CreateTextNode('Mirrored from Action Center')) | Out-Null
    $id = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe'
    [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($id).Show([Windows.UI.Notifications.ToastNotification]::new($xml))
}
Start-Sleep 4

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$w = 1200; $h = 220
$bmp = New-Object System.Drawing.Bitmap $w, $h
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($b.X + ($b.Width - $w) / 2, $b.Y, 0, 0, $bmp.Size)
$bmp.Save($Shot)
Start-Sleep 2
Stop-Process $p -Force
Get-Content $log
