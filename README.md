<h1 align="center"><a href="https://jedbjorn.github.io/subfloor-next/"><img src="docs/preview/subfloor-next.png" width="100%" alt="Subfloor Next · Your coding team, on your server."></a></h1>

<p align="center">
  <strong><a href="https://jedbjorn.github.io/subfloor-next/#download">Download for Linux</a></strong> ·
  <a href="https://jedbjorn.github.io/subfloor-next/#tour">Product tour</a> ·
  <a href="https://jedbjorn.github.io/subfloor-next/help/start.html#run-the-app">Docs</a> ·
  <a href="https://jedbjorn.github.io/subfloor-next/examples/sprint-sample.html">Example sprint</a> ·
  <a href="https://github.com/jedbjorn/subfloor-next/releases/latest">Release notes</a>
</p>

<p align="center">
  <a href="https://github.com/jedbjorn/subfloor-next/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/jedbjorn/subfloor-next?style=flat-square&amp;color=3974ed"></a>
  <a href="https://github.com/jedbjorn/subfloor-next/releases"><img alt="Release asset downloads" src="https://img.shields.io/github/downloads/jedbjorn/subfloor-next/total?label=asset%20downloads&amp;style=flat-square&amp;color=357dcc"></a>
  <a href="https://jedbjorn.github.io/subfloor-next/help/start.html#run-the-app"><img alt="Linux x86_64 preview" src="https://img.shields.io/badge/Linux-x86__64%20preview-3767bd?style=flat-square&amp;logo=linux&amp;logoColor=white"></a>
  <a href="LICENSE"><img alt="EUPL 1.2" src="https://img.shields.io/badge/license-EUPL%201.2-6454c8?style=flat-square"></a>
</p>

**Subfloor Next runs your coding agents across Git projects on one Linux server.** Ask a question, hand off a quick fix or start a sprint. Close the app while the server works. When you come back, see the patch, what passed and what still needs you.

Use your own Codex or Claude Code account, or [configure OpenCode](https://jedbjorn.github.io/subfloor-next/help/models.html#configure-opencode). Work in the tray app, a browser or the CLI. [Check in from your phone](https://jedbjorn.github.io/subfloor-next/help/delivery.html#check-in-across-projects) to answer an agent and keep a run moving.

[![Subfloor Manager sprint board with queued, running, waiting and completed changes](docs/preview/manager-board.png)](https://jedbjorn.github.io/subfloor-next/#tour)

## Try it on one repo

Use a trusted Linux x86_64 dev machine on your tailnet and your provider CLI. From a clone or the extracted archive, `./scripts/subfloor setup` installs the other dependencies, builds, starts the app and pairs it with your tailnet; its last line is the address to open. Flags, updating and removal: [INSTALL.md](INSTALL.md).

1. Download the [Linux archive](https://github.com/jedbjorn/subfloor-next/releases/download/v0.3.3/subfloor-next-0.3.3-linux-x86_64.tar.gz) and [matching checksum](https://github.com/jedbjorn/subfloor-next/releases/download/v0.3.3/subfloor-next-0.3.3-linux-x86_64.tar.gz.sha256) into the same folder.
2. Open a terminal there and run

   ```sh
   sha256sum -c subfloor-next-0.3.3-linux-x86_64.tar.gz.sha256 &&
   tar -xzf subfloor-next-0.3.3-linux-x86_64.tar.gz &&
   cd subfloor-next-0.3.3-linux-x86_64 &&
   ./scripts/subfloor setup
   ```

3. Open the app from Applications or the address setup prints. Choose **Check connections**, sign in and add an **Existing repo**. Start in **Solo**. Ask DEV *“Where does this app start, and how do I run its tests?”*

To try it beside another installation, use `./scripts/subfloor trial desktop` instead of setup, or `./scripts/subfloor trial` for a browser. The trial keeps its own database. Your repositories and provider accounts are real. Use an idle checkout and dev credentials. When work is idle, run `./scripts/subfloor trial stop`.

## Choose how much review you want

| Task | Start with | What you get |
| --- | --- | --- |
| Understand the code | **Ask a question** | Read-only investigation. |
| Fix something small | **Quick fix → Direct** | DEV edits a separate checkout and runs any saved check. |
| Deliver a feature | **Medium feature → Quality** | An independent reviewer inspects the change and can request repairs. |
| Run a planned sprint | **Team → Sprint** | A planner writes the spec, DEV builds it, REV judges it and the planner documents a passing result. |

[Set up your dev check with ADM](https://jedbjorn.github.io/subfloor-next/help/admin.html#give-adm-a-setup-goal), then choose **Settings → Model presets**. Fill missing model choices and save [delivery defaults](https://jedbjorn.github.io/subfloor-next/help/delivery.html#delivery-defaults) once per project. You can override a choice in chat.

**Ready for a sprint?** In a Team project with acceptance criteria and a working check, send `sprint. feature 42. go` with your own feature number. Add [Live drive](https://jedbjorn.github.io/subfloor-next/help/delivery.html#live-drive-on-dev) to exercise the running candidate and verify repairs. You decide what to merge and deploy.

## See the evidence

[Replay a real requirement from Subfloor v1](https://jedbjorn.github.io/subfloor-next/#sprint). Two projects shared a session ID. In the simulated first build, the dashboard lost 12,000 tokens. The repaired build counted both sessions. [Open the report](https://jedbjorn.github.io/subfloor-next/examples/sprint-sample.html) to compare the actual checks and Firefox captures from both rounds.

## Go further

- [Switch projects](https://jedbjorn.github.io/subfloor-next/help/workspace.html#switch-projects) or [invite a collaborator](https://jedbjorn.github.io/subfloor-next/help/workspace.html#share-a-project). Projects stay personal until you add someone.
- [Move from Subfloor v1](https://jedbjorn.github.io/subfloor-next/help/workspace.html#switch-an-existing-project) or [upgrade a Next installation](https://jedbjorn.github.io/subfloor-next/help/start.html#updating-an-existing-subfloor-next-installation).
- [Browse the illustrated guide](https://jedbjorn.github.io/subfloor-next/guide/index.html) or [download it for offline use](https://github.com/jedbjorn/subfloor-next/releases/latest/download/feature-guide.html).
- [Build from source](https://jedbjorn.github.io/subfloor-next/help/desktop.html#build-and-package) · [Test results](https://jedbjorn.github.io/subfloor-next/help/verification.html) · [Report a problem](https://github.com/jedbjorn/subfloor-next/issues).

Subfloor Next is licensed under the [EUPL 1.2](LICENSE). See [NOTICE](NOTICE) and [third-party licenses](THIRD_PARTY_NOTICES.txt).
