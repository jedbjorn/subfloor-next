"""Run by dos-win-mcp in the signed-in desktop session."""
import base64
import os
import subprocess
from pathlib import Path

# Post mouse input to our own button. Leave the user's cursor and other
# windows alone. The button's handler changes the title for the MCP picture.
program = r"""
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public class SubfloorMouse {
    [DllImport("user32.dll")]
    public static extern IntPtr SendMessage(IntPtr hwnd, uint message, IntPtr wparam, IntPtr lparam);
}
'@
$form = New-Object Windows.Forms.Form
$form.Text = 'Subfloor desktop check'
$form.StartPosition = 'CenterScreen'
$form.ShowInTaskbar = $false
$button = New-Object Windows.Forms.Button
$button.Text = 'Check'
$button.Dock = 'Fill'
$form.Controls.Add($button)
$button.Add_Click({ $form.Text = 'Subfloor desktop check passed' })
$click = New-Object Windows.Forms.Timer
$click.Interval = 250
$click.Add_Tick({
    $click.Stop()
    $pos = [IntPtr]655370
    [void][SubfloorMouse]::SendMessage($button.Handle, 0x0201, [IntPtr]1, $pos)
    [void][SubfloorMouse]::SendMessage($button.Handle, 0x0202, [IntPtr]0, $pos)
    if ($form.Text -eq 'Subfloor desktop check passed') { [Console]::WriteLine('desktop click confirmed') }
})
$close = New-Object Windows.Forms.Timer
$close.Interval = 12000
$close.Add_Tick({ $form.Close() })
$form.Add_Shown({ $click.Start(); $close.Start() })
[void]$form.ShowDialog()
$form.Dispose()
"""
powershell = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
encoded = base64.b64encode(program.encode("utf-16-le")).decode("ascii")
child = subprocess.Popen(
    [str(powershell), "-NoProfile", "-STA", "-WindowStyle", "Hidden", "-EncodedCommand", encoded],
    stdin=subprocess.DEVNULL,
    stdout=subprocess.PIPE,
    stderr=subprocess.DEVNULL,
)
try:
    if child.stdout.readline().strip() != b"desktop click confirmed":
        raise RuntimeError("The desktop test window did not receive its click.")
    print("desktop click confirmed")
finally:
    child.stdout.close()
