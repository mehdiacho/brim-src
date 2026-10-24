# Read-only watcher while Mehdi turns Do Not Disturb on and off himself. Logs every change in:
# SHQueryUserNotificationState, the quiet-hours WNF state, and the Do Not Disturb CloudStore values.
# When DND is seen going on (any of these moves from where it started), sends one test toast and
# screenshots; again when it goes back. Ends after both, or after 4 minutes. Removes the test app ID.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class D {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("shell32.dll")] public static extern int SHQueryUserNotificationState(out int state);
  [DllImport("ntdll.dll")] public static extern int NtQueryWnfStateData(ref ulong name, IntPtr type, IntPtr scope, out uint stamp, byte[] buf, ref uint size);
  public static string Wnf(ulong name) {
    var buf = new byte[64]; uint size = 64; uint stamp;
    int st = NtQueryWnfStateData(ref name, IntPtr.Zero, IntPtr.Zero, out stamp, buf, ref size);
    if (st != 0) return "err " + st.ToString("X");
    return BitConverter.ToString(buf, 0, (int)size);
  }
}
'@
[D]::SetProcessDPIAware() | Out-Null
$sw = [D]::GetSystemMetrics(0); $sh = [D]::GetSystemMetrics(1)
$log = Join-Path $PSScriptRoot 'dnd-watch.log'
function say($m) { $l = "{0:HH:mm:ss.f} {1}" -f (Get-Date), $m; Add-Content $log $l; $l }
function shot($name) {
  $b = New-Object Drawing.Bitmap $sw, $sh; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0, 0, 0, 0, $b.Size); $g.Dispose()
  $s = New-Object Drawing.Bitmap ([int]($sw / 2)), ([int]($sh / 2)); $g = [Drawing.Graphics]::FromImage($s); $g.DrawImage($b, 0, 0, $s.Width, $s.Height); $g.Dispose()
  $s.Save((Join-Path $PSScriptRoot "dnd-$name.png")); $b.Dispose(); $s.Dispose()
}
$cs = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current'
function cloud {
  $out = @{}
  Get-ChildItem $cs | Where-Object { $_.PSChildName -match 'donotdisturb' } | ForEach-Object {
    Get-ChildItem $_.PSPath -Recurse -ErrorAction SilentlyContinue | ForEach-Object {
      $d = (Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue).Data
      if ($d) { $out[$_.Name.Substring($_.Name.IndexOf('Current\') + 8)] = [BitConverter]::ToString([byte[]]$d) }
    }
  }
  $out
}
function quns { $s = 0; [D]::SHQueryUserNotificationState([ref]$s) | Out-Null; $s }
$WNF_QUIET = [uint64]'0x0D83063EA3BF1C75'
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$test = 'Brim.DndTest'
$aumKey = "HKCU:\Software\Classes\AppUserModelId\$test"
function toast($text) {
  $d = New-Object Windows.Data.Xml.Dom.XmlDocument
  $d.LoadXml("<toast><visual><binding template=`"ToastGeneric`"><text>$text</text><text>Do Not Disturb check</text></binding></visual></toast>")
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($test).Show((New-Object Windows.UI.Notifications.ToastNotification $d))
}
Remove-Item $log -ErrorAction SilentlyContinue
try {
  New-Item $aumKey -Force | Out-Null
  Set-ItemProperty $aumKey DisplayName 'DND test'
  $q0 = quns; $w0 = [D]::Wnf($WNF_QUIET); $c0 = cloud
  say "start: QUNS=$q0 WNF=$w0 cloud values=$($c0.Count)"
  $q = $q0; $w = $w0; $c = $c0; $phase = 'off'
  $end = (Get-Date).AddMinutes(4)
  while ((Get-Date) -lt $end -and $phase -ne 'done') {
    Start-Sleep -Milliseconds 500
    $nq = quns; $nw = [D]::Wnf($WNF_QUIET); $nc = cloud
    if ($nq -ne $q) { say "QUNS $q -> $nq" }
    if ($nw -ne $w) { say "WNF $w -> $nw" }
    foreach ($k in ($nc.Keys + $c.Keys | Sort-Object -Unique)) { if ($nc[$k] -ne $c[$k]) { say "cloud $k changed:`n  was $($c[$k])`n  now $($nc[$k])" } }
    $q = $nq; $w = $nw; $c = $nc
    $moved = ($nq -ne $q0) -or ($nw -ne $w0)
    if ($phase -eq 'off' -and $moved) {
      Start-Sleep -Seconds 1; say 'DND seen on: sending toast'; toast 'While DND is on'
      Start-Sleep -Seconds 4; shot 'on'; say 'screenshot dnd-on.png'; $phase = 'on'
    } elseif ($phase -eq 'on' -and -not $moved) {
      Start-Sleep -Seconds 1; say 'DND seen off: sending toast'; toast 'After DND is off'
      Start-Sleep -Seconds 4; shot 'off'; say 'screenshot dnd-off.png'; $phase = 'done'
    }
  }
  say "end: phase=$phase QUNS=$(quns)"
  Start-Sleep -Seconds 1
  Get-Content "$env:LOCALAPPDATA\Brim\brim.log" -Tail 15 | Select-String 'notification' | ForEach-Object { say "brim.log: $_" }
} finally {
  Start-Sleep -Seconds 2
  Remove-Item $aumKey -Recurse -Force -ErrorAction SilentlyContinue
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($test) } catch {}
}
