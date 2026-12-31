"""One catalogue for the release runner and the disposable host launcher."""
from pathlib import Path

# How a suite says that it tested nothing here (the number automake uses).
SKIPPED = 77


def skip(reason):
    """End this suite: what it needs is not on this computer."""
    print("Skipped: " + reason, flush=True)
    raise SystemExit(SKIPPED)


def listed():
    together, alone, focused = [], [], []
    group = together
    for line in Path(__file__).with_name("suites.txt").read_text().splitlines():
        name = line.partition("#")[0].strip()
        if name == "[alone]":
            group = alone
        elif name == "[focused]":
            group = focused
        elif name:
            group.append(name)
    return together, alone, focused


def flags(name):
    if name == "default":
        return []
    first, *extra = name.split()
    return ["--" + first, *extra]


def resolve(args):
    """Only integration.py has live, upgrade and partial fixture modes."""
    direct = ["live", "reviewed-upgrade", "browser-only", "native-steering",
              "native-steering --native-helpers", "native-steering --native-units",
              "browser --context", "browser --retries"]
    together, alone, focused = listed()
    for name in together + alone + focused + direct:
        if name != "pilot" and flags(name) == args:
            return name
    raise SystemExit("Unknown or incomplete integration selection: " + " ".join(args)
                     + ". See tests/suites.txt for complete selections.")
