# Run the real cleanup and drain against controlled process handles and output.
$ErrorActionPreference = 'Stop'
$source = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '../scripts/windows-command.ps1'))
$worker = $source.Split([string[]]@("`$workerSource = @'"), 2, [StringSplitOptions]::None)[1].Split(
    [string[]]@("'@`n", "'@`r`n"), 2, [StringSplitOptions]::None)[0]
. ([scriptblock]::Create($worker)) # No pipe or command to run.

Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading.Tasks;

public static class ExampleProcesses {
    public static List<int> Actions = new List<int>();
    public static bool Closed;
    static int Index, ConsolePass;
    // The original shell handle is retained. PID 20 was reused. The two
    // console orphans have lost their intermediate parents (36 and 38).
    static int[,] rows = {
        { 10, 1 }, { 20, 1 }, { 30, 20 }, { 31, 10 }, { 32, 20 }, { 33, 30 },
        { 34, 30 }, { 35, 30 }, { 37, 36 }, { 39, 38 }, { 90, 1 },
        { Process.GetCurrentProcess().Id, 90 }
    };

    public static IntPtr CreateToolhelp32Snapshot(uint flags, uint id) {
        Index = 0;
        Actions.Add(-1);
        return new IntPtr(1);
    }
    static bool Entry(IntPtr entry) {
        if (Index == rows.GetLength(0)) return false;
        int offset = IntPtr.Size == 8 ? 32 : 24;
        if (Marshal.ReadInt32(entry) != (IntPtr.Size == 8 ? 568 : 556))
            throw new InvalidOperationException();
        Marshal.WriteInt32(entry, 8, rows[Index, 0]);
        Marshal.WriteInt32(entry, offset, rows[Index++, 1]);
        return true;
    }
    public static bool Process32FirstW(IntPtr snapshot, IntPtr entry) { return Entry(entry); }
    public static bool Process32NextW(IntPtr snapshot, IntPtr entry) { return Entry(entry); }

    public static uint GetConsoleProcessList(int[] ids, uint capacity) {
        if (!Closed) throw new InvalidOperationException("The job must close first.");
        ++ConsolePass;
        int[] found = { Process.GetCurrentProcess().Id, 90, 37, 41, 42, 39 };
        Array.Copy(found, ids, found.Length);
        return ConsolePass == 1 ? 5u : 6u;
    }
    public static IntPtr OpenProcess(uint access, bool inherit, int id) {
        if (inherit || (access != 0x101001 && access != 0x1001) || id == 90 || id == Process.GetCurrentProcess().Id)
            throw new InvalidOperationException("Unexpected PID or access: " + id);
        return new IntPtr(id == 20 ? 220 : id);
    }
    public static uint WaitForSingleObject(IntPtr handle, uint timeout) {
        return handle.ToInt32() == 10 || handle.ToInt32() == 20 ? 0u : 258u;
    }
    public static bool GetProcessTimes(IntPtr handle, out long start, out long end, out long kernel, out long user) {
        int id = handle.ToInt32();
        kernel = user = 0;
        end = -1; // Undefined while a process runs.
        switch (id) {
            case 10: start = 100; end = 300; break;
            case 20: start = 200; end = 260; break;
            case 30: start = 240; break; // Child of the retained shell.
            case 31: start = 310; break; // Child of the reused root PID.
            case 32: start = 270; break; // Child of the reused shell PID.
            case 33: start = 120; break; // The recorded parent PID was reused before the snapshot.
            case 34: case 42: start = long.MaxValue; break; // PID reused since enumeration.
            case 35: case 37: case 39: start = 250; break;
            case 41: start = 175; break; // Console process started before the command.
            default: throw new InvalidOperationException("Unexpected handle: " + id);
        }
        return true;
    }
    public static bool TerminateProcess(IntPtr handle, uint code) {
        Actions.Add(handle.ToInt32());
        return true;
    }
    public static bool CloseHandle(IntPtr handle) {
        if (handle == new IntPtr(99)) { Actions.Add(99); Closed = true; }
        return true;
    }
    public static void Reset() { Actions.Clear(); Closed = false; ConsolePass = 0; }
}

public class ExamplePipe {
    public bool Printing;
    public Task<int> ReadAsync(byte[] bytes, int offset, int count) {
        if (!Printing) return new TaskCompletionSource<int>().Task;
        return Task.Delay(150).ContinueWith(_ => { bytes[offset] = 65; return 1; });
    }
}
"@

function Check-Drain($stream, [int]$min, [int]$max) {
    [ExampleProcesses]::Reset()
    $tree = @{ 10 = [IntPtr]::new(10); 20 = [IntPtr]::new(20) }
    $job = [IntPtr]::new(99)
    $child = @{ Id = 10; HasExited = $true; ExitCode = 7; StandardOutput = @{ BaseStream = $stream } }
    $output = [IO.MemoryStream]::new()
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $code = Read-CommandOutput ([ExampleProcesses]) ([ref]$job) $tree $child $tree[20] 200 @{ IsCompleted = $false } $null
    if ($code -ne 7 -or $clock.ElapsedMilliseconds -lt $min -or $clock.ElapsedMilliseconds -gt $max) {
        throw "Unexpected exit or drain time: $code after $($clock.ElapsedMilliseconds) ms"
    }
    $actions = [ExampleProcesses]::Actions.ToArray()
    if ($actions.Count -ne 7 -or $actions[0] -ne -1 -or $actions[4] -ne 99 -or
        (($actions[1..3] | Sort-Object) -join ',') -ne '20,30,35' -or
        ($actions[5..6] -join ',') -ne '37,39' -or $job -ne [IntPtr]::Zero) {
        throw "Unexpected snapshot, termination, or close: $actions"
    }
    return [Text.Encoding]::UTF8.GetString($output.ToArray())
}

# A missing intermediate parent can leave stdout open, idle or continuously printing.
if (Check-Drain ([ExamplePipe]::new()) 1800 4500) { throw 'An idle orphan printed.' }
$printing = [ExamplePipe]::new()
$printing.Printing = $true
if (!(Check-Drain $printing 4800 7500)) { throw 'The drain stopped without forwarding output.' }

$large = ((1..20000 | ForEach-Object { "example $_" }) -join "`n") + "`n"
$stream = [IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes($large))
if ((Check-Drain $stream 0 4500) -cne $large) { throw 'Buffered output was lost.' }
