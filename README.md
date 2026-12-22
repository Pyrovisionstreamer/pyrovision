# Pyrovision

Pyrovision shows your PC's screen and sound on your TV or phone over your home network, with
low latency: the desktop, your apps and your games.

Pyrovision has three parts:

- **Pyrovision Engine** (`engine/`): captures and encodes the PC's screen and audio. It is
  [Vibepollo](https://github.com/Nonary/vibepollo) (a Sunshine/Apollo fork) with the patches in
  `engine/patches/`, and streams HEVC/H.264 through NVENC or VA-API, or PyroWave (a wavelet codec
  for wired, low-latency links) to devices that can decode it.
- **Pyrovision Host** (`host/app/`): the tray app and control panel on the PC. It runs the
  engine, pairs devices, and switches monitors and programs from the TV.
- **Pyrovision TV** (`tv/`): the Android TV / Fire TV / phone app, a fork of Moonlight for
  Android.

## Status

Pyrovision is pre-release software for testers; `VERSION` has the current version. It runs on
Linux (Arch or Omarchy with Hyprland) with an AMD or NVIDIA GPU. A Windows host installer and a
Windows ARM64 client with PyroWave decoding are in testing. Apple clients aren't built yet.

It has been tested with an RX 9000-series GPU on Linux and an RTX 30-series GPU (on Linux, then
in a Windows VM), streaming to a Fire TV Stick 4K Max, a Hisense 50U68G and a OnePlus 12. Host
processing takes about 2.5 ms at 1080p60 HEVC; host, network and decode together came to
about 15 ms on the Hisense over Wi-Fi, before the TV's own display delay.

## About this repository

Pyrovision is developed in a private repository. Source snapshots are published from it to
https://github.com/Pyrovisionstreamer/pyrovision, and they contain:

- `engine/`, `tv/` and `host/` (Pyrovision Host);
- `client/`: the Windows client's patches to Moonlight for Windows (GPL version 3) and to
  PyroWave (MIT), and the scripts that make and package them. `client/LICENSES.md` says which
  licence each file follows;
- `tools/latency/`, most of `scripts/ci/`, `scripts/release.py` and `scripts/host-notices.py`
  (which writes the Host's third-party notices);
- `.cargo/config.toml` (the Host's dependency cooldown), the licence files, and the two
  workflows that build the released packages (`.gitea/workflows/engine.yml` and `release.yml`).

The design notes, measurements and CI configuration (`docs/` and the rest of `.gitea/`) stay
private, so some paths named in these files exist only in the private repository.

| Path | Contents |
|---|---|
| `engine/` | The engine patch queue, its packaging and the root auto-installer; see its README |
| `host/app/` | Pyrovision Host, the desktop app (Tauri); see its README |
| `engine/packaging/arch/pyrovision-stream` | The session hook script the engine package installs (wakes the monitors, holds off idle while streaming) |
| `tv/` | Pyrovision TV; see its README |
| `tools/`, `scripts/` | Latency tools, CI checks, release and notices scripts |

## Licence

Pyrovision Engine, Pyrovision TV and Pyrovision Host are free software under the GNU GPL version 3
only (`LICENSE`; the TV app's `tv/LICENSE.txt` and `tv/NOTICE`, the engine's `engine/NOTICE`, the
Host's `host/app/LICENSE` and `host/app/NOTICE`). Each package carries the full text, and so does
Settings › Licence in the app. The GPL covers the code, not the name: forks may
use the code but must rename and remove the logo.

Pyrovision is not affiliated with Microsoft, Sony or Nintendo.

Credits: Pyrovision TV adapts GPL-3.0 code from Nightjar and Rubylight by RamazanKara
(https://github.com/RamazanKara/Rubylight; automatic stream recovery, decoder fixes and the
after-stream report's analysis) and other Moonlight forks; the engine's patches adapt parts of
Rubylight too. `tv/NOTICE` and `engine/NOTICE` list each one.

## Install on Arch (Omarchy / Hyprland, AMD or NVIDIA)

On the PC, Pyrovision runs as two processes: the engine (`pyrovision-engine`, a user service
that captures and encodes) and Pyrovision Host (`pyrovision`, the tray app and control panel,
which runs the engine). Both come from one package, `pyrovision`, built by
`engine/packaging/arch/PKGBUILD`:

```
cd engine/packaging/arch && _cuda_architectures=86 makepkg    # 86 = an RTX 30 series card; other options: the PKGBUILD header
sudo pacman -U pyrovision-2:*-x86_64.pkg.tar.zst
pyrovision          # starts the engine; Settings: "Start Pyrovision at login"
```

Once the root auto-installer is set up (`sudo /usr/share/pyrovision/installer/setup-installer.sh`),
later versions install from the Host under Settings > Updates. See `engine/README.md` ("Arch
packages", "The root auto-installer") and `host/app/README.md` for details. The Windows
installer goes to testers only; `engine/scripts/build-windows.sh` shows how it's built.

## Uninstall (Linux)

`sudo pacman -R pyrovision` removes the package's files and then prints the list below. Nothing
else is deleted for you: each item stays until you remove it. Every line is a command or a `#`
comment, so you can paste a block whole.

The root auto-installer, if you set it up. Until you remove it, its path unit stays enabled
and installs, as root, any `pyrovision` package dropped in its inbox:

```
sudo systemctl disable --now pyrovision-engine-install.path
sudo rm -f /etc/systemd/system/pyrovision-engine-install.path
sudo rm -f /etc/systemd/system/pyrovision-engine-install.service
sudo systemctl daemon-reload
# The checker
sudo rm -rf /usr/local/lib/pyrovision-installer
# Its inbox, work folder and status.json
sudo rm -rf /var/lib/pyrovision-installer
```

In your own account, without sudo. Quit Pyrovision first (tray icon, Quit), because a running
app writes its settings again. Then stop the engine and remove the files:

```
# Quit the app (the tray's Quit does the same)
pkill -x pyrovision
pkill -x pyrovision-host
# Stop the engine, if it still runs
systemctl --user stop pyrovision-engine.service
# The engine's start-at-login link, now pointing at nothing
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/graphical-session.target.wants/pyrovision-engine.service"
# The app's "Start Pyrovision at login" entry
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/pyrovision-host.desktop"
# Reports and stream markers
rm -rf "${XDG_STATE_HOME:-$HOME/.local/state}/pyrovision"
# The app window's web data
rm -rf "${XDG_DATA_HOME:-$HOME/.local/share}/app.pyrovision.host"
# The pairing identity and settings: see below
# rm -rf "${XDG_CONFIG_HOME:-$HOME/.config}/pyrovision"
```

`~/.config/pyrovision` (under `$XDG_CONFIG_HOME` if you set it) holds the engine's pairing
identity (its certificate and the paired devices) and settings, and the app's settings.
Without it you have to pair every TV and phone again, so the command is commented out: remove
the `#` when you mean it. If you opened the firewall for Pyrovision, `sudo ufw status
numbered` lists its rules and `sudo ufw delete <number>` removes one.

## Install the TV app

Install the APK (from a release, or `tv/app/build/outputs/apk/release/app-release.apk` after a
build) with `adb install -r app-release.apk`. On a Fire TV it shows up in "Your apps". With the
Host running on the PC, the app finds it and asks to pair; approve the device in the Host. See
`tv/README.md` for details.

If the firewall blocks the stream, the Host's health card says so and shows the command that
opens it to your local network.
