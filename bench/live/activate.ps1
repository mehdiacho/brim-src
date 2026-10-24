# Call an app's toast activator the way Windows does when a toast is clicked.
param(
  [string]$Clsid = 'bebd6a5e-1b14-4a57-a195-c772d28b6d15',
  [string]$Aumid = '5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App',
  [string]$Arguments = 'action=LaunchApp&tag=mayHaveNewMessagesNotification'
)
Add-Type @'
using System; using System.Runtime.InteropServices;
[StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
public struct NOTIFICATION_USER_INPUT_DATA { public string Key; public string Value; }
[ComImport, Guid("53E31837-6600-4A81-9395-75CFFE746F94"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface INotificationActivationCallback {
  void Activate([MarshalAs(UnmanagedType.LPWStr)] string appUserModelId, [MarshalAs(UnmanagedType.LPWStr)] string invokedArgs,
                [MarshalAs(UnmanagedType.LPArray, SizeParamIndex = 3)] NOTIFICATION_USER_INPUT_DATA[] data, uint count);
}
public static class Act {
  [DllImport("ole32.dll")] static extern int CoCreateInstance(ref Guid clsid, IntPtr outer, uint ctx, ref Guid iid, [MarshalAs(UnmanagedType.Interface)] out object o);
  [DllImport("ole32.dll")] static extern int CoAllowSetForegroundWindow([MarshalAs(UnmanagedType.IUnknown)] object o, IntPtr r);
  public static string Run(string clsid, string aumid, string args) {
    Guid c = new Guid(clsid), i = new Guid("53E31837-6600-4A81-9395-75CFFE746F94"); object o;
    var sw = System.Diagnostics.Stopwatch.StartNew();
    int hr = CoCreateInstance(ref c, IntPtr.Zero, 4 /* CLSCTX_LOCAL_SERVER */, ref i, out o);
    if (hr != 0) return "CoCreateInstance 0x" + hr.ToString("X8");
    CoAllowSetForegroundWindow(o, IntPtr.Zero);
    ((INotificationActivationCallback)o).Activate(aumid, args, new NOTIFICATION_USER_INPUT_DATA[0], 0);
    return "activated in " + sw.ElapsedMilliseconds + " ms";
  }
}
'@
[Act]::Run($Clsid, $Aumid, $Arguments)
