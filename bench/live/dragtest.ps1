# Starts a real OLE file drag from a small form, steers it onto the notch with SendInput, grabs
# frames, then drops (or cancels with -Cancel).
param([string]$File, [string]$Name = 'drag', [switch]$Cancel)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class In {
  [StructLayout(LayoutKind.Sequential)] public struct MI { public int dx, dy; public uint data, flags, time; public IntPtr extra; }
  [StructLayout(LayoutKind.Sequential)] public struct INPUT { public uint type; public MI mi; }
  [DllImport("user32.dll")] static extern uint SendInput(uint n, INPUT[] i, int size);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  public static void Btn(bool down) { var a = new INPUT[1]; a[0].mi.flags = down ? 2u : 4u; SendInput(1, a, Marshal.SizeOf(typeof(INPUT))); }
  public static void Move(int x, int y) { var a = new INPUT[1]; a[0].mi.dx = x * 65535 / 2559; a[0].mi.dy = y * 65535 / 1599; a[0].mi.flags = 0x8001; SendInput(1, a, Marshal.SizeOf(typeof(INPUT))); }
}
"@
[In]::SetProcessDPIAware() | Out-Null
$form = New-Object Windows.Forms.Form
$form.StartPosition = 'Manual'; $form.Location = New-Object Drawing.Point(800, 500); $form.Size = New-Object Drawing.Size(200, 120); $form.TopMost = $true
$out = Split-Path -Parent $MyInvocation.MyCommand.Path
$job = {
  param($form, $out, $Name, $Cancel)
  Start-Sleep -Milliseconds 400
  [In]::SetCursorPos(900, 560); [In]::Btn($true)
  Start-Sleep -Milliseconds 100
  for ($i = 1; $i -le 20; $i++) { [In]::Move(900 + $i * 2, 560 - $i * 2); Start-Sleep -Milliseconds 15 }
  $path = @((1100, 400), (1200, 200), (1250, 60), (1280, 30), (1300, 25), (1340, 25), (1400, 30), (1450, 35))
  foreach ($p in $path) { [In]::Move($p[0], $p[1]); Start-Sleep -Milliseconds 120 }
  Start-Sleep -Milliseconds 500
  $shots = @(@(1450, 35), @(1100, 40), @(1300, 40))
  $k = 0
  foreach ($s in $shots) {
    for ($j = 0; $j -lt 6; $j++) { [In]::Move($s[0] + $j, $s[1]); Start-Sleep -Milliseconds 60 }
    Start-Sleep -Milliseconds 300
    $b = New-Object Drawing.Bitmap 1100, 300; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(730, 0, 0, 0, $b.Size); $g.Dispose()
    $b.Save("$out\$Name-$k.png"); $k++
  }
  if ($Cancel) { [Windows.Forms.SendKeys]::SendWait('{ESC}'); [In]::Btn($false) }
  else {
    [In]::Btn($false)
    foreach ($ms in 60, 250, 500, 900) {
      Start-Sleep -Milliseconds ($ms - 0)
      $b = New-Object Drawing.Bitmap 1100, 300; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(730, 0, 0, 0, $b.Size); $g.Dispose()
      $b.Save("$out\$Name-drop$ms.png")
    }
  }
}
$rs = [runspacefactory]::CreateRunspace(); $rs.Open()
$ps = [powershell]::Create(); $ps.Runspace = $rs
$null = $ps.AddScript($job).AddArgument($form).AddArgument($out).AddArgument($Name).AddArgument([bool]$Cancel)
$form.Add_Shown({
  $script:h = $ps.BeginInvoke()
  $t = New-Object Windows.Forms.Timer; $t.Interval = 450
  $t.Add_Tick({
    $this.Stop()
    $data = New-Object Windows.Forms.DataObject
    $files = New-Object Collections.Specialized.StringCollection; $null = $files.Add($File)
    $data.SetFileDropList($files)
    $r = $form.DoDragDrop($data, [Windows.Forms.DragDropEffects]::Copy)
    "drag result $r" | Out-Host
    while (-not $script:h.IsCompleted) { Start-Sleep -Milliseconds 50 }
    $form.Close()
  })
  $t.Start()
})
[Windows.Forms.Application]::Run($form)
if ($ps.Streams.Error.Count) { $ps.Streams.Error | Out-Host }
