# Makes the local catalogues store-test.ps1 installs from. Not a live test: it only builds files.
#
#   pwsh bench\live\store-fixtures.ps1 [-Out dir] [-NoBuild]
#
# <Out>\good      the real thing: packaging\addons.ps1 with file:/// URLs into this folder
# <Out>\tampered  crosshair signed, then one byte changed; the catalogue lists the changed file's hash
# <Out>\badhash   the signed crosshair, but the catalogue's hash is for something else
# <Out>\unsigned  an unsigned build, listed with its own (matching) hash
# Each is a folder with addons.json and the exe(s) it lists.
param(
    [string] $Out = 'X:\Projects\brim-tests\fixtures\store',
    [switch] $NoBuild
)
$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot)
function url($dir) { 'file:///' + ($dir -replace '\\', '/' -replace ' ', '%20') }
function hash($f) { (Get-FileHash $f -Algorithm SHA256).Hash.ToLower() }

Remove-Item $Out -Recurse -Force -ErrorAction SilentlyContinue
$good = Join-Path $Out 'good'
& "$root\packaging\addons.ps1" -Out $good -BaseUrl (url $good) -NoBuild:$NoBuild
$catalogue = Get-Content "$good\addons.json" -Raw | ConvertFrom-Json

# One bad catalogue: the good one, with crosshair's file and hash swapped for `$file` and `$sha`.
function bad($name, $make) {
    $dir = Join-Path $Out $name; New-Item -ItemType Directory $dir | Out-Null
    $c = $catalogue | ConvertTo-Json -Depth 4 | ConvertFrom-Json
    $c.addons = @($c.addons | Where-Object id -eq 'crosshair')
    $a = $c.addons[0]
    $file = Join-Path $dir (Split-Path $a.url -Leaf)
    $a.sha256 = & $make $file (Join-Path $good (Split-Path $a.url -Leaf))
    $a.url = (url $dir) + '/' + (Split-Path $file -Leaf)
    $a.size = (Get-Item $file).Length
    $c | ConvertTo-Json -Depth 4 | Set-Content "$dir\addons.json" -Encoding utf8
}
bad 'tampered' { param($file, $signed)
    $b = [IO.File]::ReadAllBytes($signed); $b[0x50] = $b[0x50] -bxor 0x20; [IO.File]::WriteAllBytes($file, $b); hash $file }
bad 'badhash' { param($file, $signed)
    Copy-Item $signed $file; '0' * 64 }
bad 'unsigned' { param($file, $signed)
    Copy-Item "$root\target\release\brim-crosshair.exe" $file; hash $file }
Get-ChildItem $Out -Recurse -File | Select-Object @{ n = 'File'; e = { $_.FullName.Substring($Out.Length + 1) } }, Length | Format-Table -AutoSize
