# Tailvita MCP add-on (v1.1.0)

VitDirStat installs and controls Tailvita MCP, the app in the `tailvita-mcp` repo that puts the Vita on a tailnet. VitDirStat 1.1.0 is based on Tailvita MCP 1.0.1, so it ships only once that release is published. The two apps have separate version numbers. The app has every part below and passes its host tests, but most device tests in the release gate haven't run. `spec.md` describes how it's built, and the mockup shows every screen.

## What each repo owns

| | tailvita-mcp | VitDirStat |
|---|---|---|
| Sign-in | creates the link, keeps the identity | shows the link as a QR code |
| VitaCompanion setup | downloads, copies and adds VitaCompanion to the taiHEN config, and keeps the progress | shows the warning and each step, offers the restart |
| VitaCompanion ports | opens and closes 1337 and 1338 | has the switch |
| Releases | the VPK, and a file with its version, API version, size and SHA-256 | downloads, checks and installs them |

Tailvita MCP also works on its own, with its own screen. VitDirStat learns everything through the local API in `tailnet/API.md`, version 2, and never reads the config or the identity.

## Rules

- **Finding it.** "Start FTP over Tailnet" always shows in the Connect group, with "Set up" until Tailvita MCP is installed. Settings has a Tailvita MCP row and a VitaCompanion over Tailnet row.
- **Firmware.** 3.60, 3.65, 3.67 and 3.68. The row is greyed on anything else, because the SceShell module doesn't know those versions.
- **Download.** HTTPS from published GitHub releases only, never drafts, pre-releases or commits. VitDirStat takes the newest release with an API version it knows, so a later Tailvita MCP can't break an older VitDirStat. `tailnet/API.md` says how to find it. The SHA-256 must match before anything is installed.
- **Starting it.** VitDirStat starts the service itself and never opens the bubble. It follows the numbered start steps in `tailnet/API.md` and stays open until the service answers. If that fails on the Vita, the add-on doesn't ship. If an older SceShell module is still loaded, it asks for a restart.
- **Running.** The service runs for an FTP session, or for as long as VitaCompanion sharing is on. Starting an FTP session names VitDirStat by its title ID, so the service can drop the session if the app closes. Ending an FTP session never stops a service that something else needs. Only USB mode, an update and a removal stop it outright, and after the first two VitDirStat starts it again if sharing was on.
- **Sign-in.** QR code and link, no typed key. The Vita keeps one Tailscale identity, shared with the tailscale-vita demo.
- **VitaCompanion.** Tailvita MCP installs it, never VitDirStat itself. It installs a build of 1.08 derived from devnoname120's, which reserves 256 KiB in SceShell instead of 1 MiB. A screen first warns that the build is derived from devnoname120's and that neither devnoname120 nor VitDirStat supports it, that its ports have no password, and that its kernel plugin loads at every boot. The steps then show a spinner while they run, with what they're doing on a muted line under them, and a white dot and a bold label once done. Installing Tailvita MCP itself only asks to confirm the version. Sharing is off by default and asks first.
- **Restart.** VitaCompanion setup includes restarting the Vita. The progress is a file on the memory card, so the next launch continues from it. Restart Vita is refused while the files or the config lines are missing. After sharing is turned on, the same page shows how to connect a computer.
- **Screenshots.** New installs don't load the kernel helper or open port 1339. Existing installs keep theirs, also when VitDirStat starts the service before the bubble has been opened.
- **Updates.** With Tailvita MCP installed, VitDirStat checks at launch and asks "New version available, update?". After "Not now" it asks again only for a newer version, and the skipped one stays in Settings. If the installed Tailvita MCP has a newer API version than VitDirStat knows, VitDirStat never downgrades it. The Tailnet FTP and Tailvita MCP rows say "Update VitDirStat first", and only Remove still works.
- **Remove.** Deletes the app and leaves the Vita signed in. Signing out is a separate action and needs the tailnet up, because Tailscale has to hear about it. If Tailscale doesn't confirm it, a toast says that the Vita may still be signed in.
- **Interrupted install or sign-in.** Nothing shows at the next launch. A partial download is deleted, and pressing the row continues from the first unfinished step.
- **QR screens.** A square box with the heading, code and link centered, and the button hints on the left.

## Release gate

v1.1.0 is ready only when all of these pass on the same commit. A skipped test counts as a failure.

1. The host tests: `cargo test -p vitdirstat-core` and `node --test test/*.test.mts`.
2. The existing device suites on the Vita, for regressions.
3. New device tests for the add-on, all on the Vita:
   - VitDirStat starts the service without the bubble, including after a restart of the Vita.
   - QR sign-in works from a signed-out state.
   - Download, hash check, install, update and remove work, and so does each failure the mockup shows.
   - VitaCompanion installs through Tailvita MCP, step by step, and setup continues after the restart, both when VitaCompanion runs and when it doesn't.
   - Sharing opens both ports, turning it off closes them, and the choice survives a restart.
   - Twenty 5 MB transfers each way, with a second FTP client connected, cause no reboots and every file arrives intact.
   - An existing install, with its identity and screenshots, survives an update.
4. Tailvita MCP's own suite, the 47 tests in its `tailnet/TESTS.md`, on the published 1.0.1 that VitDirStat downloads. Tests 35 and 36, the hour with sharing on and the recovery from sleep and a Wi-Fi change, aren't required for v1.1.0. The sign-in tests may run on 1.0.0, because 1.0.1 changes only the VitaCompanion installer. Test 43 picks from a test repo, so it needs a VitDirStat test build with a changeable repo address. The release build always uses the real one.

Liam approves each run that installs, deletes, restarts the Vita or signs it out. The first two add-on tests run first, because the design depends on them.

`node test/e2e_tailnet.mts --only <sections>` runs the add-on tests that need no hand on the Vita, one section at a time.
