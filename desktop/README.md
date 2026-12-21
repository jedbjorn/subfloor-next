# Subfloor desktop

The first release targets Linux. Native macOS and Windows clients are planned for a later milestone.

Subfloor's Tauri window displays the same Svelte workspace the host serves to browsers. The client includes a connection page, a server chooser and tray controls. The Linux host owns the daemon, database, worktrees, jobs and web assets.

## Try the Linux app

From the extracted package, run `./scripts/subfloor trial desktop` for a dedicated tray window. To add **Subfloor Next Trial** to Applications, run `./scripts/subfloor trial install` once from a permanent directory. It saves the selected port and state root in its own launcher entry. The [trial menu](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/desktop-trial-tray.png) is separate from the [regular menu](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/desktop-tray.png). Both can stay open.

Closing either window hides only that app. Open the same application again to restore its window. **Quit Subfloor Next Trial** leaves work running. Check `./scripts/subfloor trial status` and use `./scripts/subfloor trial stop` when idle. See the [pilot instructions](https://github.com/jedbjorn/subfloor-next/blob/main/README.md#run-the-app) for changing ports, keeping your data and removing the trial launcher.

### Read the tray

The [regular app](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/desktop-kde-regular.png) uses the blue stack. The [trial](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/desktop-kde-trial.png) has a mint top tile. An amber dot appears when **Action needed** is above zero. Open the menu for counts and choose **Check in** for waiting questions. Check **Jobs** for failed background commands.

The icon updates on the next status check, normally within 15 seconds. If the server can’t be reached, the app clears the dot and shows a connection message in the menu. On KDE Plasma, click the icon to open the menu. Some panels require a right-click.

## Launch

On a Linux host with the repository or prebuilt archive ready, run `scripts/subfloor install` once and `scripts/subfloor desktop` from the installation directory. Open **Subfloor Next** from the application launcher for subsequent visits. The local launch starts the services when needed. The standalone client can connect to an existing server. Start a local host separately with `scripts/subfloor start`.

The default address is `http://127.0.0.1:39170/`. Set `SUBFLOOR_URL` when launching a standalone client to choose a different loopback port or trusted HTTPS server. Use the root origin without credentials, paths, query strings or fragments. Plain HTTP is restricted to loopback. Quit an existing client before using a new environment value.

```sh
SUBFLOOR_URL=https://subfloor.example.ts.net/ subfloor-desktop
```

Closing the window hides it. Launching again or selecting **Show Subfloor** in the tray restores it. **Quit Subfloor** exits the client and leaves the daemon and active runs executing on the host. Linux needs a session D-Bus for single-instance behavior and an AppIndicator-compatible panel to display the tray menu. If tray creation fails, closing the window exits the client.

## Update or remove an Applications entry

Save drafts and run the matching install command from the new folder. It closes that tray, stops the idle local host and its managed database, and updates the entry in `${XDG_DATA_HOME:-$HOME/.local/share}/applications/`. If work is pending, wait and retry. When upgrading, [back up the stopped server](https://github.com/jedbjorn/subfloor-next/blob/main/README.md#run-the-app) before launching.

| Application | Install command | Current file | Older file |
| --- | --- | --- | --- |
| Subfloor Next | `./scripts/subfloor install` | `dev.subfloor.next.local.desktop` | `dev.subfloor.next-local.desktop` |
| Subfloor Next Trial | `./scripts/subfloor trial install` | `dev.subfloor.next.trial.desktop` | `dev.subfloor.next-trial.desktop` |

If the installer finds an older entry it created, it updates the file and hides it from Applications so existing pins keep working. If an old pin triggers a GTK warning, unpin it and pin the visible entry again. The installer leaves customized or linked files alone. Move those aside first if you want to replace them.

To remove a launcher, unpin it and delete that row’s current file and any hidden older copy. This leaves the running app and server alone. **Quit** in the tray closes the app. To stop the host once work is idle, run `./scripts/subfloor trial stop` for the trial or `./scripts/subfloor stop` for the regular server.

## Save files on Linux

Select **Download** in the viewer or use the download control in Docs, Review or Timing. The client places completed files in a private `Subfloor` folder inside the desktop’s configured Downloads directory. On systems without a configured destination it uses `$HOME/Downloads/Subfloor`. The app shows a short success or failure notice. Saving the same name twice keeps both files.

The client saves the file without opening it. A deck can contain JavaScript. Preview it in Subfloor's sandbox before considering a separate copy. If the machine cannot play an authorized video, you can still download the file. Browser downloads follow the browser’s own settings. The server’s proof expiry does not remove any local copies you save.

The Linux folder must be private to your account with mode `0700`. Completed files have mode `0600`. If saving fails, check that your Downloads directory is writable, that the destination does not traverse a symbolic link and that you chose a location outside configuration and runtime directories.

## Switch servers

1. Select the Subfloor logo and choose the address under **Server**. You can also use **Switch server…** in the tray or **Switch server** on the connection page.
2. Choose **Add server**, set its name and trusted HTTPS origin, then **Save server**. For a server reachable over Tailscale, first sign in on this client device using the Tailscale app. On Linux, **Connecting over Tailscale → Connect this device** in the chooser can start `tailscale up` in a local terminal. See [Tailscale access](https://github.com/jedbjorn/subfloor-next/blob/main/docs/tailscale.md) for pairing a host and accepting invitations.
3. Choose **Switch** beside the saved server. The desktop remembers the selected origin on this device and reconnects. Your project data, chats, jobs and account setup stay on the original server. To return to local, choose the saved local host address. If local services are stopped, run `scripts/subfloor start` on the Linux host and wait for the connection.

The browser version also offers a server chooser from the header, with **Open** to launch the saved server in a new tab. It stores bookmarks per site. The desktop's chooser runs in a separate bundled window and stores its bookmarks locally. Web workspaces have access only to their own origin. To launch the desktop directly against the local host from a terminal, set `SUBFLOOR_URL=http://127.0.0.1:39170/` when running `scripts/subfloor desktop`. Use the actual port if configured differently.

## Connection behavior

- At launch the client waits for a successful `GET /api/status` with integer `running` and `action_needed` counts. It retries every five seconds while unavailable. **Retry now** requests an immediate check.
- When the server returns HTTP 403 while connecting, **Project access needed** explains how to connect using an untagged Tailscale device with your own login and request an invitation from a project admin. The client continues checking and opens the server as soon as access is granted. Use **Switch server** to select another origin.
- The tray refreshes the counts every 15 seconds while connected and reports when the server is unavailable or access is denied. A failed check leaves the current workspace open to preserve work. **Reload Subfloor** reloads the root page when the next check succeeds. A lead waiting for your live answer counts both as running and as needing attention. Choose **Check in** in the regular or trial menu to open [your questions](https://github.com/jedbjorn/subfloor-next/blob/main/docs/preview/desktop-trial-check-in.png). The app restores the window without reloading. Finish an open dialog or leave DevOps first.
- Status requests use a four-second timeout, ignore proxy settings, follow no redirects and accept at most 4 KiB. They use the system trust roots.
- The webview has no native command permissions. The main window stays on the chosen daemon origin or the bundled connection page. New-window HTTP and HTTPS links without credentials open in the system browser, except for requests to open the server chooser.

The Linux package includes the host, CLI and tray app. A project can use a separate dev machine. See [dev runner setup](https://github.com/jedbjorn/subfloor-next/blob/main/docs/tailscale.md#4-pair-the-dev-runner) for those requirements.

## Build and package

Install the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for the target OS and a current stable Rust toolchain. The client has its own Cargo workspace. Run these commands from `desktop/`.

```sh
cargo test --locked --features custom-protocol
cargo run --locked --features custom-protocol
```

From a source checkout, return to the repository root and use `scripts/build` followed by `scripts/package-linux` to create the full Linux archive. The following optional example uses the Tauri CLI to build a standalone client for Debian.

```sh
cd desktop
npx --yes @tauri-apps/cli@2.13.1 build --bundles deb -- --locked
```

Packages are written to `target/release/bundle/`. Build Linux packages on the oldest supported distribution to match its system libraries. The icons derive from [the web app mark](https://github.com/jedbjorn/subfloor-next/blob/main/web/public/mark.svg). Use separate release tooling for signing, publishing and updates.
