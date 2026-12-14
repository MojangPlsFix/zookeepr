#!/usr/bin/env bash
# ps.sh: run the PowerShell source on stdin through -EncodedCommand (no quoting trouble across the WSL boundary).
b64=$( (echo "\$ProgressPreference = 'SilentlyContinue'"; cat) | iconv -f UTF-8 -t UTF-16LE | base64 -w0)
(cd /mnt/c && /mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe -NoLogo -NoProfile -NonInteractive \
    -ExecutionPolicy Bypass -EncodedCommand "$b64" 2>&1) | tr -d '\r'
