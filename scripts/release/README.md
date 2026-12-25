# Releasing Subfloor Next

[.subfloor/release.json](../../.subfloor/release.json) names the steps. The app runs them when an agent asks with `sc release start`; see [Make a release](../../docs/delivery.md#make-a-release).

1. **Raise the version** on a branch: `scripts/release/version 0.4.0-alpha.19`. It changes every file that names the version. Commit and merge it like any change.
2. **Start it** from a chat: `sc release start 0.4.0-alpha.19 --notes notes.md`, or with `--after-merge` while the version is still in review.

| Step | Runs | Does |
| --- | --- | --- |
| Build and package | on the server | `scripts/release/build`: web UI, host and Linux desktop, then the archive and its `.sha256` in `dist/` |
| Check the package | on the server | `scripts/release/test-package`: every file in the archive is the one just built, and its links, notices and checksum are right |
| Upgrade | on a test box | `scripts/release/test-upgrade`: installs over the last release, and upgrades copies of five earlier ones with the records they hold |
| All suites | on a test box | `scripts/release/test-all`: every line of `tests/suites.txt` side by side, the timing-sensitive ones alone at the end |

The Mac app is not one of these steps: run `scripts/release/build-mac` on an Apple silicon Mac, from a checkout of the released commit. It leaves `Subfloor-<version>-macos-arm64.dmg` and its `.sha256` in `dist/`; nothing publishes them yet.

Then the app looks for secrets and private details, signs, publishes and compares. The updater needs the archive and the `.sha256` beside it.

The test box is a Linux machine with what a source install needs ([INSTALL.md](../../INSTALL.md)), the desktop's build packages ([desktop](../../desktop/README.md)), Chromium, FFmpeg and Xvfb. It must allow user namespaces, which a sandbox on the server does not. Keep its `/tmp` in memory, as most systems do: every test starts a database there.

Each script also runs by hand from a checkout. `scripts/release/test-all vault "report --report-ui"` runs only those suites. A new suite gets a line in `tests/suites.txt`.
