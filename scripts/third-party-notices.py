#!/usr/bin/env python3
"""Generate third-party notices for the Linux x86_64 release from local inputs.

Run from the repository root with the installed locked dependencies:
    source scripts/env
    python3 scripts/third-party-notices.py
Use --check to verify the committed copy without rewriting it.
"""

import argparse
import collections
from html.parser import HTMLParser
import json
from pathlib import Path
import re
import subprocess


ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-unknown-linux-gnu"
OUTPUT = ROOT / "THIRD_PARTY_NOTICES.txt"
NAME = re.compile(
    r"(?:.*[-_.])?(?:licen[cs]es?|copying|notices?|copyright|unlicense)"
    r"(?:[-_. ][\w.-]+)?|thirdpartynotice(?:s|text)?\.txt",
    re.IGNORECASE,
)

# This exact LICENSE is absent from both published dlopen2 crates. It was
# retrieved from the shared upstream commit recorded in .cargo_vcs_info.json.
DLOPEN_COMMIT = "cc80e4a0a90d499b677fdf7743699b4b3a43a989"
DLOPEN_LICENSE = """MIT License

Copyright (c) 2017 Szymon Wieloch
Copyright (C) 2019 Ahmed Masud <ahmed.masud@saf.ai>
Copyright (C) 2022 OpenByte <development.openbyte@gmail.com>

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
"""


def clean(text):
    return "\n".join(line.rstrip() for line in text.splitlines()).strip() + "\n"


def read(path):
    return clean(path.read_text(encoding="utf-8-sig"))


def files(path, recursive=False):
    paths = path.rglob("*") if recursive else path.iterdir()
    return sorted(
        f for f in paths if f.is_file() and not f.name.startswith(".") and (
            NAME.fullmatch(f.name) or f.parent.name.upper() == "LICENSES"
        )
    )


class Notices:
    def __init__(self):
        self.inventory = []
        self.texts = collections.OrderedDict()

    def add(self, name, license, source, sources, note=""):
        refs = []
        for label, content in sources:
            content = clean(content)
            if content not in self.texts:
                self.texts[content] = (len(self.texts) + 1, [])
            number, users = self.texts[content]
            users.append(f"{name} / {label}")
            refs.append(f"{number} ({label})")
        entry = [f"{name} | {license}", f"  Source: {source}"]
        if refs:
            entry.append("  Texts: " + ", ".join(refs))
        if note:
            entry.append(f"  {note}")
        self.inventory.append("\n".join(entry))

    def render(self):
        sections = [
            "THIRD-PARTY NOTICES — Subfloor Next\n"
            "Linux x86_64 distribution and development dependencies\n\n"
            "This inventory records the locked Rust dependencies for the host and\n"
            "desktop, the installed locked npm packages used to build the web client,\n"
            "the bundled fonts, vendored code and the Rust standard library. The\n"
            "inventory includes build dependencies and can include components not\n"
            "linked into the release. Platform-specific npm packages absent from the\n"
            "Linux installation are identified separately. System shared libraries\n"
            "are provided by the operating system. License expressions are taken\n"
            "from upstream metadata. Identical texts are reproduced once below.\n"
            "Regenerate with scripts/third-party-notices.py after dependency changes.",
            "DEPENDENCY INVENTORY\n\n" + "\n\n".join(self.inventory),
            "LICENSE AND NOTICE TEXTS\n\n" + "\n".join(
                f"{'=' * 76}\nTEXT {number}\n"
                + "\n".join(users) + "\n\n" + content
                for content, (number, users) in self.texts.items()
            ),
        ]
        return clean("\n\n".join(sections))


def cargo_packages():
    packages = {}
    for manifest in ("Cargo.toml", "desktop/Cargo.toml"):
        command = ["cargo", "metadata", "--offline", "--locked", "--format-version", "1",
                   "--filter-platform", TARGET, "--manifest-path", manifest]
        data = json.loads(subprocess.check_output(command, cwd=ROOT))
        for package in data["packages"]:
            if package["source"]:
                packages[package["id"]] = package
    return sorted(packages.values(), key=lambda p: (p["name"], p["version"]))


def rust_notices(notices):
    packages = cargo_packages()
    by_name = {p["name"]: p for p in packages}
    for package in packages:
        name, version = package["name"], package["version"]
        path = Path(package["manifest_path"]).parent
        sources = [(str(f.relative_to(path)), read(f)) for f in files(path, recursive=True)]
        if package["license_file"]:
            f = path / package["license_file"]
            if not any(label == package["license_file"] for label, _ in sources):
                sources.append((package["license_file"], read(f)))
        note = ""
        if not sources:
            if name in ("dlopen2", "dlopen2_derive"):
                commit = json.loads((path / ".cargo_vcs_info.json").read_text())["git"]["sha1"]
                if commit != DLOPEN_COMMIT:
                    raise ValueError(f"Review upstream license for {name} {version}")
                sources = [(f"upstream LICENSE at {commit}", DLOPEN_LICENSE)]
            elif name in ("alloc-stdlib", "libappindicator-sys", "selectors"):
                related = {"alloc-stdlib": "alloc-no-stdlib", "libappindicator-sys": "libappindicator",
                           "selectors": "cssparser"}[name]
                related_path = Path(by_name[related]["manifest_path"]).parent
                sources = [(f"{related}/{f.name}", read(f)) for f in files(related_path)]
                note = (
                    "The crate has no separate license file. The same upstream project's "
                    "license text is supplied from its companion crate."
                    if name != "selectors" else
                    "The source files carry the MPL-2.0 notice. The standard MPL-2.0 text "
                    "is supplied from cssparser."
                )
            else:
                raise ValueError(f"Missing license text for {name} {version}")
        repo = package.get("repository")
        source = f"https://crates.io/crates/{name}/{version}"
        if repo:
            source += f" ({repo})"
        notices.add(f"Rust {name} {version}", package["license"], source, sources, note)


def npm_notices(notices, rust_docs):
    web = ROOT / "web"
    locked = json.loads((web / "package-lock.json").read_text())["packages"]
    for location, package in sorted(locked.items()):
        if not location:
            continue
        name = location.rsplit("node_modules/", 1)[-1]
        version = package["version"]
        path = web / location
        source = f"https://www.npmjs.com/package/{name}/v/{version}"
        if not (path / "package.json").is_file():
            if not package.get("optional"):
                raise ValueError(f"Missing installed npm package {name} {version}")
            notices.add(f"npm {name} {version}", package["license"], source, [],
                        "Optional package for another platform, absent from this installation.")
            continue
        actual = json.loads((path / "package.json").read_text())
        if actual["version"] != version:
            raise ValueError(f"Installed version differs from lockfile for {name}")
        sources = [(str(f.relative_to(path)), read(f)) for f in files(path)]
        if name == "playwright-core":
            sources += [(str(f.relative_to(path)), read(f)) for f in files(path / "lib")]
        note = ""
        if not sources:
            if name.startswith("@rolldown/binding-"):
                sources = [(f"rolldown/{f.name}", read(f)) for f in files(web / "node_modules/rolldown")]
                note = "The binding uses the license files of the corresponding rolldown package."
            elif name in ("is-reference", "locate-character"):
                sources = [("MIT standard text", read(rust_docs / "licenses/MIT.txt"))]
                note = ("The published README declares MIT and package metadata identifies Rich Harris "
                        "as author. No separate copyright notice or license text was provided.")
            else:
                raise ValueError(f"Missing license text for {name} {version}")
        notices.add(f"npm {name} {version}", package["license"], source, sources, note)


class CopyrightText(HTMLParser):
    """Extract the toolchain's official copyright report as readable plain text."""

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.parts = []
        self.body = False
        self.pre = False

    def handle_starttag(self, tag, attrs):
        if tag == "body":
            self.body = True
        if tag in ("h1", "h2", "h3", "p", "li", "pre", "summary"):
            self.parts.append("\n")
        if tag == "pre":
            self.pre = True

    def handle_endtag(self, tag):
        if tag == "body":
            self.body = False
        if tag in ("h1", "h2", "h3", "p", "li", "pre", "summary"):
            self.parts.append("\n")
        if tag == "pre":
            self.pre = False

    def handle_data(self, data):
        if self.body:
            if self.pre:
                self.parts.append(data)
            elif data.strip():
                self.parts.append(re.sub(r"\s+", " ", data))
            elif data and self.parts and not self.parts[-1][-1:].isspace():
                self.parts.append(" ")

    def text(self):
        return clean(re.sub(r"\n{3,}", "\n\n", "".join(self.parts)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    notices = Notices()
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
    rust_docs = Path(sysroot) / "share/doc/rust"
    rust_version = subprocess.check_output(["rustc", "--version"], text=True).strip()
    rust_notices(notices)
    npm_notices(notices, rust_docs)
    for file in sorted((ROOT / "web/public/licenses").glob("*.txt")):
        notices.add(f"Bundled {file.stem}", "See upstream notice",
                    str(file.relative_to(ROOT)), [(file.name, read(file))])
    report = CopyrightText()
    report.feed(read(rust_docs / "COPYRIGHT-library.html"))
    sources = [("COPYRIGHT-library.html (plain-text rendering)", report.text())]
    sources += [(f.name, read(f)) for f in sorted((rust_docs / "licenses").glob("*.txt"))]
    notices.add(f"Rust standard library ({rust_version})", "See upstream report",
                "https://github.com/rust-lang/rust", sources)
    output = notices.render()
    if args.check:
        if OUTPUT.read_text() != output:
            raise SystemExit("THIRD_PARTY_NOTICES.txt differs; regenerate it.")
        print(f"Verified {len(notices.inventory)} entries and {len(notices.texts)} unique texts")
    else:
        OUTPUT.write_text(output, encoding="utf-8")
        print(f"Wrote {len(notices.inventory)} entries and {len(notices.texts)} unique texts")


if __name__ == "__main__":
    main()
