# Connect devices to Subfloor Next

Tailscale is the access boundary: Subfloor is reached only over your tailnet, never through a tunnel. Device tags decide which machines are what.

| Tag | Role | What Subfloor does with it |
| --- | --- | --- |
| `tag:sf-server` | Hosts the Subfloor server | Runs the server; may give `tag:sf-operator` devices access |
| `tag:sf-operator` | Your own client devices | A visit from one is the server owner |
| `tag:sf-test` | Disposable shared test VM | Joins the test pool automatically. It can also run project dev checks |
| `tag:sf-prod` | Production | Listed as Production and never used for dev or tests |

One machine may carry both `tag:sf-server` and `tag:sf-operator`. Phones and collaborators' devices stay untagged: a tag replaces a device's user identity, and Subfloor matches owner pairing and invitations by login. Every machine Subfloor works on is a tailnet device reached by its tailnet name, local VMs included. Subfloor also refuses any device with another tag containing `prod`.

## 1. Set up access in Tailscale

Tagging changes access immediately. Review [device tags](https://tailscale.com/docs/features/tags) and [access grants](https://tailscale.com/docs/reference/syntax/grants) first.

1. In [Access controls](https://login.tailscale.com/admin/acls), merge the policy below into your existing one and run its tests before saving.
2. Tag each machine. In [Machines](https://login.tailscale.com/admin/machines), open the machine's **…** menu, choose **Edit ACL tags**, add the tags and save. On the machine itself you can instead run `sudo tailscale up --advertise-tags=tag:sf-server,tag:sf-operator`. That list replaces the machine's tags, so include every tag it should keep. `tailscale up` also asks you to repeat any other settings it was started with.
3. On the server, run `./scripts/subfloor setup` ([INSTALL.md](../INSTALL.md)). Its last step pairs the server (see [below](#pair-the-host-and-use-official-sign-in)).

```json
{
  "tagOwners": {
    "tag:sf-server": ["autogroup:admin"],
    "tag:sf-operator": ["autogroup:admin"],
    "tag:sf-test": ["autogroup:admin"],
    "tag:sf-prod": ["autogroup:admin"]
  },
  "grants": [
    {"src": ["tag:sf-operator"], "dst": ["*"], "ip": ["*"]},
    {"src": ["autogroup:member"], "dst": ["autogroup:self"], "ip": ["*"]},
    {"src": ["autogroup:member"], "dst": ["tag:sf-server"], "ip": ["tcp:443", "tcp:39443-39449"]},
    {"src": ["tag:sf-server"], "dst": ["tag:sf-server"], "ip": ["*"]},
    {"src": ["tag:sf-server"], "dst": ["tag:sf-test", "tag:sf-prod"], "ip": ["tcp:22"]}
  ],
  "ssh": [
    {"action": "accept", "src": ["tag:sf-operator"], "dst": ["tag:sf-server", "tag:sf-test", "tag:sf-prod"], "users": ["autogroup:nonroot"]},
    {"action": "accept", "src": ["tag:sf-server"], "dst": ["tag:sf-test"], "users": ["sf-test"]}
  ],
  "tests": [
    {"src": "tag:sf-test", "deny": ["tag:sf-server:443", "tag:sf-operator:22", "tag:sf-test:22", "tag:sf-prod:22"]},
    {"src": "tag:sf-prod", "deny": ["tag:sf-server:443", "tag:sf-operator:22", "tag:sf-test:22", "tag:sf-prod:22"]},
    {"src": "tag:sf-server", "accept": ["tag:sf-test:22"], "deny": ["tag:sf-operator:22"]}
  ]
}
```

- **People to servers.** Subfloor's Serve address uses HTTPS 443. When another app already holds 443, it takes the first free port from 39443 upward and prints it. `tcp:39443-39449` covers a server with a few other HTTPS apps; widen it if setup prints a higher port.
- **Servers to test and production.** SSH on TCP 22 only. Shared guests use Tailscale SSH as the box account `sf-test`. Separate pinned dev connections use OpenSSH. Subfloor never works on production.
- Nothing has `tag:sf-test` or `tag:sf-prod` as a source, so those machines reach nothing.

### Test boxes

Use `tag:sf-test` only for disposable test guests. Every project can borrow a compatible tagged machine, and the server can administer the guest through the access Tailscale permits. Keep the tag off personal devices and production. The server verifies the live peer for each operation. A saved name or inventory record is insufficient.

Enable Tailscale SSH on a supported guest with `tailscale up --ssh --advertise-tags=tag:sf-test`. The policy above permits the default `sf-test` account. Use one [shared test account](#baseline-for-every-test-vm) per machine. There is no separate Subfloor trust, assignment or snapshot step.

Windows has no Tailscale SSH server, so a tagged Windows machine is for dev checks only. Subfloor uses it through a connection you approve, never as a shared test box: preparing, updating, rechecking or accepting it there is refused. Its account can be the machine's ready main profile.

The server connects with `tailscale ssh`, without your `~/.ssh` settings or keys. Tailscale vouches for the box's host key. Its client keeps the list in `$SF_STATE/tailscale-home`.

Use [Guest maintenance → Prepare guest](admin.md#use-test-boxes) for a direct check on the Server card. If the first login is refused, use **Change box account**. For saved project checks, select the shared guest in **Add environment**. **Test setup** prepares and checks its runner on supported Linux and Mac guests.

## 2. Connect people to the server

### Pair the host and use official sign-in

On the local host, open **Check connections** on the welcome page or **Settings → Connections**. Install the relevant official CLIs, then use **Refresh** to inspect their sign-in state. The local **Sign in** buttons launch the original tools in a graphical terminal. Complete each provider's authentication there and refresh. Run the corresponding command in the server terminal if the button cannot open a terminal.

| Account | Official CLI command or setup |
| --- | --- |
| Codex | `codex login` |
| Claude Code | Manage credentials in the official Claude Code CLI (`claude auth login`). Use API or supported cloud credentials for integrations according to your provider configuration. |
| GitHub | `gh auth login --hostname github.com --web --skip-ssh-key` |
| Tailscale | `tailscale up` or the installed Tailscale app. |

Connections reads status from the official tools. Keep authorization codes and credentials inside those tools. GitHub sign-in checks the operator's GitHub CLI access. For project membership use the separate Subfloor invitation flow.

`./scripts/subfloor setup` ends by pairing the server; `./scripts/subfloor cli tailnet` asks the same questions on its own. On a server tagged `tag:sf-server` it asks `Give devices tagged tag:sf-operator full owner access through ADDRESS? [y/N]`, stores the answer, routes Serve and prints the address to open. A visit from a device tagged `tag:sf-operator` in your tailnet is then the server owner. Subfloor asks Tailscale for the visiting device's tags on each visit and reuses the answer for at most 20 seconds, so removing the tag locks the device out quickly. Without a terminal give the answer as `--operators` or `--no-operators`: `--yes` never answers it. **Settings → Connections** shows whether operator access is on and lists the `tag:sf-operator` devices Tailscale reports, with their online state.

A server can also give one Tailscale login owner access, for a phone or another untagged device. After the operator question, `cli tailnet` asks whether to add one and lists the logins on your tailnet to pick from; a tagged server without `tag:sf-server` goes straight to the list. `--owner you@example.com` names one yourself: use the exact login that device shows in Tailscale. On a workstation signed in to Tailscale as yourself, that login is offered, and `--yes` confirms it. A server can have operator access, an owner login, or both. On a paired server the same flags change who has access in place, with the address, port and Serve route untouched: `--operators` adds operator access, `--no-operators` removes it, `--owner LOGIN` sets or replaces the owner login and `--no-owner` removes it. Each change asks once (or needs `--yes` without a terminal), a change that would leave no access is refused (use `--off`), and anyone whose access was just removed is disconnected at once. Visits from tagged devices without `tag:sf-operator` carry no login and get no access.

Serve routes HTTPS to a second loopback port the server opens for it, the proxy port (`$SF_STATE/proxy-port`); nothing reaching that port is the local owner. The server checks which account each connection to it comes from and accepts only `tailscaled`'s, so a local process that writes Serve's headers itself is refused. The server's own visits to its tailnet address are refused too: on the server, use the link from `./scripts/subfloor link`. Agent turns cannot reach `tailscaled`, so the `tailscale` command does not work inside them, and neither does `ssh`: the host runs their commands on a project’s machines for them. Tailscale's userspace networking mode is not supported here, because it connects for every tailnet device from the same account. Changing Serve needs root unless this account is Tailscale's operator: setup offers `sudo tailscale set --operator=$USER` in its one sudo step (`--no-tailscale-operator` skips it), and otherwise `cli tailnet` says what it runs with sudo. The first visit can take a minute while Tailscale gets a certificate. Keep Funnel disabled.

If 443 is in use, Subfloor takes the first free port from 39443, prints it and keeps it. To move it later, run `./scripts/subfloor cli tailnet --port N`: only Subfloor's own route moves and the pairing stays. The local port moves with `./scripts/subfloor port N`. `--off` removes the pairing and Subfloor's own Serve routes and leaves other routes alone.

You can still manage a server's pairing from the host instead: set `SF_TAILNET_HOST` to its full DNS name without a scheme, port or trailing dot, and set `SF_OWNER` to the human owner's login before starting the host. These settings override a stored pairing while they are set. Refresh Connections locally until it confirms the route. A conflicting or public route requires repair in Tailscale before continuing.

### Invite collaborators

Open **Settings → Members → Invite member**, enter the person's exact Tailscale login, choose **User** or **Admin** and select **Create invitation**. From the server CLI, `./scripts/subfloor cli member PROJECT_ID LOGIN user` or `admin` creates the same invitation or changes an existing membership. Give the invitee the HTTPS origin. They sign in to Tailscale on their own untagged device, then open the address in a browser or saved desktop server. They choose **Join project** from **Project invitations**, or open **Invitations** in the project drawer under the Subfloor logo if they already belong to another project.

A user can work on the project and record their own decisions. A project admin manages shared settings, project rules and membership. The server owner controls machine registration, local sign-in and the server itself. Members can manage their personal presets, histories, usage and own jobs, and see [what teammates have in progress](workspace.md#what-teammates-see), never their chats. A project admin can revoke invitations or remove access from **Members**. The matching CLI action is `./scripts/subfloor cli member PROJECT_ID LOGIN remove`. Removing a member revokes their project access and stops associated active work and pending wakes. Access relies on both the Tailscale identity and Subfloor membership.

Membership removal blocks access and stops queued work. The server retains the member's existing records and kept outputs, which still count against storage. For planned departures, have the member download or [release finished files](delivery.md#keep-a-finished-output) first.

### Connect a member's provider account

After joining at least one project, the collaborator opens **Settings → Connections** to check their own model accounts. The server owner assists with official CLI authentication on the server, using the accepted member's profile. From the local server terminal, run

```sh
./scripts/subfloor cli profile colleague@example.com
```

This returns a JSON object with the private `home` path for that login. Sign-in must run under the server's runtime account with the profile-specific environment. Use the actual path returned by the command in place of `/absolute/private/profile/path`. Open a terminal with the collaborator to complete their chosen provider's official flow. For example, with Codex installed and available on PATH, use

```sh
profile_home=/absolute/private/profile/path
env -i PATH="$PATH" TERM="${TERM:-xterm}" HOME="$profile_home" \
    CODEX_HOME="$profile_home/.codex" \
    CLAUDE_CONFIG_DIR="$profile_home/.claude" XDG_CONFIG_HOME="$profile_home/.config" \
    XDG_CACHE_HOME="$profile_home/.cache" XDG_STATE_HOME="$profile_home/.local/state" \
    codex login
```

Follow the login prompts and use the browser link from the terminal if needed. Use the same profile environment for `claude auth login` or the supported provider credential setup. For service credentials, configure the official CLI within that profile. The host starts providers with a limited environment. The owner should preserve the profile directory and private permissions. Refresh Connections as the member to check sign-in. Agent assignments require that member's connected provider. Member usage checks, native sessions and credentials use the profile directories. All provider processes run under the server OS account, so this is application-level privacy and account separation for trusted collaborators. Use separate servers and accounts where OS isolation is required. Protect the server and keep production credentials outside it.

OpenCode needs no sign-in on the server. Each member adds their own provider key in **Global settings → Vault**; see [members' keys](workspace.md#members-keys).

### Switch between shared servers

Select the Subfloor logo and choose the current address under **Server**, or select **Switch server…** from the desktop tray. In the server chooser use **Add server**, name it, enter its trusted HTTPS origin and **Save server**. Use **Switch** in the desktop chooser or **Open** in the browser chooser. The browser remembers its server list for that site. The desktop stores its selection on this device. Projects, invites, profiles, model presets and jobs belong to their original server. See [desktop](../desktop/README.md).

## Baseline for every test VM

Treat every development and testing VM as a disposable bench shared by projects and models. This policy applies inside the guest only. Keep the Subfloor server, Local, the hypervisor, personal devices and production outside it.

1. Create one named bench user such as `sf-test` per VM. Reuse its login and desktop across projects. Shared loans use Tailscale SSH. For saved dev checks the host can install and pair a runner on tagged Linux and Mac guests. Keep private files and production credentials out of the guest.
2. On desktop VMs, enable automatic login at startup for that user and verify the console after a reboot. On a headless VM verify unattended remote login instead. On macOS choose **System Settings → Users & Groups → Automatically log in as**. On Linux use the display manager's automatic login setting. On Windows configure automatic sign-in for the shared user.
3. Give every project on Linux and macOS unrestricted passwordless sudo inside the VM. Keep a named login. The sudo setting is independent of the login password. As a guest administrator use `visudo` to add the following rule, substituting the bench username. Validate with `sudo visudo -c`. From a fresh bench session, `sudo -kn /usr/bin/id -u` must print `0` without a prompt. On Linux verify this with a regular project command. Live drive and pack probes run inside Bubblewrap. On Windows give the shared user local administrator membership and verify the required operations under the actual runner. The desktop control helper still runs unelevated.

   ```text
   sf-test ALL=(ALL) NOPASSWD: ALL
   ```

4. Install shared tools, test a real command and check cleanup. Verify any dev runner and required add-ons separately. Keep the installed version of a dependency when it works. Keep incompatible temporary versions within the run.
5. On a rolling guest, preserve OS updates and shared tools. Remove only the run’s own changes. **Recovery snapshots are optional fallbacks.** Owners of externally managed guests control their backups independently. Subfloor has no backup prompt or reminder. Only [managed reset boxes](admin.md#use-test-boxes) restore a working image at handoff.

## 3. Add a dev machine

1. For a shared guest, open **Admin → Environments → Add environment** as server owner and select the listed shared machine. Configure and test the project checks, then choose **Use for dev** when ready. A loan alone needs no project setup.

For a separate private dev connection, follow these steps.

1. In **Add environment**, choose an existing machine or register a new **Tailscale device**.
2. Select **Find tagged devices**. Choose a `tag:sf-test` device to fill in its address and operating system. Confirm both. You can also enter its Tailscale name or tailnet IP. Production devices are listed but cannot be chosen.
3. Save the environment. **Available** means the device is online. **Ready** also needs a paired runner, the required tools and a saved verification command. A run becomes **Verified** after the actual check passes on the unchanged candidate with matching dev settings.
4. Reuse an existing connection for another project. Each project keeps its own commands and add-ons. See [Admin](admin.md#share-a-machine-across-projects).

## Let DevOps enroll a trusted dev machine

The [shared test pool](#test-boxes) uses Tailscale directly. The approval and key steps below apply only to a separate pinned SSH connection, which every Windows machine needs.

### What a person does once

1. Prepare and start an isolated dev VM or dev box and join it to your tailnet. For a VM follow the [shared bench baseline](#baseline-for-every-test-vm). Provide a named dev account, Git, SSH and the project tools. For automatic Linux installation include `/usr/bin/python3`, `/bin/sh` and a private home for the account. Linux pack checks and Live drive also need Bubblewrap and working user namespaces. Keep production credentials and private files away from that account.
2. Tag it `tag:sf-test` ([policy](#1-set-up-access-in-tailscale)). The server must see the exact peer online with `tag:sf-test`, no production tag and the expected OS.
3. Tell DevOps “Set up Builder for checks.” It proposes the connection, and a card asks you: **Let the server connect to Builder?** with the account, the address and the machine's host key. Compare the host key if you like (`ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` on the machine), then choose **Approve**. DevOps sets the machine up, checks it and goes on with what it was for. If the machine does not let the server in, the receipt has the one public key line to add there, or turn on Tailscale SSH.

Only the server owner can approve. The server reads the host key itself over the tailnet, checks tag and key again when you approve, and pins that key from then on: a machine that later shows another one is refused. An agent can propose and nothing more. **Take back connection** on the machine's **Server** card ends it, and stops what runs over it.

### Or write the entry yourself

An entry you write by hand works as before, and wins over an approved one for the same machine. Use it for your own SSH key or another port.

1. Configure a dedicated SSH key and verify the host key independently through a trusted channel. Enroll that verified key in the server account’s [known hosts](https://man.openbsd.org/ssh#VERIFYING_HOST_KEYS). Confirm that this account can use the dedicated key without a password prompt. Subfloor uses [strict host key checking](https://man.openbsd.org/ssh_config#StrictHostKeyChecking) and disables forwarding. Keep keys and SSH configuration out of chat.
2. As the Subfloor server account, add a marked block to `$SF_STATE/dev_ssh_config`. The usual path is `~/.local/state/subfloor-next/dev_ssh_config`. Keep it outside all checkouts, as a regular file owned by the account with mode `0600` under the private `0700` state directory. Preserve any other entries.

This example gives the agent a short display name, **Builder**. Replace the device name, account and key path with your dedicated dev configuration. The marker and `HostName` carry the same full tailnet name or tailnet IP.

```text
# subfloor-dev dev-builder tailscale linux builder.example.ts.net install name=Builder
Host dev-builder
    HostName builder.example.ts.net
    User sfdev
    IdentityFile ~/.ssh/subfloor-dev
    IdentitiesOnly yes
```

- The line starting with `# subfloor-dev` authorizes this specific pinned SSH connection for dev work. The shared Tailscale route uses the live peer identity independently.
- **install** allows the Linux host to place the bundled runner privately on a new Linux dev account and pair it on an authorized enrollment request. It will refuse a different pairing or an existing conflicting binary. Leave out **install** to use an existing manually installed runner on PATH. Windows and macOS use that manual route. The OS values are `linux`, `windows` and `macos`.
- Use one literal SSH alias immediately after each marker. The block accepts `HostName`, `User`, `IdentityFile`, optional `Port` and optional `IdentitiesOnly yes`. The identity path starts with `/` or `~/` and contains no spaces or variables. Use a short unique display name distinct from the host, address and alias. The file supports up to 64 marked entries and 64 KiB.

### What the agents can take over

Tell DevOps “Enroll Builder and check it.” It registers, pairs and checks the machine itself. A manually installed runner on Windows or macOS needs one person step: pair the account with the command in the receipt. Then tell DevOps you're ready and it picks up the goal. For an owner working inside a project, ADM can handle enrollment as part of the project setup goal.

Tell ADM “Use Builder for this project, enable PostgreSQL and prove the test suite.” Check the receipt for the machine, commit, completed checks and active target. A failed baseline leaves the previous active dev settings in place. Use the same display name for another project with its own checks and add-ons.

### Upgrading an installed runner

Automatic Linux installation pins the bundled executable. If a later server release changes the runner, pause the machine, allow accepted work to finish and review the new distribution. As the owner, replace the existing private runner at `~/.config/subfloor-next/bin/subfloor-dev-runner` on the dev account with the new trusted file, mode `0700`. Preserve its machine pairing. Resume, check the machine and rerun setup. The enrollment action never overwrites a different executable. Until then, checks on that machine say the runner differs from this server's. A runner you put on PATH yourself is never replaced either: an old one keeps its own 15-minute limit per check, and the machine card says so. Replace it the same way.

## 4. Pair the dev runner

For macOS, follow the [shared Mac bench setup](#share-a-mac-test-bench) before pairing. Reuse the same desktop, login and pairing across projects.

Use the shared bench account on an isolated dev machine with Python 3, Git, an SSH server and a suitable shell. The machine joins your tailnet tagged `tag:sf-test`; Subfloor refuses untagged and production devices. Project code runs under this account. Keep production credentials and private files off it.

- On Linux or macOS, install the executable `scripts/subfloor-dev-runner` on the account's non-interactive SSH PATH.
- On Windows, put both `scripts/subfloor-dev-runner` and `scripts/subfloor-dev-runner.cmd` in the same directory on PATH. Ensure `python`, Git and PowerShell are available.
- Expand **Runner setup** in the environment. Copy its exact `subfloor-dev-runner --pair` command and run it once on the target as the dev account. Pair once per machine, even when projects share it.
- On the Subfloor server, create `$SF_STATE/dev_ssh_config` with mode `0600`. Use a separate SSH identity for the runner. Verify its host key through a trusted channel and enroll that key in the server account's known hosts. An example entry follows.

```text
Host dev-builder
    HostName devbox.example.ts.net
    User subfloor-dev
    IdentityFile ~/.ssh/subfloor-dev
    IdentitiesOnly yes
```

Enter `dev-builder` as the **Dev runner SSH alias** under **Admin → Server → Edit machine**. Return to **Environments**, select **Check**, configure the project's verification command, enable any required **Add-ons**, then choose **Use for dev**. A VM is a tailnet device like any other: use its tailnet name as `HostName`.

## Share a Mac test bench

Use one test account, one desktop and one runner pairing on each bench. Projects and models take turns on that bench. Each project supplies its own commands, fixtures and dependency versions. The Linux server hosts Subfloor. The Mac can build and exercise the desktop client.

### Prepare the machine once

1. Use a disposable Apple silicon Mac or VM. Keep personal files, production credentials and signing identities off it. For VMs follow the [VM baseline](#baseline-for-every-test-vm) with the same test account for SSH and the console. Enable Remote Login for that account and join the test device to the [tailnet](#1-set-up-access-in-tailscale). Keep the test network policy intact.
2. Install Xcode, finish first launch and select the developer directory. Check `xcode-select -p` and `xcrun clang --version`. For the shared client build baseline install Git, Python 3.10 or later, Node with npm, and Rust with Cargo. Apple's Python 3.9 can pass status and then fail when installing a component. An administrator or the Homebrew owner can provision the following tools once.

   ```sh
   brew install python@3.14 node cmake ninja pkgconf pnpm uv ripgrep ffmpeg imagemagick cliclick
   ```

   Keep Homebrew ownership with the installer. Skip tools already managed another way. Use the project's lockfiles for application dependencies. Avoid installing project packages globally. Install rustup for the shared test account, select a default toolchain and confirm `rustup which cargo`. For Subfloor, check the minimum Rust version in `desktop/Cargo.toml`.

3. Copy the server checkout's `scripts/subfloor-dev-runner` and `scripts/mac-bench` to the Mac. As the test account, from the checkout or a folder with those two files under `scripts/`, run the following while the bench is idle.

   ```sh
   mkdir -p "$HOME/.local/bin"
   install -m 700 scripts/subfloor-dev-runner scripts/mac-bench "$HOME/.local/bin/"
   "$HOME/.local/bin/mac-bench" --setup /opt/homebrew/bin/python3.14
   ```

   Supply the actual Python path. Setup adds an SSH-only source line to `~/.zshenv` and `~/.zprofile` for standard macOS zsh accounts. It writes `bench-path.zsh` and `bench-bin/python3` under `~/.config/subfloor-next/`. It selects the real Rust toolchain directory because rustup shims lose the default when checks get a temporary home. Rerun setup after changing Python or the default Rust toolchain. To undo, remove the two marked blocks and the generated file and link. Preserve the runner pairing.

4. Reconnect over SSH. [Pair the runner](#4-pair-the-dev-runner) once. On the VM run `mac-bench --vm --smoke` through the same SSH account Subfloor uses. It checks dependencies in a temporary home, checks the paired runner and Xcode, then sends two disposable Rust projects through verification. Each must confirm passwordless root access, run and leave its workspace removed. On physical Macs omit `--vm` to skip the guest sudo check. A busy runner fails the check. Retry when idle.
5. For browser work install **Chrome for Testing** from Subfloor's Add-ons. Run `mac-bench --vm --smoke --browser`. This renders a local page in the pinned headless browser. Test the project's own browser version separately when its lockfile differs. No global Playwright install is needed.

### Prepare the shared desktop

In the VM window, switch to the same test account that runs SSH and leave that desktop unlocked during attended setup. Run `mac-bench --desktop` over SSH to check console ownership. A successful check alone cannot establish that the screen is unlocked or that an automation tool has permission.

Use Xcode UI tests where possible. For pointer and keyboard checks, use a test window and `cliclick`. Allow Accessibility for the actual automation tool and Screen Recording for the capture tool when required in **System Settings → Privacy & Security**. Confirm the exact launch path the tester will use. A Terminal permission may differ from an SSH launch. Avoid granting broad permissions to unrelated apps.

Prove the workflow by launching a disposable app window, entering a unique value, reading it back, saving a screenshot of just that window and quitting the test instance. Verify the screenshot contains the expected value. Check the client against an isolated Linux test server reachable under your test policy. Record browser, native UI and server connectivity results separately.

### Hand off between projects

- Schedule one desktop user at a time across all models. The runner locks individual operations. Reserve the bench for the whole interactive test when it spans several calls.
- Use the runner workspace, temporary home and a fresh browser profile. Put generated files under `$TMPDIR`. Keep shared tools and the pairing in place. Save evidence to the project before the check returns.
- Close only the windows, subprocesses and listeners started by the run. Use a cleanup handler on success, failure and cancellation. Remove only the run's own files and restore changed preferences. Never clear another project's downloads or kill all processes by name.
- macOS apps can use the real login keychain, preferences and app containers despite a temporary home. Check for dialogs, leftover processes and persistent state after interrupted runs. The runner recovers abandoned candidate directories on a later check. It cannot reset the GUI or reliably reap detached Mac processes. Pause the bench if cleanup is uncertain.
- After an update or restore, reconnect and run the checks above. Record tool versions, free disk space and the UI smoke result. Recheck pairing after a restore. Leave external recovery images to the owner.

## Troubleshooting

- **No devices listed** — check `tailscale status` on the server. Confirm the peer has `tag:sf-test`, is visible to the server, and has a supported OS. Changes to tags may take a moment to appear.
- **Permission denied** — check the login, invitation and server address. A tagged device gets in only with `tag:sf-operator` on a server whose pairing has operator access. Other tagged devices carry no login. To return a personal device to a user identity, reauthenticate it as the intended person in Tailscale. Review the [Serve identity documentation](https://tailscale.com/docs/features/tailscale-serve).
- **Available with incomplete setup** — verify the SSH alias and key, runner ID, non-interactive PATH, saved check and required tools. Refresh after changing a machine. The assigned remote runner must pass the saved check for a remote result to be verified.
- **Remote access no longer needed** — run `./scripts/subfloor cli tailnet --off`, which also removes Subfloor's own Serve route. **Disable access** in local Connections keeps the route. If configured through environment variables, remove the host setting and restart when idle.

The repository's integration tests exercise Serve identity routing using a proxy fixture and remote verification using disposable paired runners. Confirm your own tailnet routing, platform and project verification after setup.
