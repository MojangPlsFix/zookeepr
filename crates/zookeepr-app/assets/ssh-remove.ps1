# zookeepr removes itself from this computer. The app on the other end of the SSH connection sends this text when you tick
# "Also stop everything and remove zookeepr there", and Windows PowerShell runs it as you. It stops zookeepr's core, which
# ends the terminals that run in it, takes its session hooks and skills out of your agents' settings, and deletes
# zookeepr's own folder. Nothing else goes. Where zookeepr itself is used, installed or from an unpacked folder, it stays whole.
#
# The app sets in front of this text: $id (random, marks the answer), $root (the folder of a test installation below your
# profile) and $isolated (1 for a test installation, which keeps everything in that folder).

$ErrorActionPreference = 'Stop'
$out = [Console]::OpenStandardOutput()

# One line for the app: removed, own (installed by hand, so it stays) or kept with the reason.
function Say($text) {
    $bytes = (New-Object Text.UTF8Encoding $false).GetBytes("`n$id $text`n")
    $out.Write($bytes, 0, $bytes.Length)
    $out.Flush()
}

function Test-Link($item) { [bool]($item.Attributes -band [IO.FileAttributes]::ReparsePoint) }

# Deletes $path with everything in it. A link goes, and what it leads to stays.
function Remove-Tree($path) {
    $item = Get-Item -LiteralPath $path -Force
    if ($item -is [IO.DirectoryInfo] -and -not (Test-Link $item)) {
        foreach ($child in @(Get-ChildItem -LiteralPath $path -Force)) { Remove-Tree $child.FullName }
    }
    if ($item.Attributes -band [IO.FileAttributes]::ReadOnly) {
        $item.Attributes = $item.Attributes -band -bnot [IO.FileAttributes]::ReadOnly
    }
    $item.Delete()
}

# Does $what until it works, for ten seconds: Windows lets go of a program a moment after it ended.
function Wait-For([scriptblock]$what) {
    $deadline = [DateTime]::UtcNow.AddSeconds(10)
    while ($true) {
        try { return & $what } catch { if ([DateTime]::UtcNow -ge $deadline) { throw } }
        Start-Sleep -Milliseconds 100
    }
}

# Runs zookeepr with $arguments; what it said and its exit code.
function Invoke-Program($exe, $arguments) {
    $start = New-Object Diagnostics.ProcessStartInfo $exe, $arguments
    $start.UseShellExecute = $false
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $process = [Diagnostics.Process]::Start($start)
    $process.StandardInput.Close()
    $errors = $process.StandardError.ReadToEndAsync()
    $said = $process.StandardOutput.ReadToEnd() + $errors.Result
    $process.WaitForExit()
    return @{ Said = $said.Trim(); Code = $process.ExitCode }
}

# The answer.
function Remove-Zookeepr {
    if ($isolated) {
        if ($root -notmatch '^\.zookeepr-home/[^./\\:][^/\\:]*$') { return "kept $root is no folder of zookeepr's" }
        $parent = $env:USERPROFILE
        $name = $root.Replace('/', '\')
    } else {
        $parent = $env:LOCALAPPDATA
        $name = 'zookeepr'
    }
    if (-not $parent -or $parent -notmatch '^[A-Za-z]:\\[^\\]') { return "kept the profile is $parent there, which is no home folder" }
    $base = Join-Path $parent $name

    # An installed zookeepr, or a folder you gave it, is yours: then it is a program of this computer too.
    if ($isolated) {
        $env:ZOOKEEPR_HOME = $base
        $state = "$base\state"
    } else {
        $installed = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\zookeepr'
        $app = Join-Path $env:LOCALAPPDATA 'Programs\zookeepr\zookeepr-app.exe'
        $state = $base
        # `app.lock`: a window of zookeepr was open here, from whatever folder. Its settings and history are in this one.
        if ($env:ZOOKEEPR_HOME -or (Test-Path $installed) -or (Test-Path -LiteralPath $app) -or
            (Test-Path -LiteralPath "$state\app.lock")) { return 'own' }
    }
    Get-ChildItem Env: | Where-Object { $_.Name -like 'ZOOKEEPR_*' -and $_.Name -ne 'ZOOKEEPR_HOME' } |
        ForEach-Object { Remove-Item "Env:$($_.Name)" }
    if (-not (Test-Path -LiteralPath $base)) { return 'removed' }
    if (Test-Link (Get-Item -LiteralPath $base -Force)) { return "kept $base leads to another folder" }

    $programs = @(Get-ChildItem -LiteralPath "$base\core" -Directory -Force -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match '^\d.*-[0-9a-f]{8}$' -and (Test-Path -LiteralPath "$($_.FullName)\zookeepr.exe") })
    $program = $programs | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($program) {
        $exe = "$($program.FullName)\zookeepr.exe"
        $stopped = Invoke-Program $exe 'core stop --removed'
        if ($stopped.Code -ne 0 -and $stopped.Said -notlike '*no core is running*') {
            # An older program refuses the option and ends with an empty line: its error says why.
            $lines = @($stopped.Said -split "`n" | Where-Object { $_.Trim() })
            $why = @($lines -like 'error*') + @($lines | Select-Object -Last 1) + 'its core would not stop'
            return "kept $($why[0].Trim())"
        }
        # The core holds this file until it has ended.
        $lock = "$state\core.lock"
        if (Test-Path -LiteralPath $lock) {
            try { Wait-For { [IO.File]::Open($lock, 'Open', 'ReadWrite', 'None').Dispose() } } catch { return 'kept its core is still running' }
        }
        if ((Invoke-Program $exe 'agent hooks remove').Code -ne 0) { return 'kept its setup could not be taken out of your agents' }
    }
    # The programs last: a removal that breaks off before can be repeated.
    foreach ($child in @(Get-ChildItem -LiteralPath $base -Force | Sort-Object { $_.Name -eq 'core' })) {
        Wait-For { if (Test-Path -LiteralPath $child.FullName) { Remove-Tree $child.FullName } }
    }
    Wait-For { if (Test-Path -LiteralPath $base) { Remove-Tree $base } }
    return 'removed'
}

try { Say (Remove-Zookeepr) } catch { Say "kept $($_.Exception.GetBaseException().Message)" }
