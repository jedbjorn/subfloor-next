# Connect devices to Subfloor Next

**Leave the laptop or phone you sign in from untagged.** A device tag replaces its Tailscale user identity. Subfloor uses that identity to match your invitation. Tag the dedicated dev machine instead.

| Device | Identity | Purpose |
| --- | --- | --- |
| Your laptop, desktop or phone | Your Tailscale login | Open a server and join projects |
| Subfloor on your own workstation | Your Tailscale login | Pair from Settings → Connections |
| Dedicated Subfloor server | Optional `tag:sf-operator` | Host the runtime with an explicitly configured human owner |
| Dedicated dev box or VM on Tailscale | `tag:sf-dev` | Find it in Admin and pair its dev runner |
| Production | Keep separate, including `tag:sf-prod` | Keep out of Subfloor dev environments |

Local verification and libvirt VM availability checks work without Tailscale. For a VM reached by Tailscale, choose **Tailscale device** as the connection.

## 1. Set up access in Tailscale

Ask a tailnet administrator to review [device tags](https://tailscale.com/docs/features/tags) and [access grants](https://tailscale.com/docs/reference/syntax/grants). Tagging changes access immediately. Use a dedicated test device first.

1. In [Access controls](https://login.tailscale.com/admin/acls), define `tag:sf-dev` in `tagOwners`. Choose who can apply it. Define `tag:sf-operator` if you have a separate, managed Subfloor server.
2. On [Machines](https://login.tailscale.com/admin/machines), find the dedicated dev device, check its full name, open the **…** menu, select **Edit tags**, add `tag:sf-dev` and save.
3. Allow the Subfloor server to connect to the dev machine on the SSH port you use, normally TCP 22. For a shared server allow the intended people to reach Serve over HTTPS on TCP 443, or on the port Subfloor prints if 443 is already in use. Review existing broad grants too. Adding a narrow grant leaves broader access in place.
4. Keep production off these routes. An SSH alias must point to the dev device you register. Check your tailnet policy and host firewall independently.

This example covers an operator's workstation and a dev runner. Replace the example login with the server owner's exact Tailscale login. Merge the relevant entries into the existing policy and run the policy tests before saving. For a dedicated tagged server use `tag:sf-operator` in the grant's source instead of the login.

```json
{
  "tagOwners": {
    "tag:sf-dev": ["admin@example.com"]
  },
  "grants": [
    {
      "src": ["admin@example.com"],
      "dst": ["tag:sf-dev"],
      "ip": ["tcp:22"]
    }
  ]
}
```

A user selector includes that person's user-owned devices. Use a dedicated server identity when you need access limited to one server. This example uses ordinary OpenSSH over Tailscale. Tailscale SSH has additional [SSH policy requirements](https://tailscale.com/docs/features/tailscale-ssh).

### Test boxes

A test box is reached with Tailscale SSH as its box account, not with keys. On the box run `tailscale up --ssh --advertise-tags=tag:sf-test` and create `sf-test` with passwordless sudo and no password. Then add a tag owner, one grant and one SSH rule. The source is the machine that hosts the Subfloor server, `tag:sf-server`.

```json
{
  "tagOwners": {
    "tag:sf-test": ["admin@example.com"]
  },
  "grants": [
    {
      "src": ["tag:sf-server"],
      "dst": ["tag:sf-test"],
      "ip": ["tcp:22"]
    }
  ],
  "ssh": [
    {
      "action": "accept",
      "src": ["tag:sf-server"],
      "dst": ["tag:sf-test"],
      "users": ["sf-test"]
    }
  ]
}
```

- Add no grant with `tag:sf-test` as its source. A test box then reaches nothing on your tailnet.
- Never give a test box a `prod` tag. Subfloor refuses any device with one.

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

For remote access, sign in to Tailscale on the server, verify the displayed device name and owner, then select **Pair Tailscale** and confirm. This assigns full server owner access to that human login. It maps to the existing local owner, including their projects, private records and provider setup.

On a server without a screen, run `./scripts/subfloor cli tailnet` instead. It shows the device and login, asks before pairing, then runs the Serve command and prints the address to open. If Tailscale needs root it prints the same command with `sudo` for you to run, then run `cli tailnet` again to check it. Add `--yes` to skip the question. The first visit can take a minute while Tailscale gets a certificate. If 443 is already in use, Subfloor picks another port and tells you the address, such as `https://box.example.ts.net:8443`. It keeps that port across restarts and never changes other Serve routes. Add `--port N` to choose the port yourself.

A tagged server has no Tailscale login of its own, so `./scripts/subfloor cli tailnet` lists the logins on your tailnet to pick from (`--owner you@example.com` names one yourself). It asks once, stores the pairing like the button does, routes Serve and prints the address. Use the exact login your laptop or phone shows in Tailscale. Visits from tagged devices carry no login and still get no access. The pairing survives restarts. To change the owner, run `./scripts/subfloor cli tailnet --off`, then pair again. `--off` removes the pairing and Subfloor's own Serve route and leaves other routes alone. **Disable access** in Connections keeps the route: `tailscale serve --https=443 off` removes it (use the port Subfloor showed).

Otherwise run the exact Serve command shown by Subfloor in a terminal on that host. It routes HTTPS to a private Unix socket (`unix:$SF_STATE/serve.sock`). Some installations require administrator privileges for a Unix socket. Check `tailscale serve status` before making changes and preserve existing routes. Keep the loopback operator port private and use private Serve with Funnel disabled.

You can still manage a server's pairing from the host instead: set `SF_TAILNET_HOST` to its full DNS name without a scheme, port or trailing dot, and set `SF_OWNER` to the human owner's login before starting the host. These settings override a stored pairing while they are set. All methods use the same private socket. Refresh Connections locally until it confirms the route. A conflicting or public route requires repair in Tailscale before continuing.

### Invite collaborators

Open **Settings → Members → Invite member**, enter the person's exact Tailscale login, choose **User** or **Admin** and select **Create invitation**. From the server CLI, `./scripts/subfloor cli member PROJECT_ID LOGIN user` or `admin` creates the same invitation or changes an existing membership. Give the invitee the HTTPS origin. They sign in to Tailscale on their own untagged device, then open the address in a browser or saved desktop server. They choose **Join project** from **Project invitations**, or open **Invitations** in the project drawer under the Subfloor logo if they already belong to another project.

A user can work on the project and propose decisions. A project admin manages shared settings, decisions and membership. The server owner controls machine registration, local sign-in and the server itself. Members can manage their personal presets, histories, usage and own jobs. A project admin can revoke invitations or remove access from **Members**. The matching CLI action is `./scripts/subfloor cli member PROJECT_ID LOGIN remove`. Removing a member revokes their project access and stops associated active work and pending wakes. Access relies on both the Tailscale identity and Subfloor membership.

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

OpenCode uses the server owner's [vault keys](workspace.md#token-vault) and is not yet available to members; their OpenCode row says so. Codex and Claude Code work as described here.

### Switch between shared servers

Select the Subfloor logo and choose the current address under **Server**, or select **Switch server…** from the desktop tray. In the server chooser use **Add server**, name it, enter its trusted HTTPS origin and **Save server**. Use **Switch** in the desktop chooser or **Open** in the browser chooser. The browser remembers its server list for that site. The desktop stores its selection on this device. Projects, invites, profiles, model presets and jobs belong to their original server. See [desktop](../desktop/README.md).

## 3. Add a dev machine

1. As server owner, open **Admin → Environments → Add environment**. Choose an existing machine or register a new **Tailscale device**.
2. Select **Find tagged devices**. Choose a device to fill in its address and operating system. Confirm both. You can also enter a dedicated dev device's full name or Tailscale IP manually.
3. Save the environment. **Available** means the device is online. **Ready** also needs a paired runner, the required tools and a saved verification command. A run becomes **Verified** after the actual check passes on the unchanged candidate with matching dev settings.
4. Reuse an existing connection for another project. Each project keeps its own commands and add-ons. See [Admin](admin.md#share-a-machine-across-projects).

## Let DevOps enroll a trusted dev machine

Use this route once per dedicated machine if you want agents to handle setup. A **Local** project skips it entirely. Sharing an enrolled machine with a second project uses the existing identity.

### What a person does once

1. Prepare and start an isolated dev VM or dev box. Give it a dedicated, unprivileged account, Git, an SSH service and the tools the project needs. For automatic Linux installation include `/usr/bin/python3`, `/bin/sh` and a private home for the account. Linux pack checks and Live drive also need Bubblewrap and working user namespaces. Keep production credentials and private files away from that account.
2. For Tailscale, choose a [dev tag and grant](https://tailscale.com/docs/features/tags). The server must see the exact peer online with `tag:sf-dev`, no production tag and the expected OS. For libvirt, verify that the running dev domain corresponds to the SSH endpoint you choose.
3. Configure a dedicated SSH key and verify the host key independently through a trusted channel. Enroll that verified key in the server account’s [known hosts](https://man.openbsd.org/ssh#VERIFYING_HOST_KEYS). Confirm that this account can use the dedicated key without a password prompt. Subfloor uses [strict host key checking](https://man.openbsd.org/ssh_config#StrictHostKeyChecking) and disables forwarding. Keep keys, private addresses and SSH configuration out of chat.
4. As the Subfloor server account, add a marked block to `$SF_STATE/dev_ssh_config`. The usual path is `~/.local/state/subfloor-next/dev_ssh_config`. Keep it outside all checkouts, as a regular file owned by the account with mode `0600` under the private `0700` state directory. Preserve any other entries.

This example names a libvirt domain `builder-01` and gives the agent a short display name, **Builder**. Replace the domain, SSH endpoint, account and key path with your dedicated dev configuration.

```text
# subfloor-dev dev-builder vm linux builder-01 install name=Builder
Host dev-builder
    HostName 192.168.122.44
    User sfdev
    IdentityFile ~/.ssh/subfloor-dev
    IdentitiesOnly yes
```

For Tailscale, use `tailscale` in place of `vm` and the same full device DNS name or tailnet IP in both the marker and `HostName`.

- The line starting with `# subfloor-dev` grants the host permission to use this specific connection for agent-operated dev work. An ordinary SSH entry, a tag or an agent suggestion cannot grant that authority.
- **install** allows the Linux host to place the bundled runner privately on a new Linux dev account and pair it on an authorized enrollment request. It will refuse a different pairing or an existing conflicting binary. Leave out **install** to use an existing manually installed runner on PATH. Windows and macOS use that manual route. The OS values are `linux`, `windows` and `macos`.
- Use one literal SSH alias immediately after each marker. The block accepts `HostName`, `User`, `IdentityFile`, optional `Port` and optional `IdentitiesOnly yes`. The identity path starts with `/` or `~/` and contains no spaces or variables. Use a short unique display name distinct from the host, address and alias. The file supports up to 64 marked entries and 64 KiB.

### What the agents can take over

Tell DevOps “Enroll Builder and check it.” For a manually installed runner, use the machine ID it returns to pair the account once. After a missing prerequisite is in place, continue in the same chat. For an owner working inside a project, ADM can handle enrollment as part of the project setup goal.

Tell ADM “Use Builder for this project, enable PostgreSQL and prove the test suite.” Check the receipt for the machine, commit, completed checks and active target. A failed baseline leaves the previous active dev settings in place. Use the same display name for another project with its own checks and add-ons.

### Upgrading an installed runner

Automatic Linux installation pins the bundled executable. If a later server release changes the runner, pause the machine, allow accepted work to finish and review the new distribution. As the owner, replace the existing private runner at `~/.config/subfloor-next/bin/subfloor-dev-runner` on the dev account with the new trusted file, mode `0700`. Preserve its machine pairing. Resume, check the machine and rerun setup. The enrollment action never overwrites a different executable.

## 4. Pair the dev runner

Use an isolated, non-administrator account on a dev-only machine with Python 3, Git, an SSH server and a suitable shell. Project code runs under this account. Keep production credentials and private files off it.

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

Enter `dev-builder` as the **Dev runner SSH alias** under **Admin → Server → Edit machine**. Return to **Environments**, select **Check**, configure the project's verification command, enable any required **Add-ons**, then choose **Use for dev**. A VM uses the same SSH contract with its appropriate host alias.

## Troubleshooting

- **No devices listed** — check `tailscale status` on the server. Confirm the peer has `tag:sf-dev`, is visible to the server, and has a supported OS. Discovery excludes production-tagged devices. Changes to tags may take a moment to appear.
- **Permission denied** — check the login, invitation and server address. Tagged clients lack user identity headers. To return a personal device to a user identity, reauthenticate it as the intended person in Tailscale. Review the [Serve identity documentation](https://tailscale.com/docs/features/tailscale-serve).
- **Available with incomplete setup** — verify the SSH alias and key, runner ID, non-interactive PATH, saved check and required tools. Refresh after changing a machine. The assigned remote runner must pass the saved check for a remote result to be verified.
- **Remote access no longer needed** — choose **Disable access** in local Connections or run `./scripts/subfloor cli tailnet --off`. `--off` also removes Subfloor's own Serve route. If configured through environment variables, remove the host setting and restart when idle. Otherwise review the matching [Serve route](https://tailscale.com/docs/reference/tailscale-cli/serve) separately.

The repository's integration tests exercise Serve identity routing using a proxy fixture and remote verification using disposable paired runners. Confirm your own tailnet routing, platform and project verification after setup.
