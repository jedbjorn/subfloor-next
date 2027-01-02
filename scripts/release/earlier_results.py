"""What each suite did in this try of a release, and which results of the last try still hold.

The app names two folders (docs/delivery.md, Make a release). RELEASE_RESULTS takes
what this step leaves for a next try. RELEASE_EARLIER has what the last try left, with
`changed`: the files that differ between its commit and this one. Without them, as by
hand, everything runs and nothing is written.

An earlier pass holds while the app is the same and nothing the suite used changed.
Every doubt means that the suite runs again: a wrong "passed" is worse.
"""
import ast
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import threading

from run_side_by_side import ROOT

FILE = "suites.jsonl"
# A change here is no change of the app. Everything else is: then every suite runs.
APART = ("tests/", "docs/", "scripts/release/")
# Markdown is documentation, except where the app is built from it.
BUILT_IN = ("src/", "skills/", "web/")
# Every suite goes through these and through the stand-ins (fixture*), so a change in one runs
# all. They name every suite, so what they name says nothing about one of them.
RUNNER = ("tests/integration.py", "tests/suites.py", "scripts/release/test-all",
          "scripts/release/run_side_by_side.py", "scripts/release/earlier_results.py")
LIST = "tests/suites.txt"
# The unit tests are built from these folders, and name what else they read.
UNITS = {"host-unit": ["src"], "desktop-unit": ["desktop"], "web-unit": ["web"],
         "runner-unit": ["scripts/release/test_run_side_by_side.py"],
         "mac-bench-unit": ["tests/mac_bench.py", "scripts/mac-bench"]}
MADE = {"node_modules", "target", "dist", "__pycache__"}
# The help pages and `sc docs` are the documentation too.
DOCS = re.compile(r"(?:\.\./|(?<![\w/]))docs/|\bhelp/")


def apart(path):
    return path.startswith(APART) or path.endswith(".md") and not path.startswith(BUILT_IN)


def documentation(path):
    return path.startswith("docs/") or path.endswith(".md")


def key(path):
    """How a text names this file: by its name, or with its folder where the name is a plain word."""
    folder, _, name = path.rpartition("/")
    return name if re.search(r"[.-]", name) else folder.rpartition("/")[2] + "/" + name


def named(path):
    """Every name in a file that could be another file's, and whether it names the documentation."""
    text = path.read_text(errors="replace")
    names = set()
    tree = None
    if path.suffix == ".py" or text.startswith("#!/usr/bin/env python3"):
        try:
            tree = ast.parse(text)
        except SyntaxError:  # Then any word can be a module.
            names |= {word + ".py" for word in re.findall(r"\w+", text)}
    if tree:
        # A text on its own is a docstring: it tells people about other files.
        told = {id(node.value) for node in ast.walk(tree) if isinstance(node, ast.Expr)}
        texts = []
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                names |= {alias.name.partition(".")[0] + ".py" for alias in node.names}
            elif isinstance(node, ast.ImportFrom) and node.module:
                names.add(node.module.partition(".")[0] + ".py")
            elif isinstance(node, ast.Constant) and isinstance(node.value, str) and id(node) not in told:
                texts.append(node.value)
        text = "\n".join(texts)
    else:
        text = re.sub(r"(?m)^\s*//.*", "", text)
    for word in re.findall(r"[\w./-]+", text):
        parts = [part.strip(".") for part in word.split("/")]
        names |= {parts[-1], "/".join(parts[-2:])}
    return names, bool(DOCS.search(text))


class Uses:
    """What suites use in this checkout, read from the files themselves."""

    def __init__(self, changed):
        files = [p.relative_to(ROOT).as_posix() for folder in ("tests", "scripts/release")
                 for p in (ROOT / folder).rglob("*") if p.is_file() and "__pycache__" not in p.parts]
        self.paths = {}
        # A README has the same name everywhere. `documentation` below covers Markdown.
        for path in {p for p in (*files, *changed) if apart(p) and not p.endswith(".md")}:
            self.paths.setdefault(key(path), set()).add(path)
        self.read = {}
        self.stand_ins = {f for f in (*files, *changed) if f.startswith("tests/fixture")}
        # What every suite uses.
        self.shared = {*RUNNER, *self.closure(self.stand_ins)[0]}

    def names(self, path):
        if path not in self.read:
            file = ROOT / path
            self.read[path] = named(file) if file.is_file() else (set(), False)
        return self.read[path]

    def closure(self, start, stop=()):
        """These files, all they name, and whether one of them names the documentation."""
        stop = {*RUNNER, LIST, *stop}
        found, left, docs = set(start), [p for p in start if p not in stop], False
        while left:
            names, says_docs = self.names(left.pop())
            docs |= says_docs
            new = {p for name in names & self.paths.keys() for p in self.paths[name]} - found
            found |= new
            left += [p for p in new if p not in stop]
        return found, docs


def sources(folder):
    top = ROOT / folder
    if top.is_file():
        return [folder]
    found = []
    for at, folders, names in os.walk(top):
        folders[:] = [f for f in folders if f not in MADE]
        found += [(Path(at) / name).relative_to(ROOT).as_posix() for name in names]
    return found


def touched(name, used, changed, uses):
    """Whether one of the changed files can matter to this suite."""
    if name in UNITS:
        start = [path for part in UNITS[name] for path in sources(part)]
        found, docs = uses.closure(start)
    else:
        if not used:
            return True
        found, docs = uses.closure({p.rstrip("/") for p in used}, stop=uses.stand_ins)
        # The list of suites is read by all. What it says about this one is its name.
        found = (found | uses.shared) - {LIST}
    folders = tuple("" if p == "./" else p for p in used if p.endswith("/"))
    return any(path in found or path.startswith(folders) or docs and documentation(path) for path in changed)


def machine():
    """The kind of computer and the tools that decide how a suite ends."""
    def version(*command):
        try:
            return subprocess.run(command, capture_output=True, text=True, timeout=60).stdout.strip()
        except (OSError, subprocess.TimeoutExpired):
            return "none"
    try:
        system = platform.freedesktop_os_release()
    except OSError:
        system = {}
    return " · ".join([platform.system(), platform.machine(), system.get("ID", ""), system.get("VERSION_ID", ""),
                       "Python " + platform.python_version(), version("rustc", "--version"),
                       "Node " + version("node", "--version"), version("psql", "--version")])


def lines(folder):
    """The last word on each suite. A line cut short counts for nothing."""
    found = {}
    try:
        text = (Path(folder) / FILE).read_text()
    except OSError:
        return found
    for line in text.splitlines():
        try:
            row = json.loads(line)
            found[row["suite"]] = row
        except (ValueError, KeyError, TypeError):
            continue
    return found


class Tries:
    def __init__(self, logs):
        self.logs = logs
        self.out = os.environ.get("RELEASE_RESULTS")
        self.before = os.environ.get("RELEASE_EARLIER")
        self.commit = os.environ.get("RELEASE_COMMIT", "")
        self.machine = machine() if self.out or self.before else ""
        self.lock = threading.Lock()

    def still_passed(self, names):
        """{suite: commit it passed on} for those that need not run again."""
        if not self.before:
            return {}
        try:
            changed = (Path(self.before) / "changed").read_text().splitlines()
        except OSError:
            return {}
        if other := next((path for path in changed if not apart(path)), None):
            print(f"All suites run: the app changed since the last try ({other}).", flush=True)
            return {}
        uses, kept = Uses(changed), {}
        if every := uses.shared.intersection(changed):
            print(f"All suites run: every suite uses {min(every)}, and it changed since the last try.", flush=True)
            return {}
        for name, row in lines(self.before).items():
            if (name in names and row.get("result") == "passed" and row.get("commit")
                    and row.get("machine") == self.machine and not touched(name, row.get("uses") or [], changed, uses)):
                kept[name] = row["commit"]
                self.write(row)
        return kept

    def write(self, row):
        if self.out:
            with self.lock, (Path(self.out) / FILE).open("a") as file:
                file.write(json.dumps(row, ensure_ascii=False) + "\n")

    def ended(self, result):
        """Note one suite as soon as it ends: the step may not live to its end."""
        used = self.logs / f"{result.name}.files"
        self.write({"suite": result.name, "result": "passed" if result.passed else "skipped" if result.skipped else "failed",
                    "seconds": round(result.seconds, 1), "commit": self.commit, "machine": self.machine,
                    "uses": sorted(set(used.read_text().splitlines())) if used.is_file() else []})

    def summary(self, text):
        """One line for the app: REV's live drive reads it."""
        if self.out:
            (Path(self.out) / "summary").write_text(text + "\n")
