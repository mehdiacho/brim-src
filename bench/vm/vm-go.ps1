# Runs on the VM's desktop, started by vm-start.ps1. Maps X: to the unpacked files so the live
# scripts' paths work as they do on Mehdi's PC, runs the test through run.ps1, and leaves the
# exit code in done.txt.
param([Parameter(Mandatory)][string]$Script, [string]$WithB64 = '')
$box = 'C:\brim-tests'
$with = if ($WithB64) { [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($WithB64)) } else { '' }
$code = 1

# The VM's desktop is ours alone, so unlike on Mehdi's PC it's fine to tidy it with input: close
# leftover error boxes (a crashed Brim leaves "brim.exe - System Error" up) and shut the Start
# menu, which a fresh sign-in leaves open over the top of the screen.
function Clear-Desktop {
  Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class VmDesk {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
  public static void CloseErrors() {
    EnumWindows((h, l) => {
      var t = new StringBuilder(256); GetWindowTextW(h, t, 256);
      if (IsWindowVisible(h) && t.ToString().EndsWith(" - System Error")) PostMessageW(h, 0x10, IntPtr.Zero, IntPtr.Zero);
      return true; }, IntPtr.Zero);
  }
  public static void Escape() { keybd_event(0x1B, 0, 0, UIntPtr.Zero); keybd_event(0x1B, 0, 2, UIntPtr.Zero); }
  [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] public struct DEVMODE {
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst=32)] public string dmDeviceName;
    public short dmSpecVersion, dmDriverVersion, dmSize, dmDriverExtra; public int dmFields;
    public int dmPositionX, dmPositionY, dmDisplayOrientation, dmDisplayFixedOutput;
    public short dmColor, dmDuplex, dmYResolution, dmTTOption, dmCollate;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst=32)] public string dmFormName;
    public short dmLogPixels; public int dmBitsPerPel, dmPelsWidth, dmPelsHeight, dmDisplayFlags, dmDisplayFrequency;
    public int dmICMMethod, dmICMIntent, dmMediaType, dmDitherType, dmReserved1, dmReserved2, dmPanningWidth, dmPanningHeight;
  }
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern bool EnumDisplaySettingsW(string d, int mode, ref DEVMODE m);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int ChangeDisplaySettingsW(ref DEVMODE m, int flags);
  public static int Resize(int w, int h) {
    var m = new DEVMODE(); m.dmSize = (short)Marshal.SizeOf(m);
    EnumDisplaySettingsW(null, -1, ref m);
    if (m.dmPelsWidth == w && m.dmPelsHeight == h) return 0;
    m.dmPelsWidth = w; m.dmPelsHeight = h; m.dmFields = 0x80000 | 0x100000;   // DM_PELSWIDTH | DM_PELSHEIGHT
    return ChangeDisplaySettingsW(ref m, 0);
  }
}
'@
  # The live tests are written for Mehdi's screen, 2560x1600 at 150%: their pointer moves, the
  # caption window and the screenshot crops use its pixel coordinates. The VM's display offers that
  # size (compose.yaml), and its user is set to 150% once (docs/NAS-TESTING.md).
  $script:display = [VmDesk]::Resize(2560, 1600)
  Start-Sleep -Seconds 2
  [VmDesk]::CloseErrors()
  [VmDesk]::Escape()
  Start-Sleep -Milliseconds 500
}

try {
  subst X: /d 2>$null
  subst X: C:\vmx
  Set-Location X:\Projects\brim
  # A fresh VM has never run Brim, and run.ps1 and the tests expect its folder.
  New-Item -ItemType Directory "$env:LOCALAPPDATA\Brim" -Force | Out-Null
  # Each run starts from the (scrubbed) baseline, as the PC tests assume.
  # Without its version= line: the baseline's older version would make every start show the
  # "Updated to" banner over the notch.
  Get-Content X:\Projects\brim-tests\settings.baseline.txt | Where-Object { $_ -notmatch '^version=' } |
    Set-Content "$env:LOCALAPPDATA\Brim\settings.txt"
  Clear-Desktop
  # Tests that need PowerShell 7 (fake-phone, phone-test) run under the VM's pwsh 7.6.9, installed
  # 2026-10-31; the others under Windows PowerShell, as on the PC.
  $pwsh = 'C:\Program Files\PowerShell\7\pwsh.exe'
  $text = Get-Content "X:\Projects\brim\bench\live\$Script" -Raw
  $needs7 = $text -match 'PSVersion\.Major\s+-lt\s+[67]\b' -or $text -match '(?im)^\s*#requires\s+-version\s+[67]'
  if ($needs7 -and (Test-Path $pwsh)) {
    & { "Display set to 2560x1600 (code $script:display, 0 is fine); running under pwsh 7"
        & $pwsh -NoProfile -ExecutionPolicy Bypass -File X:\Projects\brim\bench\live\run.ps1 $Script $with } *> "$box\out.log"
    $code = if ($LASTEXITCODE) { 1 } else { 0 }
  } else {
    & { "Display set to 2560x1600 (code $script:display, 0 is fine)"; & X:\Projects\brim\bench\live\run.ps1 $Script $with } *> "$box\out.log"
    $code = if ($?) { 0 } else { 1 }
  }
} catch {
  $_ | Out-String | Add-Content "$box\out.log"
} finally {
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
  subst X: /d 2>$null
  "$code" | Set-Content "$box\done.txt"
}
