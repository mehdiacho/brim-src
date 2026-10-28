# A plain window with a big button under the notch for a few seconds (something clickable beneath),
# in `-Color` (r,g,b).
param([int]$Seconds = 14, [string]$Color = '40,120,200')
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System.Runtime.InteropServices;
public static class Dpi { [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); }
'@
[Dpi]::SetProcessDPIAware() | Out-Null
$f = New-Object Windows.Forms.Form
$f.FormBorderStyle = 'None'; $f.StartPosition = 'Manual'; $f.ShowInTaskbar = $false; $f.TopMost = $true
$f.Bounds = New-Object Drawing.Rectangle 1080, 0, 400, 120
$rgb = [int[]]($Color -split ','); $f.BackColor = [Drawing.Color]::FromArgb($rgb[0], $rgb[1], $rgb[2])
$b = New-Object Windows.Forms.Button; $b.Text = 'A button under the notch'; $b.Dock = 'Fill'
$b.Font = New-Object Drawing.Font 'Segoe UI', 14; $b.ForeColor = [Drawing.Color]::White
$f.Controls.Add($b)
$t = New-Object Windows.Forms.Timer; $t.Interval = $Seconds * 1000; $t.add_Tick({ $f.Close() }); $t.Start()
[Windows.Forms.Application]::Run($f)
