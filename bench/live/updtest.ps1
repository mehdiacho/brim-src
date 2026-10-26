# End-to-end updater test: run a 0.1.0 build against a local feed that offers 0.1.1.
if (-not $env:BRIM_LIVE_HELD) { throw 'Run live tests through bench\live\run.ps1, which makes them take turns.' }
$ErrorActionPreference = 'Stop'
$root = 'X:\Projects\brim'
$t = "$PSScriptRoot\updtest"
Remove-Item $t -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory "$t\old", "$t\feed" | Out-Null

Set-Location $root
cargo build --release -q
Copy-Item target\release\brim.exe "$t\old\Brim.exe"

$toml = Get-Content Cargo.toml -Raw
try {
    $toml.Replace('version = "0.1.0"', 'version = "0.1.1"') | Set-Content Cargo.toml -NoNewline
    cargo build --release -q
    Copy-Item target\release\brim.exe "$t\feed\Brim-portable.exe"
} finally {
    $toml | Set-Content Cargo.toml -NoNewline
}
cargo build --release -q

$sha = (Get-FileHash "$t\feed\Brim-portable.exe" -Algorithm SHA256).Hash.ToLower()
@{ version = '0.1.1'; portable = @{ url = 'http://127.0.0.1:8765/Brim-portable.exe'; sha256 = $sha } } |
    ConvertTo-Json | Set-Content "$t\feed\latest.json"

$data = "$env:LOCALAPPDATA\Brim"
New-Item -ItemType Directory $data -Force | Out-Null
Remove-Item "$data\brim.log" -ErrorAction SilentlyContinue
"minimal=0`nmascot=0`nauto_download=1`nauto_install=0`nversion=0.1.0`n" | Set-Content "$data\settings.txt" -NoNewline
"old  $((Get-Item "$t\old\Brim.exe").VersionInfo.FileVersion)"
"feed $((Get-Item "$t\feed\Brim-portable.exe").VersionInfo.FileVersion) $sha"
