"""What a harness stand-in does for tests/leftovers.py. "LEAVE:ARG MODE" starts
sleepers that nothing waits for, three of them in a session of their own and
two of those below an ended parent, then ends, waits, works or dies."""
import os
import re
import subprocess
import time


def leave(prompt):
    found = re.findall(r"LEAVE:([0-9.]+) ([a-z]+)", prompt)
    if not found or "Look at what is already done" in prompt:
        return  # Nothing to do, or going on after a restart.
    arg, mode = found[-1]
    subprocess.Popen(["/bin/sh", "-c", f"sleep {arg} & setsid sleep {arg} & (setsid sh -c 'sleep {arg} & sleep {arg}' &)"],
                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    # Long enough for a busy machine to see all four before a turn that ends.
    time.sleep(1.5 if mode == "ends" else .5)
    if mode == "stays":
        time.sleep(120)
    if mode == "pauses":
        time.sleep(4.5)
    if mode == "works":
        until = time.monotonic() + 4.5
        while time.monotonic() < until:
            pass
    if mode == "dies":
        os._exit(3)
