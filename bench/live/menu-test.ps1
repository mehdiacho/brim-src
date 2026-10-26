param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe', [string]$Out = "$PSScriptRoot\menu.png", [int]$Event = 0x205, [switch]$Feedback, [switch]$Keep)
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class W {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string t);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
}
'@
[W]::SetProcessDPIAware() | Out-Null
$sw = [W]::GetSystemMetrics(0); $sh = [W]::GetSystemMetrics(1)
if (-not (Get-Process brim -ErrorAction SilentlyContinue)) { Start-Process $Exe; Start-Sleep 3 }
$h = [W]::FindWindowW('BrimWindow', [NullString]::Value)
if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }
[W]::SetCursorPos($sw - 300, $sh - 20) | Out-Null
[W]::PostMessageW($h, 0x8014, [IntPtr]0, [IntPtr]$Event) | Out-Null
Start-Sleep -Milliseconds 900
if ($Feedback) {
  # The menu is open; Feedback is chosen through its own window below.
}
$bmp = New-Object System.Drawing.Bitmap $sw, $sh
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen(0, 0, 0, 0, $bmp.Size)
$bmp.Save($Out)
"saved $Out ($sw x $sh)"
