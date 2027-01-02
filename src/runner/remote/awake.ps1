try {
    Add-Type -Namespace Subfloor -Name Awake -MemberDefinition '[System.Runtime.InteropServices.DllImport("kernel32.dll")] public static extern uint SetThreadExecutionState(uint flags);' -ErrorAction Stop
    [void][Subfloor.Awake]::SetThreadExecutionState(2147483649) # ES_CONTINUOUS | ES_SYSTEM_REQUIRED
} catch {}
