# Subfloor sends this over the approved connection. Only the worker runs at the desktop.
# Working as the normal user prevents accidents. It is no security boundary.
$systemPS = "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe"
$current = [Security.Principal.WindowsIdentity]::GetCurrent()
$workerSource = @'
param($pipe)
$ErrorActionPreference = 'Stop'

# Windows PowerShell 5.1's Add-Type starts a compiler and writes temporary files.
# These few native signatures are emitted only in memory.
function Native-Type($name, $methods) {
    $assembly = New-Object Reflection.AssemblyName "Subfloor.$name"
    $access = [Reflection.Emit.AssemblyBuilderAccess]::Run
    $builder = [AppDomain]::CurrentDomain.DefineDynamicAssembly($assembly, $access)
    $type = $builder.DefineDynamicModule($assembly.Name).DefineType($name, 'Public')
    $dll = [Runtime.InteropServices.DllImportAttribute]
    $ctor = $dll.GetConstructor([type[]]@([string]))
    foreach ($method in $methods) {
        $entry, $library, $result, $arguments = $method
        $import = $type.DefineMethod($entry, 'Public, Static, PinvokeImpl', $result, [type[]]$arguments)
        $attribute = New-Object Reflection.Emit.CustomAttributeBuilder(
            $ctor, [object[]]@($library),
            [Reflection.FieldInfo[]]@($dll.GetField('SetLastError'), $dll.GetField('ExactSpelling')),
            [object[]]@($true, $true))
        $import.SetCustomAttribute($attribute)
        $import.SetImplementationFlags('PreserveSig')
    }
    $type.CreateType()
}

function Remove-PrivateTemp([string]$path) {
    # rd removes read-only Git objects without visiting junction targets.
    $env:SF_REMOVE_WORKSPACE = '\\?\' + $path
    try { & "$env:SystemRoot\System32\cmd.exe" /d /v:off /c 'rd /s /q "%SF_REMOVE_WORKSPACE%"' 2>$null | Out-Null }
    catch { }
    finally { Remove-Item Env:SF_REMOVE_WORKSPACE -ErrorAction SilentlyContinue }
}

function Is-Administrator($identity) {
    ([Security.Principal.WindowsPrincipal]$identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Write-OutputBytes($reply, [byte[]]$bytes, [int]$count) {
    if ($reply) {
        $reply.Write($count)
        $reply.Write($bytes, 0, $count)
        $reply.Flush()
    } else {
        $output.Write($bytes, 0, $count)
        $output.Flush()
    }
}

# Keep handles to observed descendants. Their parent PID still describes the
# relationship after a parent exits, but only within that parent's lifetime.
function Remember-Descendants($api, $tree, $ancestors) {
    $snapshotTime = [DateTime]::UtcNow.ToFileTimeUtc()
    $snapshot = $api::CreateToolhelp32Snapshot(2, 0) # TH32CS_SNAPPROCESS
    if ($snapshot -eq [IntPtr]::new(-1)) { return }

    $marshal = [Runtime.InteropServices.Marshal]
    $entry = [IntPtr]::Zero
    $children = @{}
    $parents = @{}
    try {
        # PROCESSENTRY32W widens th32DefaultHeapID on 64-bit Windows.
        $size, $parentOffset = if ([IntPtr]::Size -eq 8) { 568, 32 } else { 556, 24 }
        $entry = $marshal::AllocHGlobal($size)
        $marshal::WriteInt32($entry, $size)
        $found = $api::Process32FirstW($snapshot, $entry)
        while ($found) {
            $id = $marshal::ReadInt32($entry, 8)
            $parentId = $marshal::ReadInt32($entry, $parentOffset)
            if (!$children.ContainsKey($parentId)) {
                $children[$parentId] = [Collections.Generic.List[int]]::new()
            }
            $children[$parentId].Add($id)
            $parents[$id] = $parentId
            $found = $api::Process32NextW($snapshot, $entry)
        }
    } finally {
        if ($entry -ne [IntPtr]::Zero) { $marshal::FreeHGlobal($entry) }
        [void]$api::CloseHandle($snapshot)
    }

    for ($id = $PID; $id -and $ancestors.Add($id); $id = $parents[$id]) { }
    $pending = [Collections.Generic.Queue[int]]::new()
    foreach ($id in $tree.Keys) { $pending.Enqueue($id) }
    [long]$parentStart = 0
    [long]$parentEnd = 0
    [long]$kernel = 0
    [long]$user = 0
    while ($pending.Count) {
        $parentId = $pending.Dequeue()
        if (!$children.ContainsKey($parentId)) { continue }
        $parent = $tree[$parentId]
        $state = $api::WaitForSingleObject($parent, 0)
        if ($state -notin @(0, 258) -or
            !$api::GetProcessTimes($parent, [ref]$parentStart, [ref]$parentEnd, [ref]$kernel, [ref]$user)) {
            continue
        }
        # GetProcessTimes only defines the exit time of a signalled process.
        $last = if ($state -eq 0) { [Math]::Min($snapshotTime, $parentEnd - 1) } else { $snapshotTime }
        foreach ($id in $children[$parentId]) {
            if ($tree.ContainsKey($id)) { continue }
            $process = Open-ProcessDuring $api $id $parentStart $last 0x101001 # SYNCHRONIZE | QUERY_LIMITED_INFORMATION | TERMINATE
            if ($process -eq [IntPtr]::Zero) { continue }
            # Terminate through this handle later, even if the PID changes hands.
            $tree[$id] = $process
            $pending.Enqueue($id)
        }
    }
}

function Open-ProcessDuring($api, [int]$id, [long]$first, [long]$last, [uint32]$access) {
    $process = $api::OpenProcess($access, $false, $id)
    if ($process -eq [IntPtr]::Zero) { return $process }
    [long]$start = 0
    [long]$unused = 0
    if ($api::GetProcessTimes($process, [ref]$start, [ref]$unused, [ref]$unused, [ref]$unused) -and
        $start -ge $first -and $start -le $last) { return $process }
    [void]$api::CloseHandle($process)
    return [IntPtr]::Zero
}

function Stop-ConsoleChildren($api, [long]$shellStart, $ancestors) {
    if (!$shellStart -or !$ancestors.Contains($PID)) { return }
    # The per-command console still lists children whose parent is gone.
    $ids = New-Object int[] 64
    $seen = [Collections.Generic.HashSet[int]]::new()
    for ($pass = 0; $pass -lt 3; $pass++) {
        $cutoff = [DateTime]::UtcNow.ToFileTimeUtc()
        $count = $api::GetConsoleProcessList($ids, $ids.Length)
        if ($count -gt $ids.Length) { $ids = New-Object int[] $count; continue }
        $ended = $false
        for ($i = 0; $i -lt $count; $i++) {
            $id = $ids[$i]
            if ($ancestors.Contains($id) -or !$seen.Add($id)) { continue }
            $process = Open-ProcessDuring $api $id ($shellStart + 1) $cutoff 0x1001 # QUERY_LIMITED_INFORMATION | TERMINATE
            if ($process -eq [IntPtr]::Zero) { continue }
            try { if ($api::TerminateProcess($process, 1)) { $ended = $true } }
            finally { [void]$api::CloseHandle($process) }
        }
        if (!$ended) { break }
    }
}

function Stop-CommandTree($api, [ref]$job, $tree, [int]$rootId, [long]$shellStart) {
    $ancestors = [Collections.Generic.HashSet[int]]::new()
    try {
        # Closing the job first can erase the links to processes that left it.
        Remember-Descendants $api $tree $ancestors
        foreach ($id in $tree.Keys) {
            if ($id -ne $rootId) { [void]$api::TerminateProcess($tree[$id], 1) }
        }
    } finally {
        [void]$api::CloseHandle($job.Value)
        $job.Value = [IntPtr]::Zero
    }
    Stop-ConsoleChildren $api $shellStart $ancestors
}

function Read-CommandOutput($api, [ref]$job, $tree, $child, [IntPtr]$shell, [long]$shellStart, $closed, $reply) {
    $drain = $null
    $lastOutput = 0
    $bytes = New-Object byte[] 16384
    $stream = $child.StandardOutput.BaseStream
    $read = $stream.ReadAsync($bytes, 0, $bytes.Length)
    while ($true) {
        if ($closed.IsCompleted) { throw 'The SSH connection ended.' }
        if (!$drain) {
            # Preserve the shell's status if a background process stops cmd from exiting.
            $exitCode = $null
            [int]$shellCode = 0
            if ($child.HasExited) { $exitCode = $child.ExitCode }
            elseif ($shell -ne [IntPtr]::Zero -and $api::WaitForSingleObject($shell, 0) -eq 0 -and
                $api::GetExitCodeProcess($shell, [ref]$shellCode)) { $exitCode = $shellCode }
            if ($null -ne $exitCode) {
                Stop-CommandTree $api $job $tree $child.Id $shellStart
                $drain = [Diagnostics.Stopwatch]::StartNew()
            }
        }
        # A survivor holding stdout cannot delay the exit indefinitely.
        if ($drain -and (!$read -or $drain.ElapsedMilliseconds -ge 5000)) { return $exitCode }
        if (!$read) { [void]$child.WaitForExit(100); continue }
        if (!$read.Wait(100)) {
            if ($drain -and $drain.ElapsedMilliseconds - $lastOutput -ge 2000) { return $exitCode }
            continue
        }
        $count = $read.GetAwaiter().GetResult()
        $read = $null
        if ($count) {
            Write-OutputBytes $reply $bytes $count
            if ($drain) { $lastOutput = $drain.ElapsedMilliseconds }
            $read = $stream.ReadAsync($bytes, 0, $bytes.Length)
        }
    }
}

function Invoke-JobCommand($request, $closed, $reply) {
    $time = [long].MakeByRefType()
    $api = Native-Type 'CommandJob' @(
        @('CreateJobObjectW', 'kernel32.dll', [IntPtr], @([IntPtr], [IntPtr])),
        @('SetInformationJobObject', 'kernel32.dll', [bool], @([IntPtr], [int], [byte[]], [uint32])),
        @('AssignProcessToJobObject', 'kernel32.dll', [bool], @([IntPtr], [IntPtr])),
        @('GetConsoleProcessList', 'kernel32.dll', [uint32], @([int[]], [uint32])),
        @('GetExitCodeProcess', 'kernel32.dll', [bool], @([IntPtr], [int].MakeByRefType())),
        @('CreateToolhelp32Snapshot', 'kernel32.dll', [IntPtr], @([uint32], [uint32])),
        @('Process32FirstW', 'kernel32.dll', [bool], @([IntPtr], [IntPtr])),
        @('Process32NextW', 'kernel32.dll', [bool], @([IntPtr], [IntPtr])),
        @('OpenProcess', 'kernel32.dll', [IntPtr], @([uint32], [bool], [int])),
        @('GetProcessTimes', 'kernel32.dll', [bool], @([IntPtr], $time, $time, $time, $time)),
        @('WaitForSingleObject', 'kernel32.dll', [uint32], @([IntPtr], [uint32])),
        @('TerminateProcess', 'kernel32.dll', [bool], @([IntPtr], [uint32])),
        @('CloseHandle', 'kernel32.dll', [bool], @([IntPtr])),
        @('SetThreadExecutionState', 'kernel32.dll', [uint32], @([uint32])))
    [void]$api::SetThreadExecutionState(2147483649)
    $job = $api::CreateJobObjectW([IntPtr]::Zero, [IntPtr]::Zero)
    if ($job -eq [IntPtr]::Zero) {
        throw [ComponentModel.Win32Exception]::new([Runtime.InteropServices.Marshal]::GetLastWin32Error())
    }
    [long]$shellStart = 0
    $child = $null
    $rootId = 0
    $tree = @{}
    try {
        # JOBOBJECT_EXTENDED_LIMIT_INFORMATION. LimitFlags is at byte 16 on both architectures.
        $limits = New-Object byte[] $(if ([IntPtr]::Size -eq 8) { 144 } else { 112 })
        $limits[17] = 0x20 # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        if (!$api::SetInformationJobObject($job, 9, $limits, $limits.Length)) {
            throw [ComponentModel.Win32Exception]::new([Runtime.InteropServices.Marshal]::GetLastWin32Error())
        }
        if ($request.check) {
            # A saved check needs a workspace for the actual candidate, not for launching PowerShell.
            $tmp = Join-Path $env:USERPROFILE ('.sf\w-' + [Guid]::NewGuid().ToString('N').Substring(0, 8))
            $script:privateWorkspace = $tmp
            [void][IO.Directory]::CreateDirectory($tmp)
            $stamp = [Diagnostics.Process]::GetCurrentProcess().StartTime.ToUniversalTime().ToFileTimeUtc()
            [IO.File]::WriteAllText((Join-Path $tmp '.owner'), "$PID-$stamp")
            $env:TMP = $env:TEMP = $env:TMPDIR = $tmp
        }
        $env:NO_COLOR = '1'
        $env:GIT_TERMINAL_PROMPT = '0'
        $env:GCM_INTERACTIVE = 'never'
        if ($request.work) {
            $count = [int]$env:GIT_CONFIG_COUNT
            [Environment]::SetEnvironmentVariable("GIT_CONFIG_KEY_$count", 'safe.directory', 'Process')
            [Environment]::SetEnvironmentVariable("GIT_CONFIG_VALUE_$count", ($env:USERPROFILE.Replace('\','/') + '/work/' + $request.work), 'Process')
            $env:GIT_CONFIG_COUNT = [string]($count + 1)
        }
        foreach ($item in $request.keys.PSObject.Properties) {
            if ($item.Name -cnotmatch '^SF_TEST_KEY_[A-Z0-9_]+$') { throw 'Invalid key name.' }
            [Environment]::SetEnvironmentVariable($item.Name, $item.Value, 'Process')
        }
        $shell = "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe"
        foreach ($folder in $env:PATH.Split(';')) {
            if (![IO.Path]::IsPathRooted($folder.Trim('"'))) { continue }
            $candidate = [IO.Path]::Combine($folder.Trim('"'), 'pwsh.exe')
            if ([IO.File]::Exists($candidate)) { $shell = $candidate; break }
        }
        $env:SF_TASK_SHELL = $shell
        $env:SF_TASK_MARK = $request.mark
        $start = New-Object Diagnostics.ProcessStartInfo
        $start.FileName = "$env:SystemRoot\System32\cmd.exe"
        # Keep the native stdout/stderr merge and console code page used by -File.
        # The command shell waits for the entire input; a closed, empty input cannot run a command.
        # Dot-source at the top level, outside the parse catch, to match -File.
        $launch = @(
            '[Console]::WriteLine(''ready '' + $PID + '' '' + [Diagnostics.Process]::GetCurrentProcess().StartTime.ToFileTimeUtc()); [Console]::Out.Flush();'
            '$__SubfloorInput = -join $input; if (!$__SubfloorInput) { exit 1 };'
            'try { $__SubfloorCommand = [scriptblock]::Create([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($__SubfloorInput))) } catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 };'
            '$global:__SubfloorMarker = $env:SF_TASK_MARK; Remove-Item Env:SF_TASK_MARK,Env:SF_TASK_SHELL -ErrorAction SilentlyContinue; $Error.Clear();'
            'if ($global:__SubfloorMarker) { [void](Register-EngineEvent PowerShell.Exiting -SupportEvent -Action {'
            '    foreach ($__SubfloorError in $global:Error) {'
            '        if ($__SubfloorError.Exception -is [UnauthorizedAccessException] -or $__SubfloorError.FullyQualifiedErrorId -like ''UnauthorizedAccess*'' -or $__SubfloorError.CategoryInfo.Category -eq [Management.Automation.ErrorCategory]::PermissionDenied) {'
            '            [Console]::WriteLine([string][char]10 + $global:__SubfloorMarker + '' permission''); break'
            '        }'
            '    }'
            '}) };'
            '. $__SubfloorCommand; exit 0'
        ) -join ' '
        $start.Arguments = '/d /v:off /s /c "set /p "SF_TASK_GO=" && (chcp 65001 >NUL & "%SF_TASK_SHELL%" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "' + $launch + '" 2>&1)"'
        $start.WorkingDirectory = $env:USERPROFILE
        $start.UseShellExecute = $false
        $start.RedirectStandardInput = $true
        $start.RedirectStandardOutput = $true
        $child = [Diagnostics.Process]::Start($start)
        $rootId = $child.Id
        $tree[$rootId] = $child.Handle
        if (!$api::AssignProcessToJobObject($job, $tree[$rootId])) {
            throw [ComponentModel.Win32Exception]::new([Runtime.InteropServices.Marshal]::GetLastWin32Error())
        }
        if ($closed.IsCompleted) { throw 'The SSH connection ended.' }
        # Assign cmd to the job before releasing its gate. PowerShell answers
        # only when it has taken over stdin and can be remembered before user code.
        $child.StandardInput.WriteLine('go')
        $child.StandardInput.Flush()
        $gate = $child.StandardOutput.ReadLineAsync()
        while (!$gate.Wait(100)) {
            if ($closed.IsCompleted) { throw 'The SSH connection ended.' }
        }
        if ($gate.Result -cnotmatch '^ready ([0-9]+) ([0-9]+)$') { throw 'The command shell did not open its input.' }
        $shellPid = [int]$Matches[1]
        $shellStart = [long]$Matches[2]
        $shellHandle = Open-ProcessDuring $api $shellPid $shellStart $shellStart 0x101001
        if ($shellHandle -ne [IntPtr]::Zero) { $tree[$shellPid] = $shellHandle }
        $script = $request.script + "`n" + 'if ($LASTEXITCODE) { exit $LASTEXITCODE }'
        $data = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($script))
        # Wait on the connection while writing as well as while reading output.
        $sent = $child.StandardInput.WriteLineAsync([regex]::Replace($data, '.{1000}', '$0' + "`n"))
        while (!$sent.Wait(100)) {
            if ($closed.IsCompleted) { throw 'The SSH connection ended.' }
        }
        $child.StandardInput.Close()

        return Read-CommandOutput $api ([ref]$job) $tree $child $shellHandle $shellStart $closed $reply
    } finally {
        try {
            if ($job -ne [IntPtr]::Zero) { Stop-CommandTree $api ([ref]$job) $tree $rootId $shellStart }
        } finally {
            foreach ($id in $tree.Keys) {
                if ($id -ne $rootId) { [void]$api::CloseHandle($tree[$id]) }
            }
            if ($child) {
                if (!$child.HasExited) { try { $child.Kill() } catch { } }
                $child.WaitForExit()
                $child.Dispose()
            }
        }
    }
}

if ($pipe) {
    $reply = New-Object IO.BinaryWriter($pipe)
    $inputData = New-Object IO.BinaryReader($pipe)
    $ready = $false
    $acknowledged = $false
    $closed = $null
    $script:privateWorkspace = $null
    try {
        if (Is-Administrator ([Security.Principal.WindowsIdentity]::GetCurrent())) {
            throw 'The desktop task started with admin rights.'
        }
        $ready = $true
        $reply.Write([byte]1)
        $reply.Flush()
        $request = ConvertFrom-Json ($inputData.ReadString())
        $closed = $pipe.ReadAsync((New-Object byte[] 1), 0, 1)
        $code = Invoke-JobCommand $request $closed $reply
        $reply.Write([int]0)
        $reply.Write([int]$code)
        $reply.Flush()
        # The controller acknowledges that it removed the task. Until then, a
        # lost pipe leaves deletion to this worker.
        $acknowledged = $closed.Wait(5000) -and $closed.Result -eq 1
    } catch {
        try {
            $message = $_.Exception.Message
            if ($ready) {
                $detail = [Text.Encoding]::UTF8.GetBytes($message + "`n")
                for ($at = 0; $at -lt $detail.Length; $at += 16384) {
                    $count = [Math]::Min(16384, $detail.Length - $at)
                    $reply.Write([int]$count)
                    $reply.Write($detail, $at, $count)
                }
                $reply.Write([int]0)
                $reply.Write([int]1)
            } else {
                $reply.Write([byte]0)
                $reply.Write([string]$message)
            }
            $reply.Flush()
            $acknowledged = $null -ne $closed -and $closed.Wait(5000) -and $closed.Result -eq 1
        } catch { }
    } finally {
        if ($privateWorkspace) { Remove-PrivateTemp $privateWorkspace }
        if (!$acknowledged) {
            try {
                $service = New-Object -ComObject 'Schedule.Service'
                $service.Connect()
                $service.GetFolder('\').DeleteTask($taskName, 0)
            } catch { }
        }
        $pipe.Dispose()
    }
}
'@
. ([ScriptBlock]::Create($workerSource))

function Write-BoxDiagnostic([string]$message) {
    [Console]::Error.WriteLine('Subfloor box setup: ' + ($message -replace '[\r\n]+', ' '))
}

function Repair-ProfileAccess {
    $root = Join-Path $env:USERPROFILE '.sf'
    [void][IO.Directory]::CreateDirectory($root)
    if ([IO.File]::GetAttributes($root) -band [IO.FileAttributes]::ReparsePoint) {
        throw 'The Subfloor folder is a link.'
    }
    $stamp = Join-Path $root "access-v4-$($current.User.Value)"
    if ([IO.File]::Exists($stamp)) { return }

    # Fix the folders older installs could create with protected ACLs.
    # Inheritance reaches their contents without enumerating the tree.
    function Plain-Folder([string]$path) {
        try { $item = Get-Item -LiteralPath $path -Force -ErrorAction Stop }
        catch [Management.Automation.ItemNotFoundException] { return }
        if ($item.PSIsContainer -and !($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            return $item
        }
    }
    function Grant([string]$path) {
        $ErrorActionPreference = 'Continue'
        try {
            $folder = Plain-Folder $path
            if ($folder) {
                $global:LASTEXITCODE = $null
                $detail = & "$env:SystemRoot\System32\icacls.exe" $folder.FullName /grant "*$($current.User.Value):(OI)(CI)M" /L /Q 2>&1
                if ($LASTEXITCODE -ne 0) { throw "Could not update access to $($folder.FullName). $($detail -join ' ')" }
            }
        } catch {
            $failures.Add(($_.Exception.Message -replace '[\r\n]+', ' '))
        }
    }
    $failures = [Collections.Generic.List[string]]::new()
    Grant $root
    $files = Plain-Folder (Join-Path $env:USERPROFILE '.sf-tests')
    if ($files) {
        foreach ($project in (Get-ChildItem -LiteralPath $files.FullName -Directory -ErrorAction SilentlyContinue)) {
            if ($project.Name -cmatch '^[a-f0-9]{8}$' -and !($project.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                Grant (Join-Path $project.FullName 's')
                Grant (Join-Path $project.FullName 'files')
            }
        }
    }
    $config = Plain-Folder (Join-Path $env:USERPROFILE '.config')
    if ($config) {
        $pair = Plain-Folder (Join-Path $config.FullName 'subfloor-next')
        if ($pair) {
            Grant $pair.FullName
            $components = Plain-Folder (Join-Path $pair.FullName 'components')
            if ($components) {
                Grant (Join-Path $components.FullName 'browser')
                Grant (Join-Path $components.FullName 'project-browsers')
            }
        }
    }
    if ($failures.Count) {
        foreach ($failure in $failures) { Write-BoxDiagnostic $failure }
        return
    }
    try { [IO.File]::Open($stamp, [IO.FileMode]::CreateNew).Dispose() }
    catch [IO.IOException] { if (![IO.File]::Exists($stamp)) { throw } }
}

function Scheduler {
    if (!$script:taskService) {
        $script:taskService = New-Object -ComObject 'Schedule.Service'
        $script:taskService.Connect()
    }
    $script:taskService
}

function Signed-In {
    $out = [IntPtr].MakeByRefType()
    $length = [int].MakeByRefType()
    $api = Native-Type 'DesktopSession' @(
        @('WTSEnumerateSessionsW', 'wtsapi32.dll', [bool], @([IntPtr], [int], [int], $out, $length)),
        @('WTSQuerySessionInformationW', 'wtsapi32.dll', [bool], @([IntPtr], [int], [int], $out, $length)),
        @('WTSFreeMemory', 'wtsapi32.dll', [void], @([IntPtr])))
    $list = [IntPtr]::Zero
    $count = 0
    if (!$api::WTSEnumerateSessionsW([IntPtr]::Zero, 0, 1, [ref]$list, [ref]$count)) { return $true }
    function Session-Text([int]$id, [int]$field) {
        $ptr = [IntPtr]::Zero
        $bytes = 0
        if (!$api::WTSQuerySessionInformationW([IntPtr]::Zero, $id, $field, [ref]$ptr, [ref]$bytes)) { return $null }
        try { [Runtime.InteropServices.Marshal]::PtrToStringUni($ptr) }
        finally { $api::WTSFreeMemory($ptr) }
    }
    try {
        $size = 3 * [IntPtr]::Size
        $unknown = $false
        for ($i = 0; $i -lt $count; $i++) {
            $entry = [IntPtr]::Add($list, $i * $size)
            $id = [Runtime.InteropServices.Marshal]::ReadInt32($entry)
            if (!$id -or [Runtime.InteropServices.Marshal]::ReadInt32($entry, 2 * [IntPtr]::Size) -gt 4) { continue }
            $user = Session-Text $id 5 # WTSUserName
            if ($null -eq $user) { $unknown = $true; continue }
            if (!$user) { continue }
            $domain = Session-Text $id 7 # WTSDomainName
            if ($null -eq $domain) { $unknown = $true; continue }
            if ($current.Name -ieq "$domain\$user") { return $true }
            try {
                $sid = [Security.Principal.NTAccount]::new($domain, $user).Translate([Security.Principal.SecurityIdentifier])
                if ($sid -eq $current.User) { return $true }
            } catch { $unknown = $true }
        }
        # If WTS couldn't answer, let Scheduler try rather than ruling out a desktop.
        return $unknown
    } finally { $api::WTSFreeMemory($list) }
}

function Owner-Gone([int]$id, [long]$stamp) {
    $owner = Get-Process -Id $id -ErrorAction SilentlyContinue
    !$owner -or $owner.StartTime.ToUniversalTime().ToFileTimeUtc() -ne $stamp
}

function Prepare-Checkout {
    Repair-ProfileAccess
    $scheduler = Scheduler
    $folder = $scheduler.GetFolder('\')
    $prefix = [regex]::Escape("Subfloor-Command-$($current.User.Value)-")
    foreach ($old in $folder.GetTasks(0)) {
        if ($old.Name -cmatch ("^" + $prefix + '([0-9]+)-([0-9]+)-[a-f0-9]{32}$') -and
            (Owner-Gone $Matches[1] $Matches[2])) {
            try { $old.Stop(0) } catch { }
            try { $folder.DeleteTask($old.Name, 0) } catch { }
        }
    }

    # Recover the workspace from a lost saved check.
    $root = Join-Path $env:USERPROFILE '.sf'
    foreach ($old in (Get-ChildItem -LiteralPath $root -Directory -Filter 'w-*')) {
        if ($old.Name -cnotmatch '^w-[0-9a-f]{8}$' -or ($old.Attributes -band [IO.FileAttributes]::ReparsePoint)) { continue }
        $owner = Get-Item -LiteralPath (Join-Path $old.FullName '.owner') -Force -ErrorAction SilentlyContinue
        if ($owner -and !$owner.PSIsContainer -and $owner.Length -le 40 -and
            !($owner.Attributes -band [IO.FileAttributes]::ReparsePoint) -and
            [IO.File]::ReadAllText($owner.FullName) -match '^([0-9]+)-([0-9]+)$' -and
            (Owner-Gone $Matches[1] $Matches[2])) {
            Remove-PrivateTemp $old.FullName
        }
    }
    return $folder
}

function Start-Failure($errorRecord) {
    $cause = $errorRecord.Exception
    while ($cause.InnerException) { $cause = $cause.InnerException }
    if (('{0:X8}' -f $cause.HResult) -in @('80041320', '80070520')) {
        return 'The account is not signed in at the desktop.'
    }
    $detail = ($cause.Message -replace '[\r\n]+', ' ').Trim()
    return "The limited desktop task could not start. $detail"
}

function Desktop-Command($request, $closed, $folder) {
    $stamp = [Diagnostics.Process]::GetCurrentProcess().StartTime.ToUniversalTime().ToFileTimeUtc()
    $name = "Subfloor-Command-$($current.User.Value)-$PID-$stamp-$([Guid]::NewGuid().ToString('N'))"
    $pipe = $null
    $task = $null
    $released = $false
    $handed = $false
    try {
        try {
            if (!(Signed-In)) {
                $script:desktopFailure = 'The account is not signed in at the desktop.'
                return $null
            }
            $acl = New-Object IO.Pipes.PipeSecurity
            $acl.SetSecurityDescriptorSddlForm("D:P(A;;GA;;;$($current.User.Value))")
            $pipe = New-Object IO.Pipes.NamedPipeServerStream($name, [IO.Pipes.PipeDirection]::InOut, 1,
                [IO.Pipes.PipeTransmissionMode]::Byte, [IO.Pipes.PipeOptions]::Asynchronous, 65536, 65536, $acl)
            $scheduler = Scheduler
            if (!$folder) { $folder = $scheduler.GetFolder('\') }
            $definition = $scheduler.NewTask(0)
            $definition.RegistrationInfo.Description = 'Subfloor runs one command as the signed-in user.'
            $definition.Principal.UserId = $current.Name
            $definition.Principal.LogonType = 3 # Interactive
            $definition.Principal.RunLevel = 0 # Limited
            $definition.Settings.DisallowStartIfOnBatteries = $false
            $definition.Settings.StopIfGoingOnBatteries = $false
            $definition.Settings.ExecutionTimeLimit = 'PT0S'
            $definition.Settings.Priority = 5
            $action = $definition.Actions.Create(0)
            $action.Path = "$env:SystemRoot\System32\conhost.exe"
            # The only data in the action is the pipe name. The source follows a length line.
            $boot = '$taskName=''{0}''; $ErrorActionPreference=''Stop''; try {{ $p=[IO.Pipes.NamedPipeClientStream]::new(''.'',$taskName,''InOut'',''Asynchronous'',''Identification''); $p.Connect(5000) }} catch {{ exit 61 }}; try {{ $r=[IO.StreamReader]::new($p); $b=[char[]]::new([int]$r.ReadLine()); if ($r.ReadBlock($b,0,$b.Length) -ne $b.Length) {{ exit 62 }} }} catch {{ exit 62 }}; & ([scriptblock]::Create(-join $b)) $p'
            $action.Arguments = "--headless `"$systemPS`" -NoProfile -NonInteractive -Command `"$($boot -f $name)`""
            # Allow the account's limited token to remove its own task on disconnect.
            $sddl = "D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;GRGXSD;;;$($current.User.Value))"
            $task = $folder.RegisterTaskDefinition($name, $definition, 2, $current.Name, $null, 3, $sddl)
            $connected = $pipe.BeginWaitForConnection($null, $null)
            [void]$task.Run($null)
            $deadline = [Diagnostics.Stopwatch]::StartNew()
            while (!$connected.AsyncWaitHandle.WaitOne(200)) {
                if ($closed.IsCompleted) { throw 'The SSH connection ended.' }
                if ($deadline.ElapsedMilliseconds -lt 8000) { continue }
                $result = [long]$task.LastTaskResult -band 4294967295L
                $script:desktopFailure = switch ($result) {
                    0 { 'The limited desktop task never opened its pipe. Task Scheduler reported no launch error.' }
                    61 { 'The limited desktop task could not open its named pipe.' }
                    2147750688 { 'The account is not signed in at the desktop.' } # 0x80041320
                    2147943712 { 'The account is not signed in at the desktop.' } # 0x80070520
                    default { 'The limited desktop task never opened its pipe. Task Scheduler reported 0x{0:X8}.' -f $result }
                }
                return $null
            }
            $pipe.EndWaitForConnection($connected)
            $source = [Text.Encoding]::UTF8.GetBytes("$($workerSource.Length)`n$workerSource")
            $pipe.Write($source, 0, $source.Length)
            $pipe.Flush()
            $ready = New-Object byte[] 1
            $read = $pipe.ReadAsync($ready, 0, 1)
            if (!$read.Wait(5000) -or $read.Result -ne 1) {
                $script:desktopFailure = 'The limited desktop task connected but did not accept the worker script.'
                return $null
            }
            if ($ready[0] -eq 0) {
                $script:desktopFailure = (New-Object IO.BinaryReader($pipe)).ReadString() -replace '[\r\n]+', ' '
                return $null
            }
        } catch {
            $script:desktopFailure = Start-Failure $_
            return $null
        }

        # The worker may start after this write. A subsequent error must not retry it.
        $send = New-Object IO.BinaryWriter($pipe)
        $handed = $true
        $send.Write([string](ConvertTo-Json -InputObject $request -Compress -Depth 4))
        $send.Flush()
        $integer = New-Object byte[] 4
        function Receive([byte[]]$bytes, [int]$size) {
            $at = 0
            while ($at -lt $size) {
                $next = $pipe.ReadAsync($bytes, $at, $size - $at)
                while (!$next.Wait(100)) {
                    if ($closed.IsCompleted) { throw 'The SSH connection ended.' }
                }
                if ($closed.IsCompleted) { throw 'The SSH connection ended.' }
                $n = $next.GetAwaiter().GetResult()
                if (!$n) { throw 'The desktop task ended before reporting its exit code.' }
                $at += $n
            }
        }
        $buf = New-Object byte[] 16384
        while ($true) {
            Receive $integer 4
            $n = [BitConverter]::ToInt32($integer, 0)
            if ($n -eq 0) { break }
            if ($n -lt 0 -or $n -gt $buf.Length) { throw 'Invalid desktop task output.' }
            Receive $buf $n
            Write-OutputBytes $null $buf $n
        }
        Receive $integer 4
        $code = [BitConverter]::ToInt32($integer, 0)
        $script:ranLimited = $true
        Report-Exit $code
        return $code
    } finally {
        if ($task -and $script:ranLimited) {
            try {
                $folder.DeleteTask($name, 0)
                $released = $true
                $pipe.WriteByte(1)
                $pipe.Flush()
            } catch { }
        }
        if ($task -and !$released -and !$handed) {
            try { $task.Stop(0) } catch { }
            try { $folder.DeleteTask($name, 0) } catch { }
        }
        if ($pipe) { $pipe.Dispose() }
    }
}
