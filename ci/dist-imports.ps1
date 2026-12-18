# The vcruntime140 import check (M5.B1; AC-BUILD-16, D16): `dumpbin /dependents` on zookeepr.exe, zookeepr-app.exe and
# ghostty-vt.dll of a release folder. No file may import vcruntime140*/msvcp140*; the exes also import no
# ucrtbase.dll / api-ms-win-crt-* (+crt-static), and their only non-system DLL is ghostty-vt.dll (DLL mode, D16). The
# DLL imports only OS DLLs (UCRT API sets included).
#   ci/dist-imports.ps1 <folder with the two exes and ghostty-vt.dll>
param([Parameter(Mandatory = $true)][string]$Dir)
$ErrorActionPreference = 'Stop'

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
$dumpbin = Get-ChildItem -Recurse (Join-Path $vs 'VC\Tools\MSVC') -Filter dumpbin.exe |
    Where-Object { $_.FullName -match 'Hostx64\\x64' } | Select-Object -First 1
if (-not $dumpbin) { throw "dist-imports: no dumpbin.exe under $vs (the VC tools workload)" }

function Test-SystemDll($name) {
    $name -match '^(api|ext)-ms-win-' -or (Test-Path (Join-Path "$env:SystemRoot\System32" $name))
}

$fail = $false
foreach ($file in 'zookeepr.exe', 'zookeepr-app.exe', 'ghostty-vt.dll') {
    $path = Join-Path $Dir $file
    if (-not (Test-Path $path)) { throw "dist-imports: $path is missing" }
    $deps = & $dumpbin.FullName /nologo /dependents $path | ForEach-Object { $_.Trim() } |
        Where-Object { $_ -match '\.dll$' -and $_ -notmatch '^Dump of' }
    $bad = @($deps | Where-Object { $_ -match '^(vcruntime|msvcp)\d+' })
    if ($file -ne 'ghostty-vt.dll') {
        $bad += @($deps | Where-Object { $_ -match '^(ucrtbase\.dll|api-ms-win-crt-)' })
        $bad += @($deps | Where-Object { $_ -ne 'ghostty-vt.dll' -and -not (Test-SystemDll $_) })
    } else {
        $bad += @($deps | Where-Object { -not (Test-SystemDll $_) })
    }
    Write-Host "$file imports: $($deps -join ', ')"
    if ($bad.Count -gt 0) {
        Write-Host "dist-imports: $file must not import $(($bad | Sort-Object -Unique) -join ', ')"
        $fail = $true
    }
}
if ($fail) { exit 1 }
Write-Host 'dist-imports: ok (no vcruntime140/msvcp140 import; the exes link the CRT statically)'
