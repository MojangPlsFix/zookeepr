# zookeepr shell integration for PowerShell 7 and Windows PowerShell 5.1 (UTF-8 console, OSC 7 / 9;9 cwd, OSC 133).
# zookeepr passes this whole text to -EncodedCommand, which runs after the profiles loaded (so it works under a
# Restricted execution policy and wraps the user's prompt).
# Every name is known to be set before it is read: a profile may ask for that (Set-StrictMode -Version Latest).
if (-not (Test-Path Variable:global:__zk_integrated)) {
    $global:__zk_integrated = $true
    try {
        [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
        [Console]::InputEncoding = [Text.UTF8Encoding]::new($false)
        $global:OutputEncoding = [Console]::OutputEncoding
    } catch {}
    # The terminal's own CLI first in PATH (a profile may have reset it).
    if ($env:ZOOKEEPR_BIN_DIR) {
        $sep = [IO.Path]::PathSeparator
        if (($env:PATH -split [regex]::Escape($sep))[0] -ne $env:ZOOKEEPR_BIN_DIR) {
            $env:PATH = $env:ZOOKEEPR_BIN_DIR + $sep + $env:PATH
        }
    }
    $global:__zk_ran = $false
    function global:__zk_last_error { if ($global:Error.Count) { $global:Error[0] } }
    $global:__zk_error = __zk_last_error
    $global:__zk_user_prompt = $function:prompt
    function global:__zk_cwd_sequence {
        $e = [char]27; $bel = [char]7
        if ($PWD.Provider.Name -ne 'FileSystem') { return '' }
        $dir = $PWD.ProviderPath
        if ([IO.Path]::DirectorySeparatorChar -eq '\') { return "$e]9;9;$dir$bel" }
        $safe = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789/._~-'
        $url = New-Object Text.StringBuilder
        foreach ($b in [Text.Encoding]::UTF8.GetBytes($dir)) {
            if ($safe.IndexOf([char]$b) -ge 0) { [void]$url.Append([char]$b) } else { [void]$url.Append(('%{0:X2}' -f $b)) }
        }
        return "$e]7;file://$([Environment]::MachineName)$url$bel"
    }
    function global:prompt {
        $ok = $?
        $code = 0
        # A new error is a cmdlet's, which has no code: the last one is that of a program before it.
        if (-not $ok) {
            $code = 1
            $last = Get-Variable LASTEXITCODE -Scope Global -ValueOnly -ErrorAction Ignore
            if ($last -and [object]::ReferenceEquals($global:__zk_error, (__zk_last_error))) { $code = $last }
        }
        $e = [char]27; $bel = [char]7
        $mark = ''
        if ($global:__zk_ran) { $mark = "$e]133;D;$code$bel"; $global:__zk_ran = $false }
        [Console]::Write($mark + (__zk_cwd_sequence) + "$e]133;A$bel")
        # The user's prompt sees the status of the last command.
        if (-not $ok) { Write-Error 'failure' -ErrorAction Ignore }
        $text = & $global:__zk_user_prompt
        $global:__zk_error = __zk_last_error
        return "$text$e]133;B$bel"
    }
    if (Get-Command PSConsoleHostReadLine -ErrorAction Ignore) {
        $global:__zk_user_readline = $function:PSConsoleHostReadLine
        function global:PSConsoleHostReadLine {
            # A prompt that was defined later replaced the one above: the command is over, its code is not known here.
            if ($global:__zk_ran) {
                [Console]::Write("$([char]27)]133;D$([char]7)$([char]27)]133;B$([char]7)")
                $global:__zk_ran = $false
            }
            $line = & $global:__zk_user_readline
            if ("$line".Trim()) { [Console]::Write("$([char]27)]133;C$([char]7)"); $global:__zk_ran = $true }
            $line
        }
    }
    # zookeepr cleared the terminal and presses this key, which no keyboard has: PSReadLine 2.0.0, the one of Windows
    # PowerShell, goes on drawing at the row its prompt had, so the prompt with what is typed is drawn anew at the top.
    if (Get-Command Set-PSReadLineKeyHandler -ErrorAction Ignore) {
        $redraw = {
            [Console]::Write("$([char]27)[H$([char]27)[J")
            [Microsoft.PowerShell.PSConsoleReadLine]::InvokePrompt($null, 0)
        }
        try {
            Set-PSReadLineKeyHandler -Chord F24 -ScriptBlock $redraw
            if ((Get-PSReadLineOption).EditMode -eq 'Vi') { Set-PSReadLineKeyHandler -Chord F24 -ViMode Command -ScriptBlock $redraw }
        } catch {}
    }
    # Tab behind zookeepr: the words come from the program itself; where it has none PowerShell offers files.
    Register-ArgumentCompleter -Native -CommandName 'zookeepr', 'zookeepr.exe' -ScriptBlock {
        param($word, $ast, $at)
        $words = @($ast.CommandElements | Where-Object { $_.Extent.EndOffset -lt $at } | Select-Object -Skip 1 | ForEach-Object { "$_" })
        & zookeepr core complete "=$word" @words 2>$null | ForEach-Object {
            $name, $about = $_ -split "`t", 2
            if (-not $about) { $about = $name }
            [Management.Automation.CompletionResult]::new($name, $name, 'ParameterValue', $about)
        }
    }
}
