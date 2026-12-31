"""End a dedicated headless account's work, not the connection doing the cleanup."""
import os
import signal
import sys
import time
from pathlib import Path


def status(pid):
    fields = dict(line.split(":", 1) for line in Path(f"/proc/{pid}/status").read_text().splitlines())
    return int(fields["PPid"]), set(map(int, fields["Uid"].split())), fields["State"].split()[0]


def stop(uid, grace):
    protected = {1}
    parent = os.getpid()
    while parent not in protected and parent > 0:
        protected.add(parent)
        parent = status(parent)[0]

    def send(sig):
        for name in os.listdir("/proc"):
            if not name.isdecimal() or int(name) in protected:
                continue
            try:
                signal_owned(int(name), uid, sig)
            except (FileNotFoundError, ProcessLookupError):
                continue

    send(signal.SIGTERM)
    time.sleep(grace)
    send(signal.SIGKILL)
    print("stopped", flush=True)


def signal_owned(pid, uid, sig):
    # Pin before checking ownership: PID reuse must never redirect a signal.
    fd = os.pidfd_open(pid)
    try:
        _, owners, state = status(pid)
        if owners == {uid} and state != "Z":
            signal.pidfd_send_signal(fd, sig)
    finally:
        os.close(fd)


if __name__ == "__main__":
    account = int(sys.argv[1])
    if account <= 0 or os.geteuid() != 0:
        sys.exit(1)
    stop(account, int(sys.argv[2]))
