# Pyrovision Host

The desktop control panel and tray app: pick what the TV sees, watch latency and health, and
pair TVs. It's a Tauri 2 app with a Rust backend and a vanilla TypeScript + Vite UI. It serves
the Pyrovision link to the TV app (an HTTP and WebSocket API on the local network,
`core/src/link.rs`) and drives Pyrovision Engine through the engine's web API
(`engine/README.md`). The link has no separate protocol document: its routes and rules are in
`core/src/link.rs`, the bodies in `core/src/model.rs`, and `core/tests/link_api.rs` exercises
them.

## Build

You need Rust 1.90 or later (`rust-version` in `Cargo.toml`; not tested below 1.100) and Node
20.19 or later in 20.x, or 22.12 and later (what Vite needs). On Linux you also need
webkit2gtk-4.1 and libayatana-appindicator. The project's own builds use Rust 1.100.0 and Node 24.
The 7-day dependency cooldown in the repository's `.cargo/config.toml`
(`registry.global-min-publish-age`) is stable from Cargo 1.100 (Cargo's changelog); older Cargo
doesn't apply it.

```
npm ci
npm run build                       # UI into dist/ (the app embeds it)
cargo test --workspace --locked     # backend tests, no desktop or engine needed
npx tauri build --bundles deb,appimage
```

Bundles land in `target/release/bundle/` (`deb/`, `appimage/`; `rpm` is also configured).
`npx tauri build --no-bundle` builds only the binary, `target/release/pyrovision-host`, with the
UI embedded. A plain `cargo build --release` would point it at the dev server instead.

**Arch.** The Host is part of the one `pyrovision` package, built with the engine from
`engine/packaging/arch/PKGBUILD` (one package, one version): `/usr/bin/pyrovision`, its desktop
entry and icons. `/usr/bin/pyrovision-host` is a link to it for older autostart entries and key
bindings. The package replaces an AppImage install.

**Windows.** Since 0.2.0 the app is part of the engine's MSI, driven by its setup EXE
(`PyrovisionSetup.exe`, engine patch 0077). It installs as `pyrovision.exe` in
`C:\Program Files\Pyrovision`, with one Apps entry and one Start entry, both "Pyrovision". Build
it with `npx tauri build --no-bundle` (`tauri.windows.conf.json` names the program Pyrovision
and turns bundling off), then pass the folder of `pyrovision-host.exe` to the engine's
configure as `PYROVISION_HOST_DIR`. The installer checks for WebView2 and makes the firewall
rules with `pyrovision --admin firewall`; a full uninstall removes them again. Elevated work on
Windows is the installed app relaunched with `--admin <verb>` (`core/src/platform/admin.rs`),
which checks the verb and its arguments strictly; no verb installs a given file.

**Licences.** Pyrovision Host is free software under the GNU GPL version 3 only (`LICENSE`, the same text as
the repository's `LICENSE`; `NOTICE`).

`THIRD-PARTY-NOTICES` (the licence texts of every crate and bundled npm package, shipped next to
`LICENSE` and `NOTICE` in each bundle and the Arch package) is generated from the lock files.
After changing `Cargo.lock` or `package-lock.json`, run `scripts/host-notices.py` from the
repository root (not `host/app/scripts/`; it works offline but needs the crates fetched and
`npm ci`) and commit the result. `scripts/host-notices.py --check` fails while it's out of date.

The Windows build links Microsoft's WebView2 loader, a library from Microsoft's WebView2 SDK. The
crate `webview2-com-sys` ships it prebuilt as `WebView2LoaderStatic.lib`; on the msvc target it
is linked statically into the program (on other targets the crate links `WebView2Loader.dll`
instead). At run time the loader finds the WebView2 runtime installed on Windows; the setup runs
Microsoft's bootstrapper when the runtime is missing. The loader is Microsoft's code; its source
is not part of this repository.

## Run

```
npx tauri dev                       # dev server with hot reload
target/release/pyrovision-host      # or /usr/bin/pyrovision; --minimized starts in the tray
```

Only one copy runs (`tauri-plugin-single-instance`: a D-Bus name on Linux, a named mutex on
Windows). Starting it again brings the running window to the front instead of starting a second link
server.

### The engine's lifecycle

The Host and the engine are two processes but one product, and the Host runs the engine. At
start, the Host starts the engine's service (`pyrovision-engine.service`, a systemd user unit)
if it's installed and not running. **Start Pyrovision at login** (Settings) is one switch for
both the Host's autostart entry and the engine's unit. Settings > Pyrovision Engine and the tray
can restart the engine; on Linux a restart reloads the unit first, so it picks up a binary an
update replaced. **Stop the engine on quit** (off by default) makes the tray's Quit stop the
engine too; otherwise the engine keeps serving paired TVs and Moonlight clients without the
Host. Closing the window never quits.

### Updates

**Update checks** (on by default) are under Settings › Updates: "Check for updates
automatically" and **Check now**. A check is two HTTPS GETs of public files: the
`manifest.json` (`update_check::MANIFEST_URL`) and its minisign signature (+ `.minisig`). They
carry `User-Agent: Pyrovision-Host` and nothing else of the PC's: no cookies, query, identifiers,
version or OS. The Host checks 1 to 10
minutes after it starts, then once a day, and never while a stream runs. It ignores a manifest
that is unsigned, badly signed (`update_check::PUBLIC_KEY`) or older than the newest it has
accepted. When a newer version exists, the tray and Settings › Updates show "Version X is
available" with the notes and **Download**, which opens the release page in the browser. Paired
TVs hear about a newer TV app through `status.update` (link v1.12).

**Installing on Arch.** Settings > Updates installs a `pyrovision` package from a file or folder
on the PC; the Host downloads nothing itself. It copies the package into the root
auto-installer's inbox (`/var/lib/pyrovision-installer/inbox`), shows the result from
`/var/lib/pyrovision-installer/status.json`, restarts the engine and offers **Restart Pyrovision
Host**. A file the signed manifest lists must match its sha256. After an upgrade by another
route (pacman by hand, for example), the Host restarts itself into the new program as soon as
nothing is in use. The installer's
setup and rules are in `engine/README.md`, "The root auto-installer".

**Windows.** The tester runs the downloaded installer. It asks for UAC once and replaces the
installed Host in Program Files; the Tauri updater isn't used yet. The Host doesn't check that
installer's sha256.

### Two graphics chips (iGPU plus graphics card)

Many PCs have two: the processor's own graphics (iGPU) and a graphics card. On Linux both
can use one driver (amdgpu on a Ryzen with a Radeon), so the vendor doesn't tell them apart.
A stream works best when one chip draws the desktop and encodes it:

- Plug the monitors into the graphics card, not the board's outputs.
- In the BIOS, make the graphics card the primary display (the setting's name varies:
  *Primary video adapter*, *Initial display output*). Hyprland draws on the boot display's chip.
- AV1 usually needs the graphics card: Ryzen iGPUs may only encode H.264 and HEVC.
  `vainfo --display drm --device <render node>` shows what each chip encodes.

Health › Graphics chip shows the chip the engine encodes on, once the engine logs its `render
device:` line (patch 0200; it gives PCI ids, the Host names the chip). It warns when the desktop
draws on another chip or on a chip without monitors (the BIOS setting above). Diagnostics list
each chip (`system.json`, `gpus`): PCI address, boot display, render node, connected outputs.

To choose the chip yourself, set `adapter_name` in the engine's `engine.conf` to the chip's
`/dev/dri/by-path/pci-<address>-render` link (`ls -l /dev/dri/by-path` lists them). Never use
`/dev/dri/renderD128` or `card1`: the numbers can swap between boots. Hyprland's own
`AQ_DRM_DEVICES` is the exception: it splits its list on `:`, which every by-path name has. Use
a udev link without `:` there, or `/dev/dri/cardN` (a full path: a bare `cardN` is ignored;
check the number after each boot).

### Local records and diagnostics

Nothing here is sent anywhere (no personal information is collected by us or sent to us; the
only request the Host makes on its own is the update check above). The Host's state directory is
`${XDG_STATE_HOME:-$HOME/.local/state}/pyrovision/` on Linux and `%LOCALAPPDATA%\Pyrovision\`
on Windows (`store::state_dir`); it holds:

- `set-stay-awake`: the stay-awake marker, shared with the engine's session hook
  (`engine/packaging/arch/pyrovision-stream`).
- `sessions.jsonl`: one JSON line per stream session, written when it ends
  (`core/src/session_log.rs`): times, client, codec, mode, bitrate, host latency, dropped frames,
  how it ended and the versions. It's kept under 512 KiB by dropping the oldest lines.
- `crash/crash-<unix>-<pid>-<n>.txt`: a panic in the Host, with its message, place, backtrace,
  version and commit (`core/src/crash.rs`; the newest 20 are kept). Release builds are
  stripped, so their backtraces show addresses, not names.

The Host's first log line is its version and commit (`core/build.rs`: git's commit,
`PYROVISION_COMMIT` to override, else `unknown`). On Linux the engine logs to its journal
(`journalctl --user -u pyrovision-engine.service`). The Host logs to its own
(`journalctl --user -t pyrovision`, or `-t pyrovision-host` from an entry older than 0.2.0). On
Windows they're the engine's `sunshine.log` and the Host's
`%LOCALAPPDATA%\Pyrovision\host.log` (capped, with one older `host.log.1` kept). Command and launch
errors never show an app's arguments or environment (`core/src/platform/command.rs`).

`pyrovision-host --diagnostics <folder> [--redact | --no-redact]` writes a bundle and exits before
Tauri starts: no window, nothing started, `host.json` only read (`core/src/diagnostics.rs`). The
bundle is a new folder, `pyrovision-diagnostics-<UTC time>` (mode 700), of plain-text files. It
has a summary, the link status, Health, the system (OS, CPU, GPUs, monitors), the Host's and the
engine's config with secrets hidden, both logs, `sessions.jsonl`, the newest 10 crash files, and a
`README.txt` that lists them and says what was removed.

Secrets are never in it, redacted or not: the engine's key (its API listens on 127.0.0.1 only
and needs the key, which changes on every start), link and pairing tokens and their
hashes, private keys, an app's arguments, working folder and environment values, window titles,
the program list and the machine id. Personal details (user and computer names, home folder
accounts, email addresses, device names, IP and MAC addresses, Wi-Fi names, serial numbers)
become numbered placeholders such as `<user-1>`, the same number for the same value in every
file. The scrub can miss a secret nothing names (`the token is x`) and encoded forms
(`%2Fhome%2Fjane`), so read the logs before you share them. On a terminal it asks before
removing the details it found; in a script or on Windows it removes them unless given
`--no-redact`.

### Send a report… (testers)

Settings › Report a problem and the Health page have **Send a report…** (`core/src/report.rs`).
It's the `--diagnostics` bundle with a dialog, and it sends nothing. The dialog lists every file
(**View** shows its text exactly as it will be saved). It has a box per kind of personal detail,
ticked by default; secrets go whatever is ticked. **Save the report** writes
`pyrovision-report-<UTC time>.zip` to the state directory's `reports/` and keeps the newest 10.
**Open form** opens the private tester repository's issue form
(`https://github.com/Pyrovisionstreamer/pyrovision-tester-reports/issues/new`) with the versions
and system filled in, after checking the URL against an allowlist (`report::check_issue_url`).
**Show the file** opens the folder, so the tester can drag the zip into the form.

The Host holds no GitHub token or credential: the tester submits the issue signed in as
themselves.

## Layout

| Path | What |
|---|---|
| `core/` | `pyrovision-host-core`: everything testable, no Tauri |
| `core/src/platform/` | The OS traits (`Outputs`, `Windows`, `Thumbnails`, `Power`, `EngineService`, `Firewall`, `Autostart`, `Opener`) with `linux/` (Hyprland, GNOME, KDE, grim, Omarchy, systemd, ufw, XDG autostart), `windows.rs` and `windows/` (DisplayConfig, Win32, GDI, netsh, Task Scheduler) and `fake.rs` |
| `core/src/engine.rs` | Engine API client: the bearer key from the engine's control file, loopback only, its self-signed cert accepted |
| `core/src/host.rs` | The service: sources, switching with auto stream refresh, status and the disconnect watchdog, pairing, profiles, settings, health, the engine's lifecycle, updates |
| `core/src/updates.rs` | Local updates: package names, pacman's version order, the inbox copy, `status.json` |
| `core/src/update_check.rs`, `host_update_check.rs` | The update check: the signed manifest, version comparison, the schedule, the two GETs; the loop, Settings view, Health line, TV `status.update` |
| `core/src/link.rs` | The Pyrovision link (axum, WebSocket events, LAN-only, bearer tokens) |
| `core/src/names.rs` | EDID display ids and default friendly names |
| `core/src/store.rs` | `host.json` (`$XDG_CONFIG_HOME/pyrovision/`, `%APPDATA%\Pyrovision\`) and the state directory |
| `core/src/session_log.rs`, `crash.rs`, `diagnostics.rs` | `sessions.jsonl`, crash files and the `--diagnostics` bundle (redaction included) |
| `core/src/report.rs` | Send a report…: the previewed draft, the zip, the prefilled tester-repo issue URL and its allowlist |
| `core/tests/` | Integration tests against a mock engine and the fake platform |
| `src-tauri/` | The Tauri shell: commands, tray, link server and mDNS startup |
| `src/` | The UI (no framework): `main.ts` pages, `api.ts` backend calls, `mock.ts` |
| `scripts/` | `icons.sh` (icons from `src-tauri/icons/*.svg`), `check-windows.sh` |

## How it works

- **Displays** are keyed by EDID (`edid:<make>:<model>:<serial>`, or the connector when the
  serial is missing or repeats); switching calls the engine's `POST /api/display`.
- **Programs** go to the Pyrovision screen, `PYRO-1`: a Hyprland headless output (or the
  Windows Virtual Display Driver monitor) with refresh = 2 × fps. The previous program goes back
  where it was.
- **Pairing** (link v1.1, `POST /v1/moonlight/pin`): the TV sends Moonlight's PIN over the link
  and the Host submits it to the engine, so nothing is typed on the PC. A plain Moonlight shows
  up under Devices › Moonlight with a PIN field. The PIN is never logged.
- **Watchdog**: while the engine streams, the Host wakes the displays and keeps the PC awake;
  afterwards it restores idle and sends moved programs home.
- **Profiles** write `max_bitrate` (and any extra keys) into the engine config; they apply from
  the next engine restart.
- **Health** checks the engine, the firewall (ufw on Linux, rules on every profile on Windows),
  autostart, the pacman pin and, on Windows, the virtual display driver. Fixes run only from a
  click, one at a time, and Health checks again after each.
