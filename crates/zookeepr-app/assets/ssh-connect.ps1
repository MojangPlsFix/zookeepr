# zookeepr connects to this computer. The app on the other end of the SSH connection sends this text each time, and
# Windows PowerShell runs it as you. It opens no port and changes no setting, and writes only in the folder $base,
# which is %LOCALAPPDATA%\zookeepr.
#
#   1. It looks for zookeepr's own program in $base\core. If that is missing or damaged, the app sends it (14 MB).
#   2. It starts that program, `zookeepr core connect`, which passes messages between the app and the zookeepr that
#      runs here, and waits for it. It ends with the SSH connection; your terminals go on.
#
# The app sets in front of this text: $id (random, marks the answers of this run), $root (the folder of a test
# installation below your profile), $key (version and hash of the program, the name of its folder), $rank (the version as
# one number), $files (name, length and SHA-256 of each file, in the order they are sent), $isolated (1 for a test
# installation, which keeps everything in its folder), $flags (for a test installation) and $known (1 when the app was
# connected here before and only connects again). $in is the connection, which has been read up to the end of this text.

$ErrorActionPreference = 'Stop'
$out = [Console]::OpenStandardOutput()
$err = [Console]::OpenStandardError()

function Write-Line($stream, $text) {
    $bytes = (New-Object Text.UTF8Encoding $false).GetBytes("$text`n")
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush()
}

# One line for the app. It skips everything before the first line that starts with $id, so a profile may print.
function Say($text) { Write-Line $out "`n$id $text" }

function Get-Hex($sha) { -join ($sha.Hash | ForEach-Object { $_.ToString('x2') }) }

# Whether every file in the folder $dir is byte for byte the one the app has.
function Test-Whole($dir) {
    foreach ($file in $files) {
        $path = Join-Path $dir $file[0]
        if (-not [IO.File]::Exists($path) -or (New-Object IO.FileInfo $path).Length -ne $file[1]) { return $false }
        $sha = New-Object Security.Cryptography.SHA256CryptoServiceProvider
        $stream = [IO.File]::Open($path, 'Open', 'Read', 'Read, Delete')
        try { [void]$sha.ComputeHash($stream) } finally { $stream.Dispose() }
        if ((Get-Hex $sha) -ne $file[2]) { return $false }
    }
    return $true
}

# Takes the files from the connection into the folder $dir. The number of bytes that came, or -1 when all are whole.
function Receive-Files($dir) {
    $buffer = New-Object byte[] 65536
    $total = 0
    $whole = $true
    foreach ($file in $files) {
        $path = Join-Path $dir $file[0]
        [void][IO.Directory]::CreateDirectory((Split-Path -Parent $path))
        $sha = New-Object Security.Cryptography.SHA256CryptoServiceProvider
        $stream = [IO.File]::Create($path)
        try {
            $left = [long]$file[1]
            while ($left -gt 0) {
                $n = $in.Read($buffer, 0, [int][Math]::Min($buffer.Length, $left))
                if ($n -le 0) { return $total }
                $stream.Write($buffer, 0, $n)
                [void]$sha.TransformBlock($buffer, 0, $n, $null, 0)
                $left -= $n
                $total += $n
            }
        } finally { $stream.Dispose() }
        [void]$sha.TransformFinalBlock($buffer, 0, 0)
        if ((Get-Hex $sha) -ne $file[2]) { $whole = $false }
    }
    if ($whole) { return -1 }
    return $total
}

# The version in the name $name of a program's folder as one number, as the app counts it in $rank; -1 for another folder.
function Get-Rank($name) {
    if ($name -notmatch '^(\d{1,9})\.(\d{1,9})\.(\d{1,9})(?:-([0-9A-Za-z]+)(?:\.(\d{1,9}))?)?-[0-9a-f]{8}$') { return [long]-1 }
    $part = $Matches
    $kind = if (-not $part[4]) { 4 } else { [int]@{ alpha = 1; beta = 2; rc = 3 }[$part[4]] }
    $number = [long]0
    foreach ($n in $part[1], $part[2], $part[3], $kind, $part[5]) { $number = $number * 1000 + [Math]::Min(999, [long]$n) }
    return $number
}

# Whether Windows lets the program run.
function Test-Runs($exe) {
    try {
        $start = New-Object Diagnostics.ProcessStartInfo $exe, '--version'
        $start.UseShellExecute = $false
        $start.RedirectStandardInput = $true
        $start.RedirectStandardOutput = $true
        $process = [Diagnostics.Process]::Start($start)
        $process.StandardInput.Close()
        [void]$process.StandardOutput.ReadToEnd()
        $process.WaitForExit()
        return $process.ExitCode -eq 0
    } catch {
        Write-Line $err $_.Exception.GetBaseException().Message
        return $false
    }
}

# Gives the whole folder $new its place $dir. A virus scan may hold a new program for a moment. Another computer may have
# put the same program there meanwhile: then that one stays, it may be running.
function Move-Whole($new, $dir) {
    for ($try = 1; ; $try++) {
        try {
            if ([IO.Directory]::Exists($dir)) {
                if (Test-Whole $dir) { return }
                [IO.Directory]::Move($dir, "$core\.gc-$key-$id-$try")
            }
            [IO.Directory]::Move($new, $dir)
            return
        } catch {
            if ($try -ge 50) { throw }
            Start-Sleep -Milliseconds 100
        }
    }
}

# The answer to a program that is not there: it takes it, and gives it its place only when it is whole and runs.
function Install-Program {
    $new = "$core\.tmp-$id"
    try {
        [void][IO.Directory]::CreateDirectory($new)
        Say 'missing'
        $got = Receive-Files $new
        if ($got -ge 0) { return "damaged $got" }
        if (-not (Test-Runs "$new\zookeepr.exe")) { return "cannot-run $base" }
        Move-Whole $new "$core\$key"
        return 'installed'
    } finally {
        if ([IO.Directory]::Exists($new)) { Remove-Item -Recurse -Force -LiteralPath $new -ErrorAction SilentlyContinue }
    }
}

# Starts the bridge, and gives its exit code.
function Connect-Core {
    $build = [Environment]::OSVersion.Version.Build
    $processor = $env:PROCESSOR_ARCHITEW6432
    if (-not $processor) { $processor = $env:PROCESSOR_ARCHITECTURE }
    # The first build with ConPTY, and the first that runs programs for x64 on ARM.
    $first = switch ($processor) { 'AMD64' { 17763 } 'ARM64' { 22000 } default { [int]::MaxValue } }
    if ($build -lt $first) {
        Say "unsupported Windows build $build ($processor)"
        return 0
    }

    # Settings of another zookeepr would lead to that one. ZOOKEEPR_HOME stays: here it comes from your own settings, and
    # your zookeepr at this computer has it too.
    Get-ChildItem Env: | Where-Object { $_.Name -like 'ZOOKEEPR_*' -and $_.Name -ne 'ZOOKEEPR_HOME' } |
        ForEach-Object { Remove-Item "Env:$($_.Name)" }
    if ($isolated) {
        $script:base = Join-Path $env:USERPROFILE $root.Replace('/', '\')
        $env:ZOOKEEPR_HOME = $base
        foreach ($flag in $flags) { Set-Item "Env:$flag" '1' }
    } else {
        $script:base = Join-Path $env:LOCALAPPDATA 'zookeepr'
    }
    $script:core = "$base\core"

    # This app was here before, and nobody has just asked for this connection: zookeepr was removed meanwhile, on purpose.
    if ($known -and -not [IO.Directory]::Exists($core)) {
        Say 'gone'
        return 0
    }

    # Computers with different versions may share this one. The newest version that was ever here is the one that runs: an
    # older one could not read what it saved.
    $newest = [long]0
    $newestKey = ''
    if ([IO.File]::Exists("$core\newest") -and [IO.File]::ReadAllText("$core\newest") -match '^(\d{1,18}) ([0-9A-Za-z.+-]+)\s*$') {
        $newest = [long]$Matches[1]
        $newestKey = $Matches[2]
    }
    # The zookeepr of this computer's own desktop puts its program here too, and writes no such note.
    foreach ($folder in @(Get-ChildItem -LiteralPath $core -Directory -ErrorAction SilentlyContinue)) {
        $found = Get-Rank $folder.Name
        if ($found -gt $newest -and $found -gt $rank -and [IO.File]::Exists("$($folder.FullName)\zookeepr.exe")) {
            $newest = $found
            $newestKey = $folder.Name
        }
    }
    if ($newest -gt $rank -and [IO.File]::Exists("$core\$newestKey\zookeepr.exe")) {
        $script:rank = $newest
        $script:key = $newestKey
        $answer = 'ready'
    } elseif (Test-Whole "$core\$key") {
        $answer = 'ready'
    } else {
        $answer = Install-Program
        if ($answer -ne 'installed') {
            Say $answer
            return 1
        }
    }
    if ("$newest $newestKey" -ne "$rank $key") { [IO.File]::WriteAllText("$core\newest", "$rank $key`n") }

    Say "$answer $key $base"
    $start = New-Object Diagnostics.ProcessStartInfo "$core\$key\zookeepr.exe", 'core connect'
    $start.UseShellExecute = $false
    $bridge = [Diagnostics.Process]::Start($start)
    $bridge.WaitForExit()
    return $bridge.ExitCode
}

try {
    exit (Connect-Core)
} catch {
    $why = $_.Exception.GetBaseException()
    # ERROR_DISK_FULL and ERROR_HANDLE_DISK_FULL: Windows says it in its own language.
    if ((112, 39) -contains ($why.HResult -band 0xffff) -and $why -is [IO.IOException]) {
        Write-Line $err 'No space left on device'
    } else {
        Write-Line $err $why.Message
    }
    exit 1
}
