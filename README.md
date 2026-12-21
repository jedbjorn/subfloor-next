<p align="center"><a href="https://jedbjorn.github.io/subfloor-next/"><img src="docs/brand/readme-banner.png" width="100%" alt="Subfloor Next. A team of coding agents, on your own machines."></a></p>

Subfloor Next runs a team of coding agents on your own Linux server: planners, developers and reviewers, working on your Git repositories in sprints you can check.

## Install

On a Linux machine on your tailnet, from a clone:

```sh
./scripts/subfloor setup
```

It installs what is missing (Tailscale included), builds, starts the server and pairs it with your tailnet. Anything that needs root is asked for once. The last line is the address to open. If it starts with `Issue:`, it says what to do instead.

Flags, updates and removal are in [INSTALL.md](INSTALL.md). Agents installing Subfloor should start there too. A [release archive](https://jedbjorn.github.io/subfloor-next/#download) works the same way.

## What you get

- **A team with roles.** Each chat has one job and a code: `PLN` plans, `DEV` builds, `REV` reviews. `ADM` sets up the project, `OPS` the servers.
- **Sprints with verification.** A planner cuts the work into units. Developers build in their own worktrees; your checkout is left alone. Your checks run, an independent reviewer judges the evidence, and you decide what merges.
- **Your harnesses.** Claude Code, Codex and OpenCode, signed in with your own accounts.
- **A vault for keys.** API keys are sealed on the server, global or per project, with one place to rotate them. OpenCode gets a per-run stand-in token, never the key.
- **Access through your tailnet.** No public login. Tailscale tags decide which devices are owners, servers and work machines, and every machine Subfloor links is on your tailnet.
- **Test machines.** Dev machines and disposable test boxes, taken for a run and checked for a clean release afterwards.
- **Your choice of client.** The tray app, a browser or the CLI. Closing a client leaves the work running.

## Requirements

Linux x86_64, a Tailscale account, and the CLI of each provider you use. Arch-based systems are tested. Setup also has package names for Debian, Ubuntu and Fedora, which are untested. On Debian and Ubuntu, install Tailscale yourself first: setup has no package for it there.

## Docs

[jedbjorn.github.io/subfloor-next](https://jedbjorn.github.io/subfloor-next/): getting started, the workspace, delivery, Tailscale, the API and the verification record.

## Licence

[EUPL-1.2](LICENSE). See [NOTICE](NOTICE) and [third-party licences](THIRD_PARTY_NOTICES.txt).
