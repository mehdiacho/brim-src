# Pack (unsigned, not installed) to check that makeappx accepts the manifest.
$sp = Join-Path $PSScriptRoot 'msix-check'
if (Test-Path $sp) { Remove-Item $sp -Recurse -Force }
New-Item -ItemType Directory "$sp\stage\Assets" -Force | Out-Null
$bin = (Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin\*\x64\makeappx.exe' | Sort-Object FullName | Select-Object -Last 1).DirectoryName
Copy-Item X:\Projects\brim\target\release\brim.exe "$sp\stage"
Copy-Item X:\Projects\brim\packaging\assets\*.png "$sp\stage\Assets"
(Get-Content X:\Projects\brim\packaging\AppxManifest.xml -Raw).Replace('$VERSION$', '0.0.0.0') | Set-Content "$sp\stage\AppxManifest.xml" -Encoding utf8
& "$bin\makeappx.exe" pack /o /d "$sp\stage" /p "$sp\test.msix" 2>&1 | Select-Object -Last 5
"exit $LASTEXITCODE"
