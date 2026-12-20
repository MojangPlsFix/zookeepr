# `just dist` on Windows (M5.B1, D55; PLAN §Release artifacts), after `just fetch`: the MSVC release build of both exes,
# then target\dist\zookeepr-<ver>-windows-x86_64.zip (AC-PKG-01) and target\dist\SHA256SUMS. The musl core comes from
# the Linux side at target\stage\linux\zookeepr (`ci/win.sh stage-linux`, or release.yml's Linux artifact). Every
# input must exist: a missing icon (M5.B5, assets\icons\) or install file (M5.B2, dist\) fails naming it. Checks the
# staged exes' `--version` (ghostty-vt.dll beside them), their imports (ci/dist-imports.ps1) and the zip's manifest.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$ver = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"$' | Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $ver) { throw 'dist: no version in Cargo.toml' }
$name = "zookeepr-$ver-windows-x86_64"
$out = Join-Path $root 'target\dist'
$ghostty = "third_party\ghostty-vt-$env:GHOSTTY_VT_VERSION-x86_64-windows-gnu\bin\ghostty-vt.dll"
$icons = 'zookeepr.ico', 'tray-dark.png', 'tray-light.png', 'zookeepr-toast.png' # ui-spec.toml metrics.logo.windows_zip_icons

function Hint($path) {
    switch -Wildcard ($path) {
        'assets\icons\*' { 'the icon assets of M5.B5: `just icons`' }
        'dist\*' { 'the install files of M5.B2' }
        'third_party\*' { 'run `just fetch`' }
        'target\stage\linux\*' { 'the musl zookeepr of the Linux side: `just win` / `ci/win.sh stage-linux`, or release.yml''s artifact' }
        default { 'part of the repository' }
    }
}
$inputs = @($icons | ForEach-Object { "assets\icons\$_" }) + @(
    'dist\install.ps1', 'LICENSE', 'THIRD-PARTY-NOTICES', $ghostty, 'third_party\conpty\conpty.dll',
    'third_party\conpty\x64\OpenConsole.exe', 'target\stage\linux\zookeepr')
$missing = @($inputs | Where-Object { -not (Test-Path $_ -PathType Leaf) })
foreach ($m in $missing) { Write-Host "dist: $m is missing ($(Hint $m))" }
if ($missing.Count -gt 0) { exit 1 }

cargo build --release --locked --target x86_64-pc-windows-msvc -p zookeepr-app -p zookeepr
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$release = 'target\x86_64-pc-windows-msvc\release'

if (Test-Path $out) { Remove-Item -Recurse -Force $out }
$stage = Join-Path $out "stage\$name"
New-Item -ItemType Directory -Force (Join-Path $stage 'conpty\x64'), (Join-Path $stage 'linux'), (Join-Path $stage 'icons') | Out-Null
Copy-Item "$release\zookeepr-app.exe", "$release\zookeepr.exe", $ghostty, 'dist\install.ps1', 'LICENSE', 'THIRD-PARTY-NOTICES' $stage
Copy-Item 'third_party\conpty\conpty.dll' (Join-Path $stage 'conpty')
Copy-Item 'third_party\conpty\x64\OpenConsole.exe' (Join-Path $stage 'conpty\x64')
Copy-Item 'target\stage\linux\zookeepr' (Join-Path $stage 'linux')
foreach ($icon in $icons) { Copy-Item "assets\icons\$icon" (Join-Path $stage 'icons') }
Copy-Item -Recurse 'licenses' (Join-Path $stage 'licenses')

# The staged copies run: ghostty-vt.dll beside both exes is what loads.
foreach ($exe in 'zookeepr-app', 'zookeepr') {
    $got = (& (Join-Path $stage "$exe.exe") --version | Out-String).Trim()
    # The CLI prints its build, `<ver>+<hash8>` of its bytes (AC-CLI-15, M5.D1); the app its version.
    $build = if ($exe -eq 'zookeepr') { '\+[0-9a-f]{8}' } else { '' }
    if ($LASTEXITCODE -ne 0 -or $got -cnotmatch ('^' + [regex]::Escape("$exe $ver") + $build + '$')) {
        throw "dist: $exe.exe --version printed '$got' (exit $LASTEXITCODE), expected '$exe $ver$(if ($build) { '+<hash8>' })'"
    }
}
& (Join-Path $PSScriptRoot 'dist-imports.ps1') $stage
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# bsdtar writes `/` separators (Compress-Archive on Windows PowerShell may write `\`).
$zip = Join-Path $out "$name.zip"
& "$env:SystemRoot\System32\tar.exe" -a -c -f $zip -C (Join-Path $out 'stage') $name
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Remove-Item -Recurse -Force (Join-Path $out 'stage')
python ci/dist-manifest.py $zip
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLowerInvariant()
[IO.File]::WriteAllText((Join-Path $out 'SHA256SUMS'), "$hash  $name.zip`n")
Write-Host "dist: $zip, $out\SHA256SUMS"
