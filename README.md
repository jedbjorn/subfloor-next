<p align="center"><a href="https://jedbjorn.github.io/subfloor-next/"><img src="docs/brand/readme-banner.png" width="100%" alt="Subfloor Next. Your team has perfect memory now."></a></p>

**Your team has perfect memory now.** Agents start with the current decisions for the project and feature. Personal preferences follow your login across projects.

Subfloor Next is a self-hosted app for building with Claude Code, Codex and OpenCode, on your own Linux server.

## Install

On a Linux machine on your tailnet, from a clone:

```sh
./scripts/subfloor setup
```

It installs what is missing (Tailscale included), builds, starts the server and pairs it with your tailnet. Anything that needs root is asked for once. The last line is the address to open. If it starts with `Issue:`, it says what to do instead.

Flags, updates and removal are in [INSTALL.md](INSTALL.md). Agents installing Subfloor should start there too. A [release archive](https://jedbjorn.github.io/subfloor-next/#download) works the same way.

## What you get

- **Decisions from chat.** Tell an agent what future work should follow. It is recorded and in force at once, and it is yours: nobody approves it. Preferences stay private.
- **One memory for the team.** Every member's agents read the same project rules, roadmap, specs, docs and flags, and follow their own person's decisions. Chats and accounts stay each person's own.
- **Memory that distils itself.** After the chat has gone on, [Jev](docs/workspace.md#decisions-and-documents) judges each entry by your intent: it is reworded, combined or replaced, and a receipt offers Edit and Undo. TypeSafe receives relevant chat context using the server owner’s key. Without it entries are in force all the same.
- **Roles.** Each chat has one job and a code: `PLN` plans, `DEV` builds, `REV` reviews. `ADM` sets up the project, `OPS` the servers.
- **Sprints with verification.** A planner cuts the work into units. Developers build in their own worktrees; your checkout is left alone. Your checks run, an independent reviewer judges the evidence, and you decide what merges.
- **Your harnesses.** Claude Code, Codex and OpenCode, on your own accounts. Everyone uses OpenCode with their own provider keys.
- **A vault for keys.** API keys are sealed on the server, global or per project, with one place to rotate them. OpenCode gets a per-run stand-in token, never the key.
- **Access through your tailnet.** No public login. Tailscale tags decide which devices are owners, servers and work machines, and every machine Subfloor links is on your tailnet.
- **Test machines.** Dev machines and disposable test boxes, taken for a run and checked for a clean release afterwards.
- **Your choice of client.** The tray app on Linux or [a Mac](desktop/README.md#mac), a browser or the CLI. Closing a client leaves the work running.

## Requirements

Linux x86_64, a Tailscale account, and the CLI of each provider you use. Arch-based systems are tested. Setup also has package names for Debian, Ubuntu and Fedora, which are untested. On Debian and Ubuntu, install Tailscale yourself first: setup has no package for it there.

## Docs

[jedbjorn.github.io/subfloor-next](https://jedbjorn.github.io/subfloor-next/): getting started, the workspace, delivery, Tailscale, the API and the verification record.

## Licence

[EUPL-1.2](LICENSE). See [NOTICE](NOTICE) and [third-party licences](THIRD_PARTY_NOTICES.txt).
