$admin = $false # admin option
# The bootstrap owns the input enumerator. Keep reading it across every frame.
function Line { if ($q.MoveNext()) { [string]$q.Current } else { $null } }
function Send-ExitCode([int]$code) {
    [Console]::Out.WriteLine("`n$m $code")
    [Console]::Out.Flush()
    $script:exitReported = $true
}
function Block([string]$end) {
    $b = New-Object Text.StringBuilder
    while (($line = Line) -cne $end) {
        if ($null -eq $line) { exit 1 }
        [void]$b.Append($line)
    }
    try { [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($b.ToString())) } catch { exit 1 }
}
$helper = Block "$m helper end"
$keys = @{}
$l = Line
$prepare = $l -ceq "$m prepare"
if ($prepare) { $l = Line }
$work = $null
if ($l -cmatch ("^" + [regex]::Escape($m) + ' work ([0-9a-f]{12})$')) {
    $work = $Matches[1]
    $l = Line
}
if ($l -ceq "$m keys") {
    while (($l = Line) -cne "$m keys end") {
        if ($l -cnotmatch '^(SF_TEST_KEY_[A-Z0-9_]+) ([A-Za-z0-9+/=]+)$') { exit 1 }
        $keys[$Matches[1]] = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($Matches[2]))
    }
    $l = Line
}
$check = $l -ceq "$m check"
if ($check) { $l = Line }
$c = New-Object Text.StringBuilder
while ($l -cne $m) {
    if ($null -eq $l) { exit 1 }
    [void]$c.Append($l)
    $l = Line
}
try { $command = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($c.ToString())) } catch { exit 1 }
[Console]::Out.WriteLine("$m read")
[Console]::Out.Flush()
# The first attempt cannot start the command unless the server has seen this receipt.
if ((Line) -cne "$m go") { exit 1 }
$ErrorActionPreference = 'Stop'
$exitReported = $false
$ranLimited = $false
function Report-Exit([int]$code) {
    if ($code -and !$admin -and !$check) {
        try {
            $canAdmin = Is-Administrator $current
            if ($ranLimited -or !$canAdmin) {
                # Ask Windows only on failure. The server matches the output and writes any advice.
                $messages = @(5, 740, 1314 | ForEach-Object { [ComponentModel.Win32Exception]::new($_).Message })
                $locale = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes((ConvertTo-Json -Compress -InputObject $messages)))
                [Console]::Out.WriteLine("`n$m rights $([int]$canAdmin) $locale")
            }
        } catch { }
    }
    Send-ExitCode $code
}
try {
    . ([ScriptBlock]::Create($helper))
    $output = [Console]::OpenStandardOutput()
    # PowerShell has consumed go. No more bytes are expected, only EOF. A
    # separate read of the OS handle detects a broken connection even if sshd lives.
    $closed = [Console]::OpenStandardInput().ReadAsync((New-Object byte[] 1), 0, 1)
    $folder = $null
    if ($prepare -or $check) {
        try { $folder = Prepare-Checkout }
        catch { Write-BoxDiagnostic $_.Exception.Message }
        if ($prepare) {
            [Console]::Out.WriteLine("`n$m prepared")
            [Console]::Out.Flush()
        }
    }
    if ($closed.IsCompleted) { exit 1 }
    $request = [pscustomobject]@{ script = $command; keys = [pscustomobject]$keys; check = $check; work = $work; mark = $null }
    if (!$admin -and !$check) { $request.mark = $m }
    $code = $null
    if (!$admin) { $code = Desktop-Command $request $closed $folder }
    if ($null -eq $code) {
        if (!$admin) {
            if ($check) {
                [Console]::Out.WriteLine("$m fallback $desktopFailure")
                [Console]::Out.Flush()
                exit 0
            }
            [Console]::Out.WriteLine("$desktopFailure Running through SSH with its account rights and mount-point guard.")
        }
        if ($request.mark -and (Is-Administrator $current)) { $request.mark = $null }
        $code = Invoke-JobCommand $request $closed $null
    }
} catch {
    [Console]::Out.WriteLine($_.Exception.Message)
    $code = 1
}
if (!$exitReported -and !$closed.IsCompleted) {
    if ($current) { Report-Exit $code } else { Send-ExitCode $code }
}
