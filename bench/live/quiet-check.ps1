Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Q {
  [DllImport("shell32.dll")] public static extern int SHQueryUserNotificationState(out int state);
  [DllImport("ntdll.dll")] public static extern int NtQueryWnfStateData(ref ulong name, IntPtr type, IntPtr scope, out uint stamp, byte[] buf, ref uint size);
}
'@
$s = 0; [Q]::SHQueryUserNotificationState([ref]$s) | Out-Null
$name = [uint64]'0x0D83063EA3BF1C75'; $buf = New-Object byte[] 8; $size = [uint32]8; $stamp = [uint32]0
$st = [Q]::NtQueryWnfStateData([ref]$name, [IntPtr]::Zero, [IntPtr]::Zero, [ref]$stamp, $buf, [ref]$size)
"QUNS=$s WNF status=$st size=$size value=$([BitConverter]::ToString($buf, 0, $size))"
