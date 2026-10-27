# The roadmap §2 gaps, with a test app ID only. A Start menu shortcut gives `Brim.LnkTest` its app ID
# and a toast activator (the probe), with no registry entry, as plain Win32 apps do. Then:
# - its rows on the notifications page carry the shortcut's icon;
# - clicking one goes through the shortcut's activator and takes it out of the notification centre;
# - the list is kept across a restart, encrypted (history.bin doesn't hold the text);
# - a reply opened from the page, with an emoji from the row under the box, reaches the activator,
#   and the emoji is counted in emoji.txt.
# Backs up settings.txt, history.bin and emoji.txt and puts them back; removes everything it made.
param([string]$Exe = 'X:\Projects\brim\target\release\brim.exe')
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Text; using System.Runtime.InteropServices;
public static class G {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern uint GetDpiForSystem();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
}
[StructLayout(LayoutKind.Sequential)] public struct PKEY { public Guid fmtid; public uint pid; }
[StructLayout(LayoutKind.Explicit, Size = 16)] public struct PV { [FieldOffset(0)] public ushort vt; [FieldOffset(8)] public IntPtr p; }
[ComImport, Guid("000214F9-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IShellLinkW {
  void GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder f, int c, IntPtr fd, uint fl);
  void GetIDList(out IntPtr p); void SetIDList(IntPtr p);
  void GetDescription([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder n, int c);
  void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string n);
  void GetWorkingDirectory([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder d, int c);
  void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string d);
  void GetArguments([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder a, int c);
  void SetArguments([MarshalAs(UnmanagedType.LPWStr)] string a);
  void GetHotkey(out short h); void SetHotkey(short h);
  void GetShowCmd(out int s); void SetShowCmd(int s);
  void GetIconLocation([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder p, int c, out int i);
  void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string p, int i);
  void SetRelativePath([MarshalAs(UnmanagedType.LPWStr)] string p, uint r);
  void Resolve(IntPtr h, uint f);
  void SetPath([MarshalAs(UnmanagedType.LPWStr)] string f);
}
[ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IPropertyStore {
  void GetCount(out uint c); void GetAt(uint i, out PKEY k); void GetValue(ref PKEY k, out PV v);
  void SetValue(ref PKEY k, ref PV v); void Commit();
}
[ComImport, Guid("0000010b-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IPersistFile {
  void GetClassID(out Guid g); [PreserveSig] int IsDirty(); void Load([MarshalAs(UnmanagedType.LPWStr)] string f, uint m);
  void Save([MarshalAs(UnmanagedType.LPWStr)] string f, bool r); void SaveCompleted([MarshalAs(UnmanagedType.LPWStr)] string f); void GetCurFile(out IntPtr f);
}
[ComImport, Guid("00021401-0000-0000-C000-000000000046")] class ShellLink {}
public static class Lnk {
  static readonly Guid AppUserModel = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3");
  // A shortcut to `target` with this app ID and toast activator, as an installer would make.
  public static void Make(string path, string target, string aumid, Guid activator) {
    var link = (IShellLinkW)new ShellLink();
    link.SetPath(target);
    var store = (IPropertyStore)link;
    var id = new PKEY { fmtid = AppUserModel, pid = 5 };
    var v = new PV { vt = 31, p = Marshal.StringToCoTaskMemUni(aumid) };
    store.SetValue(ref id, ref v);
    var act = new PKEY { fmtid = AppUserModel, pid = 26 };
    var g = Marshal.AllocCoTaskMem(16); Marshal.StructureToPtr(activator, g, false);
    var c = new PV { vt = 72, p = g };
    store.SetValue(ref act, ref c);
    store.Commit();
    ((IPersistFile)link).Save(path, true);
    Marshal.FreeCoTaskMem(v.p); Marshal.FreeCoTaskMem(g);
  }
}
'@
[G]::SetProcessDPIAware() | Out-Null
$scale = [G]::GetDpiForSystem() / 96.0
function brim { $h = [G]::FindWindowW('BrimWindow', [NullString]::Value); if ($h -eq [IntPtr]::Zero) { throw 'no Brim window' }; $h }
function wrect { $r = New-Object G+RECT; [G]::GetWindowRect((brim), [ref]$r) | Out-Null; $r }
function shot($name) {
  $r = wrect; $w = $r.R - $r.L; $h = [int](200 * $scale)
  $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($r.L, $r.T, 0, 0, $b.Size); $g.Dispose()
  $b.Save((Join-Path $PSScriptRoot "gaps-$name.png")); $b.Dispose()
}
# Client point in DIPs -> lParam; messages go to Brim's window only.
function lpar($x, $y) { [IntPtr](([int]($y * $scale) -shl 16) -bor ([int]($x * $scale) -band 0xFFFF)) }
function point($x, $y) {
  $r = wrect; [G]::SetCursorPos($r.L + [int]($x * $scale), $r.T + [int]($y * $scale)) | Out-Null
  [G]::PostMessageW((brim), 0x0200, [IntPtr]0, (lpar $x $y)) | Out-Null
}
function click($x, $y) {
  point $x $y; Start-Sleep -Milliseconds 150
  [G]::PostMessageW((brim), 0x0201, [IntPtr]1, (lpar $x $y)) | Out-Null
  [G]::PostMessageW((brim), 0x0202, [IntPtr]0, (lpar $x $y)) | Out-Null
}
function type-brim([string]$text) { $h = brim; foreach ($c in $text.ToCharArray()) { [G]::PostMessageW($h, 0x0102, [IntPtr][int]$c, [IntPtr]1) | Out-Null; Start-Sleep -Milliseconds 15 } }
function key-brim([int]$vk) { [G]::PostMessageW((brim), 0x0100, [IntPtr]$vk, [IntPtr]1) | Out-Null }
function open-panel { $cx = cx; point $cx 12; Start-Sleep -Milliseconds 400; point $cx 14; Start-Sleep -Seconds 1.5 }
function cx { $r = wrect; ($r.R - $r.L) / $scale / 2 }
function check($ok, $what) { if ($ok) { "PASS $what" } else { "FAIL $what" } }

[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$test = 'Brim.LnkTest'
$clsid = [Guid]'6d1f3c2a-8b4e-4f7a-9c3d-2e5b7a9f1c40'
$probe = "$PSScriptRoot\activator-probe\target\release\activator-probe.exe"
$log = "$PSScriptRoot\activator-probe\target\release\probe.log"
if (-not (Test-Path $probe)) { throw 'build bench\live\activator-probe first (cargo build --release in it)' }
$lnk = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Shortcut Test.lnk"   # not "Brim ...": Brim skips its own
$data = "$env:LOCALAPPDATA\Brim"
$settings = "$data\settings.txt"
$kept = @('history.bin', 'emoji.txt')
$backup = Join-Path $PSScriptRoot 'gaps-backup'
function toast($xml, $tag) {
  $d = New-Object Windows.Data.Xml.Dom.XmlDocument; $d.LoadXml($xml)
  $t = New-Object Windows.UI.Notifications.ToastNotification $d; $t.Tag = $tag; $t.Group = 'gaps'
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($test).Show($t)
}
function in-centre($tag) { @([Windows.UI.Notifications.ToastNotificationManager]::History.GetHistory($test) | Where-Object { $_.Tag -eq $tag }).Count -gt 0 }
# Notifications Brim took in since log line `from`. Rows are clicked by place, so anything but the
# test's own would put a real notification under the click.
function took($from) {
  $n = 0
  foreach ($m in (Get-Content "$data\brim.log" | Select-Object -Skip $from | Select-String 'notifications: (\d+) new')) { $n += [int]$m.Matches[0].Groups[1].Value }
  $n
}
function probe { Start-Process $probe; Start-Sleep -Milliseconds 800 }

$cursor = New-Object G+POINT; [G]::GetCursorPos([ref]$cursor) | Out-Null
New-Item $backup -ItemType Directory -Force | Out-Null
Copy-Item $settings "$backup\settings.txt" -Force
foreach ($f in $kept) { Remove-Item "$backup\$f" -ErrorAction SilentlyContinue; if (Test-Path "$data\$f") { Copy-Item "$data\$f" "$backup\$f" } }
try {
  Remove-Item $log -ErrorAction SilentlyContinue
  [Lnk]::Make($lnk, "$env:windir\System32\notepad.exe", $test, $clsid)
  Start-Sleep -Seconds 2
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  foreach ($f in $kept) { Remove-Item "$data\$f" -ErrorAction SilentlyContinue }
  $keep = (Get-Content "$backup\settings.txt") | Where-Object { $_ -notmatch '^(page|toast_style|notch_edge|notch_x|open_on|keep_history)=' }
  $keep + 'page=5' + 'toast_style=bell' + 'notch_edge=top' + 'notch_x=0' + 'open_on=hover' + 'keep_history=1' | Set-Content $settings

  $logStart = if (Test-Path "$data\brim.log") { @(Get-Content "$data\brim.log").Count } else { 0 }
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  Start-Sleep -Seconds 4
  toast '<toast launch="open-a"><visual><binding template="ToastGeneric"><text>Open me</text><text>Through the shortcut activator</text></binding></visual></toast>' 'a'
  Start-Sleep -Milliseconds 600
  toast @'
<toast launch="open-b"><visual><binding template="ToastGeneric"><text>Ann</text><text>Are you coming tonight?</text></binding></visual>
<actions><input id="tb" type="text" placeHolderContent="Message Ann"/>
<action content="Send" arguments="reply-b" hint-inputId="tb" activationType="background"/></actions></toast>
'@ 'b'
  Start-Sleep -Milliseconds 600
  toast '<toast launch="open-c"><visual><binding template="ToastGeneric"><text>Kept across restarts</text><text>Still listed after Brim starts again</text></binding></visual></toast>' 'c'
  Start-Sleep -Seconds 5

  # Never click unless all three are there: otherwise the rows are someone's real notifications.
  foreach ($t in 'a', 'b', 'c') { if (-not (in-centre $t)) { throw "toast $t never reached the notification centre; stopping before any click" } }
  if ((took $logStart) -ne 3) { throw "Brim took in $(took $logStart) notifications, not just the 3 test ones; stopping before any click" }
  # Newest first: c, b, a. The icon is the shortcut's (Notepad's).
  open-panel; shot '1-page'
  $cx = cx
  probe
  $rowA = 38 + 21 * 2 + 10.5
  point ($cx - 40) $rowA; Start-Sleep -Milliseconds 300
  click ($cx - 40) $rowA; Start-Sleep -Seconds 3
  $p = if (Test-Path $log) { Get-Content $log -Raw } else { '' }
  check ($p -match 'args=open-a') 'a click reaches the shortcut activator'
  check (-not (in-centre 'a')) 'a acted on, gone from the notification centre'
  check (in-centre 'b') 'b still in the notification centre'

  # Restart with c gone from the centre: the kept list still has it.
  Start-Sleep -Seconds 1.5
  $bin = "$data\history.bin"
  check (Test-Path $bin) 'history.bin written'
  if (Test-Path $bin) {
    $bytes = [IO.File]::ReadAllBytes($bin)
    $text = [Text.Encoding]::UTF8.GetString($bytes) + [Text.Encoding]::Unicode.GetString($bytes)
    check (-not ($text -match 'Kept across|Are you coming|LnkTest')) 'history.bin holds no readable text'
  }
  $late = (took $logStart) -ne 3
  Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 400
  if ($late) { throw 'a real notification arrived during the test (it would top the list after the restart); stopping' }
  [Windows.UI.Notifications.ToastNotificationManager]::History.Remove('c', 'gaps', $test)
  $logStart = @(Get-Content "$data\brim.log").Count
  $env:BRIM_LOG = '1'; Start-Process $Exe; Remove-Item Env:BRIM_LOG
  # Brim can be slow to start while the PC is busy.
  for ($i = 0; $i -lt 40 -and [G]::FindWindowW('BrimWindow', [NullString]::Value) -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 500 }
  Start-Sleep -Seconds 4
  open-panel; shot '2-after-restart'

  # Reply to b (second row) from the page, with an emoji.
  if ((took $logStart) -ne 0) { throw 'a notification arrived after the restart; stopping before the reply click' }
  $rowB = 38 + 21 + 10.5
  point ($cx - 40) $rowB; Start-Sleep -Milliseconds 400; shot '3-row-hover'
  click ($cx + 181) $rowB; Start-Sleep -Milliseconds 900; shot '4-reply-open'
  click ($cx + 75) 79; Start-Sleep -Milliseconds 700; shot '5-emoji-row'
  click ($cx - 117) 110; Start-Sleep -Milliseconds 300
  type-brim ' see you'; Start-Sleep -Milliseconds 400; shot '6-typed'
  Remove-Item $log -ErrorAction SilentlyContinue
  probe
  key-brim 0x0D; Start-Sleep -Seconds 3
  $p = if (Test-Path $log) { [IO.File]::ReadAllText($log, [Text.Encoding]::UTF8) } else { '' }
  check ($p -match 'args=reply-b') 'reply from the page reaches the activator'
  check ($p.Contains("input tb=$([char]::ConvertFromUtf32(0x1F602)) see you")) 'reply carries the emoji and the text'
  check (-not (in-centre 'b')) 'b replied, gone from the notification centre'
  $em = if (Test-Path "$data\emoji.txt") { [IO.File]::ReadAllText("$data\emoji.txt", [Text.Encoding]::UTF8) } else { '' }
  check ($em.StartsWith("$([char]::ConvertFromUtf32(0x1F602)) 1")) 'emoji.txt counts the pick'
  [G]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
} finally {
  [G]::SetCursorPos($cursor.X, $cursor.Y) | Out-Null
  Get-Process brim, activator-probe -ErrorAction SilentlyContinue | Stop-Process -Force
  Copy-Item "$backup\settings.txt" $settings -Force
  foreach ($f in $kept) { Remove-Item "$data\$f" -ErrorAction SilentlyContinue; if (Test-Path "$backup\$f") { Copy-Item "$backup\$f" "$data\$f" } }
  Remove-Item $backup -Recurse -Force -ErrorAction SilentlyContinue
  Remove-Item $lnk -ErrorAction SilentlyContinue
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($test) } catch {}
}
'--- brim.log'
Get-Content "$data\brim.log" -Tail 40 | Select-String 'notification|activat|history'
