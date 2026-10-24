# How long a toast takes to reach Brim: sends $Count plain toasts from a test app ID a few seconds
# apart, then removes them one by one, logging each send time; compares with brim.log's
# "notifications: N new, M gone" lines. Brim must already be running with BRIM_LOG set.
# Removes the test app ID and its toasts afterwards.
param([int]$Count = 4, [string]$Log = "$env:LOCALAPPDATA\Brim\brim.log")
$ErrorActionPreference = 'Stop'
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$test = 'Test.Latency'
$aumKey = "HKCU:\Software\Classes\AppUserModelId\$test"
function now { [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() / 1000.0 }
$sent = @()
try {
  New-Item $aumKey -Force | Out-Null
  Set-ItemProperty $aumKey DisplayName 'Latency test'
  for ($i = 0; $i -lt $Count; $i++) {
    $d = New-Object Windows.Data.Xml.Dom.XmlDocument
    $d.LoadXml("<toast><visual><binding template=`"ToastGeneric`"><text>Latency $i</text><text>test</text></binding></visual></toast>")
    $t = New-Object Windows.UI.Notifications.ToastNotification $d; $t.Tag = "l$i"; $t.Group = 'test'
    [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($test).Show($t)
    $sent += , @('new', (now))
    Start-Sleep -Milliseconds (2300 + 700 * $i)
  }
  for ($i = 0; $i -lt $Count; $i++) {
    [Windows.UI.Notifications.ToastNotificationManager]::History.Remove("l$i", 'test', $test)
    $sent += , @('gone', (now))
    Start-Sleep -Milliseconds (2300 + 700 * $i)
  }
} finally {
  try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($test) } catch {}
  Remove-Item $aumKey -Recurse -Force -ErrorAction SilentlyContinue
}
$seen = Get-Content $Log -Tail 200 | Where-Object { $_ -match '^([\d.]+) notifications: (\d+) new, (\d+) gone' } | ForEach-Object {
  $null = $_ -match '^([\d.]+) notifications: (\d+) new, (\d+) gone'; [pscustomobject]@{ t = [double]$Matches[1]; new = [int]$Matches[2]; gone = [int]$Matches[3] } }
foreach ($s in $sent) {
  $hit = $seen | Where-Object { $_.t -ge $s[1] -and (($s[0] -eq 'new' -and $_.new -gt 0) -or ($s[0] -eq 'gone' -and $_.gone -gt 0)) } | Select-Object -First 1
  if ($hit) { '{0,-5} {1,6:N0} ms' -f $s[0], (($hit.t - $s[1]) * 1000) } else { '{0,-5} not seen' -f $s[0] }
}
