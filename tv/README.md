# Pyrovision TV

The Android TV, Fire TV and phone client of Pyrovision: a TV-first home screen and in-stream
menu that talk to Pyrovision Host over the Pyrovision link (`docs/link-api.md`). The picture
comes from Pyrovision Engine over the stream protocol. The app is a fork of Moonlight for
Android; "Built on" at the end lists the upstream projects.

## Build

You need JDK 17 and the Android SDK with these packages (the same set as
`.gitea/workflows/tv-app.yml`):

```sh
sdkmanager "platforms;android-37.0" "build-tools;37.0.0" "ndk;30.0.16248370"
```

```sh
cd tv
export JAVA_HOME=~/.local/share/android-build/jdk17
echo "sdk.dir=$HOME/.local/share/android-build/sdk" > local.properties   # not committed
./gradlew assembleDebug assembleRelease testDebugUnitTest
```

Outputs:

| APK | Package | Path |
|---|---|---|
| debug | `ca.pyrovision.tv.debug` ("Pyrovision (Debug)") | `app/build/outputs/apk/debug/app-debug.apk` |
| release | `ca.pyrovision.tv` ("Pyrovision") | `app/build/outputs/apk/release/app-release.apk` |

ABIs: release armeabi-v7a (Fire TV's userspace is 32-bit) and arm64-v8a only
(`ndk.abiFilters` in `app/build.gradle`); debug also x86 and x86_64, for the emulator.

**Release signing.** `tools/make-release-key.sh` creates a key in
`~/.local/share/pyrovision/keys/` (outside the repository) and a `release.properties` that
`app/build.gradle` reads. Without it the release APK is built unsigned, as in CI. Never commit
keys. `-Ppyro.signing=env` signs the sideload build with the `PYRO_RELEASE_*` variables, and
`none` builds it unsigned. The Play build (below) is unsigned unless you ask:
`-Ppyro.signing=home` signs it with `play-upload.properties` from the keys folder (the Play
upload key), and `-Ppyro.signing=env` with the `PYRO_UPLOAD_*` variables. `docs/release.md`,
"TV signing keys", has the table, the variables and the three key roles.

**Play build.** `./gradlew -Ppyro.store=play assembleRelease` (or `bundleRelease`) makes the
build for Google Play. In it `BuildConfig.UPDATE_NOTICES` is false. Home never shows the
"TV app X available" pill, and `UpdateActivity` (the release page's QR code and Open page)
closes at once: Play handles updates there. The
app still reports its version to the Host (`POST /v1/client/app`). Without the property you get
the sideload build; any other value fails the build. It's a Gradle property, not a product
flavor, so task names and output paths stay the same. Pass it to `testDebugUnitTest` too, since
`StoreBuildTest` checks the flag against it.

## Install

```sh
adb connect <tv-ip>:5555        # Fire TV: Settings > My Fire TV > Developer options > ADB debugging
adb install -r app/build/outputs/apk/release/app-release.apk
```

It installs next to the upstream client (see "Built on"). On a Fire TV it shows up in "Your
apps".

## First run

1. With no Pyrovision host paired, the app opens Pyrovision pairing. Pick the PC; the TV shows
   a 4-digit code; approve it in Pyrovision Host, and the home screen opens. If the PC can't be
   reached on the link port (TCP 47970, usually because of the PC's firewall), the TV says so
   and tries again every few seconds. Pairing starts by itself once the port answers.
2. To pair again later: Settings › PC & connection › Pair a PC.
3. The stream pairs by itself (single pairing, link v1.1). If the PC isn't paired for streaming
   yet, the home screen starts the stream pairing and sends its PIN through the link, so you type
   nothing on the PC. With an older Pyrovision Host, or if that fails, a PIN dialog appears; enter
   the PIN in the engine's web UI (the Sunshine web UI; see Built on). If the home screen was asked
   to start a stream, it starts once paired.

## Using it

- Home has Continue (the last stream), the host pill, the last session's latency, then
  Apps, Displays and Programs, and the Settings and Quit session chips. OK on a display or
  program switches the PC to it and starts or resumes the Desktop stream. OK on an app asks the
  Host to start it, and the stream starts once the app's window is ready.
- **The in-stream menu** opens when you hold Back, press the remote's Menu key, or press
  Select+Start on a gamepad. In it you can start an app, switch displays and programs without
  reconnecting, or rename a display (hold OK or A). You can also change resolution or bitrate
  (this reconnects), or Quit session, which ends the app on the PC so it can sleep. Back closes
  the menu.
- **Keyboard and mouse mapping** (a menu row, off by default) lets the gamepad play a game that
  only takes keyboard and mouse. It needs the stream of a paired Pyrovision Host and is kept
  per game and PC. Hold Start to pause it for that gamepad. The layout is fixed:

  | Gamepad | Key or mouse |
  |---|---|
  | Left stick, right stick | W/A/S/D, mouse |
  | RT, LT | left and right mouse button |
  | A, B, X, Y | Space, C, R, E |
  | LB, RB, L3, R3 | Q, F, Shift, V |
  | D-pad up, right, down, left | 1 to 4 |
  | Start, Select | Esc, Tab |

- The Guide button row in the menu sends one Guide press for the first gamepad. A pad with
  neither a Guide nor a Select button also has Start+RB for it.
- To quit the stream with a gamepad, hold Start+Select+LB+RB together. If Start and Select
  go down first, the stream menu opens instead.
- On a phone, the menu's On-screen keyboard row (touch devices only) shows or hides
  the phone's keyboard, and its keys go to the PC. Back while the keyboard is up closes the
  keyboard, not the stream.
- The remote is the PC's keyboard during a stream: the arrows are arrow keys and OK is
  Enter, so it can answer a dialog or Windows' UAC prompt. Back and Menu stay on the TV. A
  gamepad stays a gamepad.
- After a stream with issues, Home shows a small card once: "Noticed issues during your last
  stream? Here's why." It opens the likely cause, one suggestion and the figures. The numbers
  stay on the TV. The analysis is adapted from Nightjar's stream health check (RamazanKara,
  https://github.com/RamazanKara/Rubylight, GPL-3.0-only; credited in `NOTICE`).
- When the PC ends the stream (the app quits, End stream in Pyrovision Host, the engine
  stops), the TV returns to Home and says "The PC ended the stream."
- When the connection is lost, the stream reconnects by itself (Settings › PC & connection ›
  Reconnect when the network drops, on by default). "Connection lost, reconnecting…" shows over
  the last picture while the TV checks the PC for up to 10 s. Once the PC answers, the stream
  resumes the same app; it never launches or quits one. Back, B or Escape leave at any point. It
  doesn't reconnect after an end on purpose, running out of graphics memory, a decoder failure,
  lost pairing, or when the app is in the background or the TV is asleep.
- **The latency badge** shows host + network + decode: green below 10 ms, amber below 20, red
  above. It shows with the menu; turn on "Show performance stats" to keep it on screen. "Stats
  details" in the menu adds the full stream stats.
- **Auto bitrate** (Wi-Fi and Ethernet) starts at 0.9 × the last good bitrate on this network (40
  Mbps the first time) and follows latency and lost frames from there. Changes apply live, without
  a reconnect, on an engine that supports it. Pick a fixed bitrate in the menu to turn it off.
- Frame pacing, in the menu: Lowest delay (the default) or Smooth (reconnects).
- **Test network** (Settings › PC & connection) measures how fast the PC's packets reach this
  device with the engine's UDP probe. On Ethernet, Home runs it by itself when the cable, adapter
  or PC changes, and says once when the link is slow. A USB-C hub plugged in after the monitor
  runs on USB 2.0 at about 170 Mbps; the Fire TV's adapter is 100 Mbps. Each result shows on the
  device's row in Pyrovision Host.
- On Wi-Fi the TV tells the engine its link (engine patch 0152). The engine then spreads each
  frame at a pace that follows the link instead of sending it as one burst (engine/README.md
  "Wi-Fi pacing").

## Code layout

One namespace, `ca.pyrovision.tv`. Code written for Pyrovision sits in the root package and in
`link`, `settings`, `stream`, `ui`, `pyrowave`, `netcheck`, `report`, `update` and `licences`.
Everything from upstream is under `ca.pyrovision.tv.core`, mapped one-to-one from
`com.limelight.X` to `ca.pyrovision.tv.core.X`, so upstream diffs still line up once
`com/limelight` is rewritten to `ca/pyrovision/tv/core`.

| Package | Contents |
|---|---|
| root | `HomeActivity`, `PairActivity`, Moonlight pairing from Home and the PIN relay |
| `link/` | The Pyrovision link client: HTTP calls, the event socket, discovery, pairing, stored token |
| `stream/` | The in-stream menu and badge, auto bitrate, reconnects, codec choice, input helpers |
| `pyrowave/` | PyroWave capability checks, decode path choice and the native renderer bridge |
| `netcheck/` | Test network |
| `core/` | moonlight-android 12.2's code (was `com.limelight`): `Game`, `nvstream/`, `binding/`, `computers/` |

PyroWave decoding is native: `jni/pyrowave-renderer` holds the renderer and frame parser.
`libpyrowave-shared.so` is built by `tools/build-pyrowave.sh` from pinned PyroWave 186f0393 plus
three patches: a bounds check from Vibepollo and upstream's two decoder fixes. Its provenance is
in `prebuilt/README.md` and `prebuilt/PROVENANCE`.

## Tests

- `./gradlew testDebugUnitTest`: JVM tests for the link client, pairing, auto bitrate (with
  replays of a recorded Fire TV sweep), codec choice, reconnect rules, PyroWave capability rules
  and the persisted names.
- `tools/test-pyrowave-native.sh`: host tests (g++, ASan/UBSan) of the native PyroWave code that
  Gradle doesn't run: the frame parser, the decode-unit bridge, Frame send and the self-test's
  reference frame and timing.
- `tools/build-pyrowave.sh --check app/src/main/jni/pyrowave-renderer/prebuilt`: rebuilds
  `libpyrowave-shared.so` and compares it with the checked-in libraries, as CI's `tv-app /
  pyrowave` does.
- `tools/test-pyrowave-decode.sh` (needs a Vulkan device) decodes a frame on both decode paths
  and judges the self-test's reference frame; `tools/make-pyrowave-reference.sh` makes that
  frame. `build-pyrowave.sh`, `test-pyrowave-decode.sh` and `make-pyrowave-reference.sh` are
  heavy: run one at a time.

## Changed vs upstream

See `NOTICE`. Credits for code adapted from other GPL-3.0 projects (Nightjar and Rubylight by
RamazanKara, Moonlight V+, Artemis, Nonary's forks) are at the end of `NOTICE` and in Settings ›
About › Open-source licences. In short:

- new identity and defaults (1080p60, Automatic video format, 40 Mbps, exact 60 Hz modes);
- the new `ca.pyrovision.tv` code, and hooks for it in upstream's stream activity, decoder and
  controller handling;
- Moonlight's PC grid, app grid, Add PC, Help WebView and launcher shortcuts removed, and the
  root flavor dropped;
- upstream's `com.limelight` packages moved to `ca.pyrovision.tv.core`.

## Built on

- **[Moonlight](https://github.com/moonlight-stream/moonlight-android)** (moonlight-android v12.2,
  GPL-3.0): the open-source game-stream client this app is forked from. Its code is vendored as
  plain files (`README.upstream` is its own README, `UPSTREAM` records the commits, `NOTICE` lists
  what we changed); the code-layout notes above name its packages and classes.
- **[Sunshine](https://github.com/LizardByte/Sunshine)** (LizardByte, GPL-3.0): the open-source
  game-stream host that Pyrovision Engine is built on. The picture reaches the TV over its
  GameStream-compatible protocol, and its web UI is where an older Host's PIN is entered.

