# A test window of our own under the notch: a fake title bar across the top of the screen whose
# WM_NCHITTEST says "caption" everywhere except a red "close button" square, which says HTCLOSE.
# Started by aside-test.ps1; closes itself after -Seconds.
param([int]$Seconds = 30, [int]$Left = 830, [int]$Width = 900, [int]$CloseLeft = 1161, [int]$CloseWidth = 69)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing @'
using System; using System.Drawing; using System.Windows.Forms; using System.Runtime.InteropServices;
public class CaptionBar : Form {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  public int CloseLeft, CloseWidth;
  protected override bool ShowWithoutActivation { get { return true; } }
  protected override void WndProc(ref Message m) {
    if (m.Msg == 0x84) { // WM_NCHITTEST, screen coordinates
      int x = (short)((long)m.LParam & 0xFFFF);
      m.Result = (IntPtr)(x >= CloseLeft && x < CloseLeft + CloseWidth ? 20 : 2); // HTCLOSE : HTCAPTION
      return;
    }
    base.WndProc(ref m);
  }
  protected override void OnPaint(PaintEventArgs e) {
    e.Graphics.FillRectangle(Brushes.Firebrick, CloseLeft - Left, 0, CloseWidth, Height);
    e.Graphics.DrawString("x", new Font("Segoe UI", 16), Brushes.White, CloseLeft - Left + CloseWidth / 2 - 10, 4);
  }
}
'@
[CaptionBar]::SetProcessDPIAware() | Out-Null
$f = New-Object CaptionBar
$f.FormBorderStyle = 'None'; $f.StartPosition = 'Manual'; $f.ShowInTaskbar = $false; $f.TopMost = $true
$f.Bounds = New-Object Drawing.Rectangle $Left, 0, $Width, 48
$f.BackColor = [Drawing.Color]::FromArgb(60, 64, 72)
$f.CloseLeft = $CloseLeft; $f.CloseWidth = $CloseWidth
$t = New-Object Windows.Forms.Timer; $t.Interval = $Seconds * 1000; $t.add_Tick({ $f.Close() }); $t.Start()
[Windows.Forms.Application]::Run($f)
