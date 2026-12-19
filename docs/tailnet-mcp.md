# Tailnet MCP add-on (planned for v1.1.0)

VitDirStat installs and controls Tailnet MCP, the app in the `tailvita-mcp` repo that puts the Vita on a tailnet. Its first release is 1.0.0, and the two apps have separate version numbers. None of this is built yet. The mockup shows every screen. When a part is built, its rules move into `spec.md`.

## What each repo owns

| | tailvita-mcp | VitDirStat |
|---|---|---|
| Sign-in | creates the link, keeps the identity | shows the link as a QR code |
| VitaCompanion setup | the page, its logic and its progress, served by the Vita | shows the page's QR code, offers the restart |
| VitaCompanion ports | opens and closes 1337 and 1338 | has the switch |
| Releases | the VPK, and a file with its version, API version, size and SHA-256 | downloads, checks and installs them |

Tailnet MCP also works on its own, with its own screen. VitDirStat learns everything through the local API in `tailnet/API.md` and never reads the config or the identity.

## Rules

- **Finding it.** "Start FTP over Tailnet" always shows in the Connect group, with "Set up" until Tailnet MCP is installed. Settings has a Tailnet MCP row and a VitaCompanion over Tailnet row.
- **Firmware.** 3.60, 3.65, 3.67 and 3.68. The row is greyed on anything else, because the SceShell module doesn't know those versions.
- **Download.** HTTPS from published GitHub releases only, never drafts, pre-releases or commits. The SHA-256 must match before anything is installed.
- **Starting it.** VitDirStat starts the service itself and never opens the bubble. If that fails on the Vita, the add-on doesn't ship.
- **Running.** The service runs for an FTP session, or for as long as VitaCompanion sharing is on. Ending an FTP session never stops a service that something else needs.
- **Sign-in.** QR code and link, no typed key. The Vita keeps one Tailscale identity, shared with the tailscale-vita demo.
- **VitaCompanion.** Sharing is off by default and asks first, because its ports have no password. VitDirStat never installs VitaCompanion or writes to ur0.
- **Restart.** VitaCompanion setup includes restarting the Vita. The progress is a file on the memory card, so the next launch continues from it.
- **Screenshots.** New installs don't load the kernel helper or open port 1339. Existing installs keep theirs.
- **Updates.** With Tailnet MCP installed, VitDirStat checks at launch and asks "New version available, update?". After "Not now" it asks again only for a newer version, and the skipped one stays in Settings.
- **Remove.** Deletes the app and leaves the Vita signed in. Signing out is a separate action.
- **Interrupted setup.** Nothing shows at the next launch. A partial download is deleted, and pressing the row continues from the first unfinished step.
- **QR screens.** A square box with the heading, code and link centered, and the button hints on the left.

## Release gate

v1.1.0 is ready only when all of these pass on the same commit. A skipped test counts as a failure.

1. The host tests: `cargo test -p vitdirstat-core` and `node --test test/*.test.mts`.
2. The existing device suites on the Vita, for regressions.
3. New device tests for the add-on, all on the Vita:
   - VitDirStat starts the service without the bubble, including after a restart of the Vita.
   - QR sign-in works from a signed-out state.
   - Download, hash check, install, update and remove work, and so does each failure the mockup shows.
   - VitaCompanion setup continues after the restart, both when VitaCompanion runs and when it doesn't.
   - Sharing opens both ports, turning it off closes them, and the choice survives a restart.
   - Twenty 5 MB transfers each way, with a second FTP client connected, cause no reboots and every file arrives intact.
   - The service runs for an hour, then recovers from sleep and from a Wi-Fi change.
   - An existing install, with its identity and screenshots, survives an update.
4. Tailnet MCP's own suite, on the exact release VitDirStat downloads.

Liam approves each run that installs, deletes, restarts the Vita or signs it out. The first two add-on tests run before the rest is built, because the design depends on them.
