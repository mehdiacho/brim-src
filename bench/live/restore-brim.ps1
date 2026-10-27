# Starts Mehdi's normal Brim again (no BRIM_LOG) once a session's tests are done. Run it through the
# lock from any worktree, so it can't land in the middle of another session's test:
#   & X:\Projects\brim\bench\live\run.ps1 X:\Projects\brim\bench\live\restore-brim.ps1
if (-not $env:BRIM_LIVE_HELD) { throw 'Run this through bench\live\run.ps1, which makes it take turns.' }
$exe = 'X:\Projects\brim\target\release\brim.exe'
Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 400
Remove-Item Env:BRIM_LOG -ErrorAction SilentlyContinue
Start-Process $exe
"Brim restarted from $exe"
