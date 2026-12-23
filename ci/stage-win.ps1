# Stage the Windows build into %LOCALAPPDATA%\zookeepr-dev\ (run by `just build-win` inside the Windows clone):
#   zookeepr-app.exe, zookeepr.exe, ghostty-vt.dll (+ .pdb), conpty\conpty.dll, conpty\x64\OpenConsole.exe,
#   linux\zookeepr (the static musl core that WSL deploys come from).
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dest = Join-Path $env:LOCALAPPDATA 'zookeepr-dev'
$release = Join-Path $root 'target\x86_64-pc-windows-msvc\release'
$ghostty = Join-Path $root ("third_party\ghostty-vt-" + $env:GHOSTTY_VT_VERSION + "-x86_64-windows-gnu\bin")
$conpty = Join-Path $root 'third_party\conpty'
$linux = Join-Path $root 'target\stage\linux\zookeepr'

function Need($path, $hint) {
    if (-not (Test-Path $path)) { throw "$path is missing: $hint" }
}
Need (Join-Path $release 'zookeepr-app.exe') 'the MSVC build did not produce it'
Need (Join-Path $release 'zookeepr.exe') 'the MSVC build did not produce it'
Need (Join-Path $ghostty 'ghostty-vt.dll') 'run `just fetch`'
Need (Join-Path $conpty 'conpty.dll') 'run `just fetch`'
Need (Join-Path $conpty 'x64\OpenConsole.exe') 'run `just fetch`'
Need $linux 'run `just win` from WSL (it builds and stages the musl zookeepr)'

# A running dev copy locks its files; stop only processes started from the staging directory (its core runs from the
# dev home and keeps its terminals).
# The app goes first: it starts a new `zookeepr core connect` for one that ends. Found by command line: a process that
# never ran (a bridge the app was starting when it was stopped) has no path.
foreach ($name in 'zookeepr-app.exe', 'zookeepr.exe') {
    Get-CimInstance Win32_Process -Filter "Name = '$name'" |
        Where-Object { $_.CommandLine -and $_.CommandLine.TrimStart('"').StartsWith("$dest\", [StringComparison]::OrdinalIgnoreCase) } |
        ForEach-Object { Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue } |
        Stop-Process -Force -PassThru | Wait-Process -Timeout 30
}
# Windows releases an exe a moment after its process is gone.
foreach ($exe in 'zookeepr-app.exe', 'zookeepr.exe' | ForEach-Object { Join-Path $dest $_ } | Where-Object { Test-Path $_ }) {
    $deadline = [DateTime]::UtcNow.AddSeconds(10)
    while ($true) {
        try { [IO.File]::Open($exe, 'Open', 'ReadWrite', 'None').Close(); break } catch {
            if ([DateTime]::UtcNow -gt $deadline) { throw }
            Start-Sleep -Milliseconds 50
        }
    }
}

New-Item -ItemType Directory -Force (Join-Path $dest 'conpty\x64'), (Join-Path $dest 'linux') | Out-Null
Copy-Item -Force (Join-Path $release 'zookeepr-app.exe') $dest
Copy-Item -Force (Join-Path $release 'zookeepr.exe') $dest
Copy-Item -Force (Join-Path $ghostty 'ghostty-vt.dll') $dest
if (Test-Path (Join-Path $ghostty 'ghostty-vt.pdb')) { Copy-Item -Force (Join-Path $ghostty 'ghostty-vt.pdb') $dest }
Copy-Item -Force (Join-Path $conpty 'conpty.dll') (Join-Path $dest 'conpty')
Copy-Item -Force (Join-Path $conpty 'x64\OpenConsole.exe') (Join-Path $dest 'conpty\x64')
Copy-Item -Force $linux (Join-Path $dest 'linux')
Write-Host "staged into $dest"
