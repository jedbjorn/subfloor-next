# Install Subfloor Next

On a Linux machine on your tailnet, from a clone or the extracted archive:

```sh
./scripts/subfloor setup
```

It installs missing packages (Tailscale included), builds, starts the server and pairs it with your tailnet. Everything that needs root is asked for once, with one sudo password. The last line is the address to open, or `Issue: …` saying what to do; the line before it says what to do once it is open.

The server runs on Linux only. A Mac connects to it with the [Mac app](desktop/README.md#mac) or a browser.

| Flag | Meaning |
| --- | --- |
| `--yes` | Confirm the install and the owner login; no questions |
| `--operators` / `--no-operators` | On a `tag:sf-server` machine, give `tag:sf-operator` devices owner access, or not (on a paired server this adds or removes it) |
| `--owner LOGIN` / `--no-owner` | Give this Tailscale login owner access (on a paired server this sets or replaces it), or remove the owner login |
| `--port N` | HTTPS port for Serve (default 443, else the first free one from 39443) |
| `--no-tailscale-operator` | Don't make this user Tailscale's operator (pairing then needs sudo) |
| `--no-tailnet` | Skip pairing: the server is reachable on this machine only |
| `--no-autostart` | Don't start Subfloor with this computer (on an install that does, this turns it off) |
| `--host-only` / `--desktop` | Browser host only, or also the tray app (the default when you have a desktop session on this machine, also over SSH) |
| `--dry-run` | Print the plan; change nothing |

Without a terminal, a choice that grants access must be given as a flag; setup stops and names it.

One install per computer: when another install is here (a server running from it, its Applications entry, or its server holding the computer), setup stops with `Issue:` naming where it is. Keep that one, or run `./scripts/subfloor install` in the new folder to move to it, then setup again.

Exit codes: 0 done, 1 other issue, 2 bad flag, 3 needs a choice (flag named), 4 sudo refused, 5 a dependency could not be installed, 6 build failed, 7 server would not start, 8 not connected to Tailscale.

A human does two things: types the sudo password once, and in the Tailscale admin console tags the machines and merges the policy block ([docs/tailscale.md](docs/tailscale.md#1-set-up-access-in-tailscale)). The four tags are `tag:sf-server`, `tag:sf-operator`, `tag:sf-test` for every machine Subfloor works on, and `tag:sf-prod`, which Subfloor never uses.

**Update:** `./scripts/subfloor update`, or **Update** in **Global settings → Server** (the owner only, no project needed; the app checks daily and says when a newer version exists). Both kinds of install follow published releases, pre-releases included: a clone goes to the newest release's tag and rebuilds, a release install downloads the newest one for this platform and checks its checksums. Commits on a branch that no release has yet are never offered; to run those, update by hand with `git pull` and `./scripts/subfloor setup`. The old server stops before the new one starts, the database is backed up first, ports and pairing stay, and a new version that does not start is undone. One install per computer: the install is replaced in place and the previous build and database are kept in `$SF_STATE/update` until the next update. Flags: `--check` (report only), `--dry-run`, `--yes`, `--when-idle` (wait for running work), `--to VERSION`. Exit codes as above, plus 6 (did not build; the previous version keeps running) and 7 (did not start; undone).

**After a restart or a power cut:** Subfloor starts with the computer, before anyone signs in, through a systemd user service, and the work it went down with goes on by itself ([docs/start.md](docs/start.md)). An install from before 0.4.0-alpha.6 gets this when you run setup again.

**Change ports:** `./scripts/subfloor cli tailnet --port N` moves the HTTPS port and keeps the pairing; `./scripts/subfloor port N` moves the local port; open the local app again with a new link from `./scripts/subfloor link`. A port already in use is refused.

**Remove:** `./scripts/subfloor uninstall [--yes] [--keep-data]` turns tailnet access off (only Subfloor's own Serve routes), stops the server and deletes its state directory unless `--keep-data`. Packages and the checkout stay.
