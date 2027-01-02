#!/usr/bin/python3 -I
"""BSD behavior for guest shell calls in the Mac fixtures."""
import os
from pathlib import Path
import re
import sys

tool = Path(sys.argv[0]).name
args = sys.argv[1:]


def reject(message):
    print(f"{tool}: {message}", file=sys.stderr)
    sys.exit(2)


if tool == "uname":
    if not args or args == ["-s"]:
        print("Darwin")
    elif args == ["-m"]:
        print("arm64")
    else:
        reject("unexpected Darwin uname flags")
elif tool == "sysctl":
    if args == ["-n", "hw.memsize"]:
        print(16 * 1024**3)
    else:
        reject("unknown example Mac sysctl")
elif tool == "defaults":
    if args == ["read", "/Library/Preferences/com.apple.loginwindow", "autoLoginUser"]:
        print(os.environ["USER"])
    else:
        reject("unknown example Mac preference")
elif tool == "awk":
    # GNU awk accepts an unescaped slash in a bracket expression. BSD awk
    # sees the end of the regex literal and rejects the program.
    if any(re.search(r"/\[[^\]\n]*(?<!\\)/", arg) for arg in args):
        reject("nonterminated character class")
    os.execv("/usr/bin/awk", ["awk", "--posix", *args])
elif tool == "sed":
    if "-i" in args:
        at = args.index("-i")
        if args[at + 1:at + 2] != [""]:
            reject("-i needs a backup suffix argument")
        args.pop(at + 1)
    if any(arg.startswith("--") for arg in args):
        reject("unsupported option")
    os.execv("/usr/bin/sed", ["sed", *args])
elif tool == "stat":
    if args == ["-f", "%Su", "/dev/console"]:
        print(os.environ["USER"])
    else:
        reject("expected BSD stat -f format")
else:
    bad = {"find": {"-printf", "-fprintf"}, "readlink": {"-f"}, "date": {"-d"}, "xargs": {"-r"}}
    if set(args) & bad.get(tool, set()):
        reject("GNU-only option")
    if tool == "mktemp" and not args:
        reject("a template is required")
    if tool in {"timeout", "truncate", "flock"}:
        reject("command not found on a stock Mac")
    os.execv("/usr/bin/" + tool, [tool, *args])
