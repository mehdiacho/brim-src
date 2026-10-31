@echo off
rem Runs once at the end of the Windows install (dockur/windows OEM hook), as administrator.
rem Sets up key-only OpenSSH for Brim's live tests, keeps the session awake, and makes a
rem folder for test runs.
powershell -NoProfile -ExecutionPolicy Bypass -Command "Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0; Set-Service sshd -StartupType Automatic; Start-Service sshd; New-NetFirewallRule -Name sshd -DisplayName 'OpenSSH Server' -Enabled True -Direction Inbound -Protocol TCP -Action Allow -LocalPort 22 -ErrorAction SilentlyContinue; Set-Content -Path C:\ProgramData\ssh\administrators_authorized_keys -Value 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOAlCH2YGqYBR3BuBCJAeEKdOGXZnZEacKz/zNgVQj55 brim-winvm' -Encoding ascii; icacls C:\ProgramData\ssh\administrators_authorized_keys /inheritance:r /grant 'Administrators:F' /grant 'SYSTEM:F'; (Get-Content C:\ProgramData\ssh\sshd_config) -replace '^#?PasswordAuthentication .*','PasswordAuthentication no' | Set-Content C:\ProgramData\ssh\sshd_config; New-ItemProperty -Path HKLM:\SOFTWARE\OpenSSH -Name DefaultShell -Value 'C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe' -PropertyType String -Force; Restart-Service sshd"
powercfg /change standby-timeout-ac 0
powercfg /change monitor-timeout-ac 0
reg add "HKCU\Control Panel\Desktop" /v ScreenSaveActive /t REG_SZ /d 0 /f
mkdir C:\brim-tests
