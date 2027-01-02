"""Record or compare process identities from the sample checkout."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

LEFTOVERS = 3


WINDOWS_PROCESSES = """
$ErrorActionPreference = 'Stop'
$user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
$owned = @{}
Get-Process -IncludeUserName | Where-Object UserName -eq $user | ForEach-Object { $owned[$_.Id] = $true }
$rows = @(Get-CimInstance Win32_Process | Where-Object CreationDate | ForEach-Object {
    @{ pid = [int]$_.ProcessId; parent = [int]$_.ParentProcessId; owned = $owned.ContainsKey([int]$_.ProcessId);
       start = $_.CreationDate.ToFileTimeUtc(); name = $_.Name; args = [string]$_.CommandLine }
})
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
[Console]::WriteLine((ConvertTo-Json -Compress -InputObject $rows))
"""


def processes(platform):
    if platform == "windows":
        output = subprocess.check_output(["powershell.exe", "-NoProfile", "-NonInteractive", "-Command",
                                          WINDOWS_PROCESSES], encoding="utf-8")
        return {row.pop("pid"): row for row in json.loads(output)}
    table = subprocess.check_output(
        ["ps", "-axww", "-o", "pid=PID", "-o", "ppid=PPID", "-o", "uid=UID",
         "-o", "lstart=START", "-o", "comm=NAME", "-o", "args=ARGS"],
        env=dict(os.environ, LC_ALL="C"), text=True, errors="replace",
    ).splitlines()
    name, args = (table[0].index(column) for column in ("NAME", "ARGS"))
    rows = {}
    for line in table[1:]:
        pid, parent, uid, start = line[:name].split(maxsplit=3)
        executable = line[name:args].strip()
        rows[int(pid)] = dict(parent=int(parent), owned=int(uid) == os.getuid(),
                              start=time.strptime(start.strip(), "%a %b %d %H:%M:%S %Y"),
                              name=Path(executable).name, executable=executable, args=line[args:].strip())
    return rows


def windows_line(command, expected):
    exe, tail = expected.split(" ", 1)
    return re.search(r'(?i:(?:^|[\\/\s"])' + re.escape(exe) + r'(?:\.exe)?)"?\s+'
                     + re.escape(tail) + r'"*\s*$', command)


def systemd_service(pid):
    try:
        return Path(f"/proc/{pid}/cgroup").read_text()
    except OSError:
        return ""


def remaining(rows, before, platform, own, inspector, marker, cgroup=systemd_service):
    def parent(pid):
        row = rows[pid]
        p = row["parent"]
        return p if p in rows and rows[p]["start"] <= row["start"] else 0

    def lineage(pid):
        seen = set()
        while pid in rows and pid not in seen:
            seen.add(pid)
            yield pid
            pid = parent(pid)

    skip = {p for pid in inspector for p in lineage(pid)}
    connections = set(inspector)
    for pid, row in rows.items():
        command = row["args"]
        if platform == "windows":
            if any(windows_line(command, line) for line in own):
                connections.add(pid)
        elif platform == "macos":
            watch, cat = own
            if re.fullmatch(re.escape(watch) + r" \d+", command):
                connections.add(pid)
                target = int(command.rsplit(" ", 1)[1])
                if rows.get(target, {}).get("args") == cat:
                    connections.add(target)
        # Exclude the inspector's POSIX launcher and its stdin watcher.
        if (platform != "windows" and marker and pid in skip
                and f" sf SF-{marker}" in command):
            connections.add(pid)

    user_unit = re.compile(rf"/user@{os.getuid()}\.service/(?:[^/\n]+/)*?([^/\n]+\.service)(?:/|$)", re.M) if platform == "linux" else None
    own_units = {unit[1] for pid in inspector if user_unit and (unit := user_unit.search(cgroup(pid)))}

    for pid, row in rows.items():
        if not row["owned"] or (pid, row["start"]) in before or pid in skip:
            continue
        if connections.intersection(lineage(pid)):
            continue
        if platform == "windows" and rows.get(parent(pid), {}).get("name", "").lower() == "svchost.exe":
            continue
        if platform == "macos" and any(path.startswith(("/System/", "/usr/libexec/"))
                                       for path in (row.get("executable", ""), row["args"].lstrip('"'))):
            continue
        if user_unit and (unit := user_unit.search(cgroup(pid))) and unit[1] not in own_units:
            continue
        yield pid, row["name"], row["args"]


def main(mode):
    config = json.loads(Path(__file__).with_name("box-proof-connections.json").read_text(encoding="utf-8"))
    platform = config["platform"]
    rows = processes(platform)
    path = Path(tempfile.gettempdir()) / config["baseline"]
    # The baseline contains process identities only. Command lines can contain keys.
    if mode == "before":
        with path.open("x", encoding="utf-8") as out:
            json.dump([(pid, row["start"]) for pid, row in rows.items() if row["owned"]], out)
        return 0
    before = {(pid, tuple(start) if isinstance(start, list) else start)
              for pid, start in json.loads(path.read_text(encoding="utf-8"))}
    path.unlink()
    leaks = list(remaining(rows, before, platform, config["connections"],
                           {os.getpid()}, os.environ.get("SF_COMMAND")))
    # Send the raw command line through the usual machine-output key scrubber.
    for pid, name, command in leaks:
        print(f"Process {pid} {name}\n{command}")
    return LEFTOVERS if leaks else 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main(*sys.argv[1:]))
