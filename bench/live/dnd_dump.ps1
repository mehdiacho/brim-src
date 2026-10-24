# Read-only: dump every value under the CloudStore Do Not Disturb keys as hex.
$base = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current'
Get-ChildItem $base | Where-Object { $_.PSChildName -match 'donotdisturb' } | ForEach-Object {
    Get-ChildItem $_.PSPath -Recurse | ForEach-Object {
        $key = $_
        foreach ($name in $key.Property) {
            $val = $key.GetValue($name)
            "== $($key.Name)"
            if ($val -is [byte[]]) {
                "   $name ($($val.Length) bytes): " + (($val | ForEach-Object { $_.ToString('x2') }) -join ' ')
            } else {
                "   $name : $val"
            }
        }
    }
}
