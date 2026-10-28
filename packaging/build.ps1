# Build the release exe, then the signed MSIX, the signed portable exe, the public cert, checksums
# and the update feed (latest.json), all into dist\.
#
#   pwsh packaging\build.ps1 [-Pfx path] [-PasswordFile path] [-Repo owner/name]
#
# The signing key never lives in the repo; by default it is read from ~\.secrets.
param(
    [string] $Pfx = "$HOME\.secrets\brim-signing.pfx",
    [string] $PasswordFile = "$HOME\.secrets\brim-signing.password.txt",
    [string] $Repo = 'mehdiacho/brim'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Set-Location $root

$sdk = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin\*\x64\makeappx.exe' | Sort-Object FullName | Select-Object -Last 1
if (-not $sdk) { throw 'Windows SDK not found (makeappx.exe)' }
$bin = $sdk.DirectoryName
$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
Write-Host "Brim $version"

cargo build --release
if ($LASTEXITCODE) { throw 'cargo build failed' }

$dist = Join-Path $root 'dist'
$stage = Join-Path $root 'target\msix'
Remove-Item $dist, $stage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory $dist, $stage, "$stage\Assets" | Out-Null

# Package layout
Copy-Item target\release\brim.exe $stage
Copy-Item packaging\assets\*.png "$stage\Assets"
(Get-Content packaging\AppxManifest.xml -Raw).Replace('$VERSION$', "$version.0") | Set-Content "$stage\AppxManifest.xml" -Encoding utf8
Push-Location $stage
& "$bin\makepri.exe" createconfig /cf priconfig.xml /dq en-US /o | Out-Null
& "$bin\makepri.exe" new /pr . /cf priconfig.xml /of resources.pri /o | Out-Null
Remove-Item priconfig.xml
Pop-Location
& "$bin\makeappx.exe" pack /o /d $stage /p "$dist\Brim.msix" | Out-Null
if ($LASTEXITCODE) { throw 'makeappx failed' }

Copy-Item target\release\brim.exe "$dist\Brim-portable.exe"

# Sign both. A timestamp keeps signatures valid after the cert expires; skip it if offline.
$password = Get-Content $PasswordFile -Raw
foreach ($f in "$dist\Brim.msix", "$dist\Brim-portable.exe") {
    & "$bin\signtool.exe" sign /q /fd SHA256 /f $Pfx /p $password /tr http://timestamp.digicert.com /td SHA256 $f
    if ($LASTEXITCODE) {
        Write-Warning "timestamping failed for $f; signing without a timestamp"
        & "$bin\signtool.exe" sign /q /fd SHA256 /f $Pfx /p $password $f
        if ($LASTEXITCODE) { throw "signing failed: $f" }
    }
}
Copy-Item packaging\Brim.cer $dist

# The add-ons, signed the same way, and their catalogue.
& "$PSScriptRoot\addons.ps1" -Out $dist -Pfx $Pfx -PasswordFile $PasswordFile -Repo $Repo -NoBuild

# Checksums and the update feed the app polls.
$hash = @{}
foreach ($f in Get-ChildItem $dist -File) { $hash[$f.Name] = (Get-FileHash $f.FullName -Algorithm SHA256).Hash.ToLower() }
$hash.GetEnumerator() | Sort-Object Name | ForEach-Object { "$($_.Value)  $($_.Name)" } | Set-Content "$dist\SHA256SUMS.txt" -Encoding ascii
$base = "https://github.com/$Repo/releases/download/v$version"
[ordered]@{
    version  = $version
    portable = [ordered]@{ url = "$base/Brim-portable.exe"; sha256 = $hash['Brim-portable.exe'] }
    msix     = [ordered]@{ url = "$base/Brim.msix"; sha256 = $hash['Brim.msix'] }
} | ConvertTo-Json | Set-Content "$dist\latest.json" -Encoding utf8

Get-ChildItem $dist | Select-Object Name, Length | Format-Table -AutoSize
