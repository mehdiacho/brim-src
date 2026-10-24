# Grid of look-*.png: one row per look, columns rest / open / osd, cropped to the notch area.
param([string]$Pattern = 'look-*', [string]$Out = 'looks-sheet.png', [int]$CropW = 700, [int]$CropH = 200)
Add-Type -AssemblyName System.Drawing
$files = Get-ChildItem "$PSScriptRoot\$Pattern-rest.png" | Sort-Object Name
$cols = @('rest', 'open', 'osd')
$sheet = New-Object Drawing.Bitmap ($CropW * 3), (($CropH + 18) * $files.Count)
$g = [Drawing.Graphics]::FromImage($sheet); $g.Clear([Drawing.Color]::DimGray)
$font = New-Object Drawing.Font 'Segoe UI', 10
$row = 0
foreach ($f in $files) {
  $base = $f.FullName -replace '-rest\.png$', ''
  for ($c = 0; $c -lt 3; $c++) {
    $p = "$base-$($cols[$c]).png"
    if (Test-Path $p) {
      $img = [Drawing.Image]::FromFile($p)
      $src = New-Object Drawing.Rectangle ((900 - $CropW) / 2), 0, $CropW, $CropH
      $dst = New-Object Drawing.Rectangle ($c * $CropW), ($row * ($CropH + 18) + 18), $CropW, $CropH
      $g.DrawImage($img, $dst, $src, [Drawing.GraphicsUnit]::Pixel); $img.Dispose()
    }
  }
  $g.DrawString((Split-Path $base -Leaf), $font, [Drawing.Brushes]::Yellow, 4, $row * ($CropH + 18))
  $row++
}
$g.Dispose(); $sheet.Save("$PSScriptRoot\$Out")
