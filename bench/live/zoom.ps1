param([string]$In, [string]$Out, [int]$X = 230, [int]$Y = 0, [int]$W = 440, [int]$H = 90, [int]$K = 3)
Add-Type -AssemblyName System.Drawing
$img = [Drawing.Image]::FromFile($In)
$b = New-Object Drawing.Bitmap ($W * $K), ($H * $K)
$g = [Drawing.Graphics]::FromImage($b); $g.InterpolationMode = 'NearestNeighbor'
$g.DrawImage($img, (New-Object Drawing.Rectangle 0, 0, ($W * $K), ($H * $K)), (New-Object Drawing.Rectangle $X, $Y, $W, $H), [Drawing.GraphicsUnit]::Pixel)
$g.Dispose(); $b.Save($Out)
