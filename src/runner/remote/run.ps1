$m = 'MARKER'
$r = New-Object IO.StreamReader([Console]::OpenStandardInput(), (New-Object Text.UTF8Encoding $false))
[Console]::Out.WriteLine("$m start")
[Console]::Out.Flush()
$c = New-Object Text.StringBuilder
while ($true) { $l = $r.ReadLine(); if ($l -eq $null) { exit 1 }; if ($l -ceq $m) { break }; [void]$c.AppendLine($l) }
$f = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid().ToString() + '.ps1')
[IO.File]::WriteAllText($f, $c.ToString() + 'if ($LASTEXITCODE) { exit $LASTEXITCODE }', (New-Object Text.UTF8Encoding $true))
$e = (Get-Command pwsh, powershell -ErrorAction SilentlyContinue | Select-Object -First 1).Source
$env:NO_COLOR = '1'
$h = $PID
do { $o = Get-CimInstance Win32_Process -Filter "ProcessId=$h"; $h = $o.ParentProcessId } while ($h -and $o.Name -ne 'sshd.exe')
$h = $o.ProcessId
# The child inherits the SSH user's full environment. Keep UseShellExecute off.
$i = New-Object Diagnostics.ProcessStartInfo 'cmd.exe', ('/d /s /c "chcp 65001 >NUL & "' + $e + '" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + $f + '" 2>&1 <NUL"')
$i.UseShellExecute = $false
$p = [Diagnostics.Process]::Start($i)
while (-not $p.WaitForExit(250)) { if (-not (Get-Process -Id $h -ErrorAction SilentlyContinue)) { & taskkill.exe /T /F /PID $p.Id | Out-Null } }
Remove-Item -LiteralPath $f -ErrorAction SilentlyContinue
[Console]::Out.WriteLine("`n$m $($p.ExitCode)")
