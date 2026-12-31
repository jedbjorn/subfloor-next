# Releasing Subfloor Next

[.subfloor/release.json](../../.subfloor/release.json) names the steps. The app runs them when an agent asks with `sc release start`; see [Make a release](../../docs/delivery.md#make-a-release).

1. **Raise the version** on a branch: `scripts/release/version 0.4.0-alpha.19`. It changes every file that names the version. Commit and merge it like any change.
2. **Start it** from a chat: `sc release start 0.4.0-alpha.19 --notes notes.md`, or with `--after-merge` while the version is still in review.

| Step | Runs | Does |
| --- | --- | --- |
| Build and package | on the server | `scripts/release/build`: web UI, host and Linux desktop, then the archive and its `.sha256` in `dist/` |
| Check the package | on the server | `scripts/release/test-package`: every file in the archive is the one just built, and its links, notices and checksum are right |
| Upgrade | on a test box | `scripts/release/test-upgrade`: installs over the last release, and upgrades copies of five earlier ones with the records they hold |
| All suites | by hand, on the server | `scripts/release/test-all`: host, desktop, web and runner unit tests one group at a time, then the integration suites in `tests/suites.txt` side by side, then timing-sensitive suites alone |

**All suites** is not in `release.json` for this release: it runs on the server beforehand, on the release's own commit, because the installed 0.4.0-alpha.35 cannot give the suites the sandboxes they need. The next release runs them itself.

After the first pass of **Upgrade** or **All suites**, up to five failures are retried once, one at a time. Suites that passed do not run again. For each retry, `NAME.first.log` holds the first attempt and `NAME.log` the second, under `target/upgrades` or `target/suites`. The summary lists suite times slowest first, splitting out retries, and names tests that passed on retry. If a test fails twice, the step fails and prints the end of both logs. More than five first-pass failures fail the step without a retry.

A suite that needs a tool the computer lacks calls `skip(reason)` from `tests/suites.py`, which ends it with exit code 77. It does not fail the step. The summary counts it apart from those that passed and lists it with its reason. The `native-*` suites skip where Codex, Claude Code or OpenCode is not installed.

**All suites** takes a place for every three processors and every 4 GB of memory that is free when it starts, at most ten. `--jobs N` or `SF_SUITES_AT_ONCE` sets another number. It runs at low priority, so the app and other work on the computer go first.

It also runs in the sandbox a test step gets on the server, from the first version after 0.4.0-alpha.35. That sandbox has no home folder, so only tools installed for the whole computer count, and no Git history: `update` and `ops-fleet` call `needs_history()` and are skipped there. They need a checkout or a test box.

The Mac app is not one of these steps: run `scripts/release/build-mac` on an Apple silicon Mac, from a checkout of the released commit. It leaves `Subfloor-<version>-macos-arm64.dmg` and its `.sha256` in `dist/`; nothing publishes them yet.

After the last suite comes the live drive, which `release.json` does not name: REV takes a machine from the pool, installs the archive from step one and uses what changed, in the chat that started the release. Its go publishes. What it finds to fix ends the release: merge the fixes and start the same version again. The live drive then covers the fixes.

Then the app signs, publishes and compares. It looked for secrets and private details right after the build. The updater needs the archive and the `.sha256` beside it.

## After a failed try

Merge the repair and start the same version again. **All suites** compares the new commit with the one of the last try:

- Something outside `tests/`, `docs/`, `scripts/release/` and Markdown changed: that is the app, and everything runs. Markdown in `src/`, `skills/` and `web/` is built into the app and counts as the app.
- Something every suite goes through changed: everything runs. That is `tests/integration.py`, `tests/suites.py`, `tests/fixture*`, what the fixtures use, and the runner itself.
- Otherwise a suite that passed stays passed. It runs again if it failed, was skipped or never ran, if a file it uses changed, or if the operating system, Python, Rust, Node or PostgreSQL has another version now.

What a suite uses comes from its last run and from the files. While it runs, `note_files` in `tests/suites.py` writes down every file of the checkout that it opens, lists or names to a program it starts. To these `earlier_results.py` adds every file they import or name, and so on. A file that names `docs/` or a help page depends on all documentation. When nothing was written down, the suite runs. A stand-in is not followed there, so a suite that only reads documentation through one imports `doc_urls`, as `tests/helpers.py` does. The unit tests follow the same rule from their source folders.

The summary says where each result is from: `187 of 187 passed. 12 run now, 175 passed on 0ac07917 with the same app.` A result keeps the commit it really ran on through any number of tries. `sc release start VERSION --notes NOTES --all-tests` runs everything. By hand, everything you name runs. **Upgrade** always runs whole.

## The test machine

The test step on a test box uses a Linux guest with the build server’s architecture. The release waits for a match in the pool and leaves the project’s dev target unchanged. Before sending the checkout or archives, the host checks the CPU and required executables and runs the Bubblewrap and `unshare -rn true` namespace checks as the guest account.

The guest needs the [source install dependencies](../../INSTALL.md), [desktop build packages](../../desktop/README.md), Firefox, Chromium, FFmpeg and Xvfb. The analytics replay uses Firefox. The one-server suite uses `unshare` to create a user and network namespace. If either prerequisite fails, the release waits for a compatible guest and the current guest stays in the pool. Keep its `/tmp` in memory if possible. Each test starts a database there.

On Ubuntu 24.04, install both `at-spi2-core` (the AT-SPI registry) and `gir1.2-atspi-2.0` (introspection data for PyGObject). The desktop checks also use `python3-gi`, `python3-dbus`, `python3-xlib`, `dbus-daemon`, `xauth`, `xdotool`, `libgtk-3-bin` and `imagemagick`. Tray screenshots additionally need `gir1.2-gtk-3.0` and `gir1.2-dbusmenu-gtk3-0.4`.

Each script also runs by hand from a checkout. `scripts/release/test-all vault "report --report-ui"` runs only those suites. `scripts/release/test-all --list` shows exact names. A new suite gets a line in `tests/suites.txt`; `[focused]` entries are available by name but already covered by other release suites.
