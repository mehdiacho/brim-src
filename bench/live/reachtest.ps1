# 1. A test window with a button under the notch: a quick click must reach the button.
# 2. Resting the pointer on the notch must open it.
# 3. Ctrl+Alt+B must hide and show Brim.
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class R {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint f, IntPtr e);
  [DllImport("user32.dll")] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
}
"@
[R]::SetProcessDPIAware() | Out-Null
$out = $PSScriptRoot
function shot($name) {
  $b = New-Object Drawing.Bitmap 1100, 320; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen(730, 0, 0, 0, $b.Size); $b.Save("$out\$name.png"); $g.Dispose()
}

# Start away from the notch.
[R]::SetCursorPos(400, 900) | Out-Null; Start-Sleep -Milliseconds 800
shot 'r-idle'

$form = New-Object Windows.Forms.Form
$form.FormBorderStyle = 'None'; $form.TopMost = $false; $form.StartPosition = 'Manual'
$form.Location = New-Object Drawing.Point 1080, 0; $form.Size = New-Object Drawing.Size 400, 120
$form.BackColor = [Drawing.Color]::DarkSlateGray
$btn = New-Object Windows.Forms.Button; $btn.Dock = 'Fill'; $btn.Text = 'under the notch'
$script:clicks = 0; $btn.Add_Click({ $script:clicks++ })
$form.Controls.Add($btn); $form.Show(); $form.Activate()
for ($i = 0; $i -lt 20; $i++) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 25 }

# Quick click on the notch centre (top, inside the idle pill).
[R]::SetCursorPos(1280, 6) | Out-Null
Start-Sleep -Milliseconds 60
[R]::mouse_event(2,0,0,0,[IntPtr]::Zero); [R]::mouse_event(4,0,0,0,[IntPtr]::Zero)
for ($i = 0; $i -lt 12; $i++) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 25 }
"quick click reached the button: $($script:clicks) click(s)"
Start-Sleep -Milliseconds 200
shot 'r-afterclick'
$form.Close()

# Rest on the notch: it should open after the delay.
[R]::SetCursorPos(400, 900) | Out-Null; Start-Sleep -Milliseconds 900
[R]::SetCursorPos(1280, 6) | Out-Null; Start-Sleep -Milliseconds 120
shot 'r-rest-120ms'
Start-Sleep -Milliseconds 700
shot 'r-rest-820ms'

# Shortcut.
[R]::SetCursorPos(400, 900) | Out-Null; Start-Sleep -Milliseconds 900
$h = [R]::FindWindow('BrimWindow', $null)
function chord { [R]::keybd_event(0x11,0,0,[IntPtr]::Zero); [R]::keybd_event(0x12,0,0,[IntPtr]::Zero); [R]::keybd_event(0x42,0,0,[IntPtr]::Zero)
  [R]::keybd_event(0x42,0,2,[IntPtr]::Zero); [R]::keybd_event(0x12,0,2,[IntPtr]::Zero); [R]::keybd_event(0x11,0,2,[IntPtr]::Zero) }
"visible before: $([R]::IsWindowVisible($h))"
chord; Start-Sleep -Milliseconds 300
"after Ctrl+Alt+B: $([R]::IsWindowVisible($h))"
chord; Start-Sleep -Milliseconds 300
"after again: $([R]::IsWindowVisible($h))"
