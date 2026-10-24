# Sends a 1-px relative mouse move with SendInput, which counts as user input (GetLastInputInfo).
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class Nudge {
  [StructLayout(LayoutKind.Sequential)] public struct MOUSEINPUT { public int dx, dy; public uint data, flags, time; public IntPtr extra; }
  [StructLayout(LayoutKind.Sequential)] public struct INPUT { public uint type; public MOUSEINPUT mi; }
  [DllImport("user32.dll")] public static extern uint SendInput(uint n, INPUT[] i, int size);
  public static uint Go2() { var a = new INPUT[2]; a[0].type = 0; a[0].mi.dx = 1; a[0].mi.flags = 1; a[1].type = 0; a[1].mi.dx = -1; a[1].mi.flags = 1; return SendInput(2, a, Marshal.SizeOf(typeof(INPUT))); }
}
"@
"sent " + [Nudge]::Go2()
