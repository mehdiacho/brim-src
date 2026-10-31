# Live tests on the NAS

Mehdi uses his PC while sessions work (2026-10-30), so live tests run in a small Windows VM on his
NAS instead, wherever they can. Live tests kill and start Brim, swap settings.txt and post input.
In the VM none of that touches his desktop.

## What's there

- **The VM:**
  - Windows 11 Pro, not activated. It only shows a watermark.
  - Don't switch it to the LTSC evaluation (`VERSION "11l"`). The ISO dockur fetches is a 2024
    build whose evaluation licence has already expired. Its licence service (`wlms`) restarts an
    expired evaluation every hour. We found that out on 2026-10-30.
  - It runs through [dockur/windows](https://github.com/dockur/windows) in the Docker container
    `brim-winvm` on the NAS (`ssh nassync`). It uses KVM, 2 cores and 3 GB.
  - Compose file and first-boot script: `bench/vm/nas/`. On the NAS they live in
    `/volume1/docker/brim-winvm/`.
  - The 40 GB virtual disk is on the scratch drive at `/volume4/v4/brim-winvm/storage`.
- **Account:**
  - The account is `brim`, an administrator.
  - Its password is in the NAS `.env` (mode 600) and on Mehdi's PC at
    `~\.secrets\brim-winvm.password.txt`. You only need it for the web console. Never write it
    anywhere else.
- **SSH:**
  - Inside the VM, SSH accepts only the key `~\.ssh\id_ed25519_brimvm` from Mehdi's PC.
  - Its ports (8006 web console, 3389 RDP, 2222 SSH) are bound to the NAS's localhost only.
  - Reach it with `ssh brimvm`. That alias is in Mehdi's `~\.ssh\config` and hops through
    `nassync` with `nc`, because the NAS sshd has TCP forwarding turned off.
- **Screen:** 2560×1600 at 150%, like Mehdi's laptop, because the live tests use his screen's
  pixel coordinates.
  - The size is offered through `VGA: "virtio,xres=2560,yres=1600"` in the compose file, and
    `vm-go.ps1` sets it before each run.
  - The 150% is set once for the `brim` user: `LogPixels`=144 and `Win8DpiScaling`=1 under
    `HKCU\Control Panel\Desktop`, then a restart.
  - A rebuilt VM needs that step again.
- **PowerShell 7.6.9** (the PC's version) is installed, from Microsoft's MSI checked against its
  published SHA-256 (2026-10-31, at Mehdi's OK). `vm-go.ps1` runs tests that need pwsh 7
  (`fake-phone.ps1`, `phone-test.ps1`) under it, and the rest under Windows PowerShell. A rebuilt VM
  needs it installed again.
- **Memory:** the NAS has little to spare, so `vm-run.ps1` stops Mehdi's Android emulator
  container (`android`) for each run and starts it again afterwards. He chose that. Pass
  `-KeepAndroid` when a test needs the emulator too.

## Running a test

The tester session still runs every live test, one at a time (see `X:\Projects\brim-tests`). It
uses this instead of `bench\live\run.ps1`:

```powershell
bench\vm\vm-run.ps1 aside-test.ps1
bench\vm\vm-run.ps1 X:\Projects\brim-wt\x\bench\live\tabs-test.ps1 '-Pages 0,2' -Exe X:\Projects\brim-wt\x\target\release\brim.exe
```

1. It copies the brim.exe, the test's `bench\live` folder, `packaging` assets, and the
   brim-tests baseline and fixtures into the VM.
2. Inside the VM, `vm-start.ps1` (over SSH) starts `vm-go.ps1` on the signed-in desktop through a
   scheduled task. SSH sessions have no desktop.
3. `vm-go.ps1` maps `X:` to the copied files, so the scripts' `X:\Projects\brim\...` paths work
   unchanged. It then prepares the VM and runs the test through `run.ps1`.
   - It starts Brim from the brim-tests baseline settings. The runner strips your calendar link,
     location and dock paths from those settings before they leave the PC.
   - vm-go also drops the baseline's `version=` line. Otherwise every start would show the
     "Updated to" banner over the notch.
   - Only one test runs in the VM at a time: `vm-run.ps1` holds the lock `Global\BrimVmTest`.
   - It tidies the VM's desktop with input, which is fine because nobody uses that desktop. It
     closes leftover "System Error" boxes, and presses Esc to close the Start menu, which a fresh
     sign-in leaves open over the top of the screen.
4. The test's output, every file it wrote, and the VM's `%LOCALAPPDATA%\Brim` come back to
   `X:\Projects\brim-tests\shots\vm-<time>-<test>\`.

There's no live view from the PC: the NAS sshd forbids port forwarding, so the web console on
port 8006 stays on the NAS. Follow the install with `ssh nassync 'docker logs -f brim-winvm'`, and a
run through its output and screenshots.

## What the VM is good for besides sparing Mehdi's PC

It's a clean Windows install, the way a new user's PC is. Its very first run caught #91: Brim
needed the Visual C++ runtime DLL (`VCRUNTIME140.dll`), so it couldn't start on a PC without one.
Run a release candidate in it before shipping.

## What still needs Mehdi's PC

- Anything that needs his phone, his real notifications, Spotify, or another real app's media
  session. (The fake phone, `fake-phone.ps1`, does run in the VM.) The VM has none of them.
- Multi-monitor checks, and other DPI settings. The VM has one 2560×1600 screen at 150%.
- Perf numbers. The VM is too slow for them to mean anything.
- Release checks (`ship.ps1`) and the signed MSIX install. The signing key never leaves his PC.

When a test needs the PC, the tester runs it there as before, with `bench\live\run.ps1`, when Mehdi
isn't using the machine.

## Start, stop, rebuild

```bash
ssh nassync 'cd /volume1/docker/brim-winvm && docker compose up -d'   # start
ssh nassync 'docker stop -t 120 brim-winvm'                           # stop (it saves nothing you need)
ssh nassync 'rm -rf /volume4/v4/brim-winvm/storage/*'                 # wipe; the next start reinstalls
```

A reinstall downloads Windows again and runs `oem/install.bat` again. That installs OpenSSH and
the key, and keeps the screen awake.
