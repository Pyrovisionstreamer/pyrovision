// In-memory backend for working on the UI in a browser (npm run dev). Not used in the app.
import type { AppDetail, AppEntry, Check, CodeDevice, DriverRowState, DriverView, MoonlightRequest, Pending, PickerApp, PvEvent, RedactGroup, ReportFile, ReportPreview, SteamLibrary, UiState } from "./api";

const listeners: ((e: PvEvent) => void)[] = [];
const emit = (t: string | PvEvent) => listeners.forEach((l) => l(typeof t === "string" ? { type: t } : t));

const lg = "edid:LG Electronics:LG ULTRAGEAR:521MXQPR8846";
const giga = "edid:GIGA-BYTE TECHNOLOGY CO., LTD.:G32QC:20380B006315";

const state: UiState = {
  status: {
    streaming: true,
    engine: { running: true, version: "2026.914.233613-pyrovision.1" },
    source: { kind: "program", id: "win:0x1001" },
    session: { client_name: "Basement Fire TV", app: "Steam Big Picture", width: 1920, height: 1080, fps: 60, codec: "hevc", bitrate_kbps: 40000 },
    latency_ms: { host_avg: 2.4, host_max: 4.1 },
    client: { device_name: "Basement Fire TV", network_ms: 1, network_var_ms: 0.3, decode_ms: 2.7, frames_dropped_pct: 0, bitrate_kbps: 40000,
      received_fps: 59.9, rendered_fps: 59.8, decoder: "OMX.amlogic.hevc.decoder.awesome2", idr_count: 3, wifi_rssi_dbm: -52,
      pacing: "latency", display_hz: 60, bitrate_control: "live" },
    health: "good",
  },
  sources: {
    displays: [
      { id: giga, name: "Desk left", connector: "DP-2", width: 2560, height: 1440, refresh: 59.94, active: false, thumbnail: "", default_name: "Monitor 1", model: "Gigabyte G32QC", hidden: false },
      { id: lg, name: "Big LG", connector: "DP-1", width: 2560, height: 1440, refresh: 164.958, active: false, thumbnail: "", default_name: "Monitor 2", model: "LG UltraGear", hidden: false },
    ],
    programs: [
      { id: "win:0x1001", name: "Steam", title: "Steam Big Picture", app: "steam", active: true, thumbnail: "", meta: "On the device's display" },
      { id: "win:0x1002", name: "Star Wars Episode I: Racer", title: "Star Wars Episode I: Racer", app: "steam_app_808910", active: false, thumbnail: "", meta: "Workspace 3 · Big LG" },
      { id: "win:0x1003", name: "Firefox", title: "Mozilla Firefox", app: "firefox", active: false, thumbnail: "", meta: "Workspace 2 · Desk left" },
      { id: "win:0x1004", name: "Claude Code", title: "◑ Pyrowave-tv-plan-prompt", app: "Alacritty", active: false, thumbnail: "", meta: "Workspace 1 · Desk left" },
    ],
    apps: [],
    screen: { width: 1920, height: 1080, refresh: 120, presets: [[1280, 720], [1920, 1080], [2560, 1440], [3840, 2160]], fps: 60, match_tv: false, exists: true },
  },
  current_label: "Program · Steam Big Picture",
  pending: [{ request_id: "r1", device_id: "tv-2", device_name: "Bedroom Google TV", code: "4821", expires_in: 280 }],
  devices: [
    { device_id: "tv-1", device_name: "Basement Fire TV", paired_at: 1760900000, last_seen: Math.floor(Date.now() / 1000) - 30,
      network_test: { transport: "ethernet", link_mbps: 95, clean_mbps: 0, at_least: false, host_limited: false,
        verdict: "slow_100", tested_at: Math.floor(Date.now() / 1000) - 7200 },
      encrypted: true, pair_again: false },
    { device_id: "phone-1", device_name: "Android phone", paired_at: 1761100000, last_seen: Math.floor(Date.now() / 1000) - 600,
      network_test: { transport: "ethernet", link_mbps: 171, clean_mbps: 0, at_least: false, host_limited: false,
        verdict: "slow_hub", tested_at: Math.floor(Date.now() / 1000) - 900 },
      encrypted: false, pair_again: false },
  ],
  profiles: [
    { id: "couch", name: "Games", description: "40 Mbps · Big Picture", max_bitrate_kbps: 40000, app: "Steam Big Picture", engine_config: {} },
    { id: "desktop", name: "Desktop", description: "Sharper text", max_bitrate_kbps: 50000, app: "Desktop", engine_config: {} },
    { id: "movie", name: "Movie", description: "Higher bitrate", max_bitrate_kbps: 60000, app: "Desktop", engine_config: {} },
  ],
  active_profile: "couch",
  settings: { link_port: 47970, host_name: "gaming-pc", host_id: "5f0c2b1e-1111-4222-8333-944455556666", platform: "mock", config_path: "~/.config/pyrovision/host.json" },
  health: [],
  autostart: false,
  engine: {
    service: "pyrovision-engine.service", installed: true, active: true, enabled: false,
    packages: { "pyrovision-engine": "2:0.1.0.e8-1", "pyrovision-host": "2:0.1.0.e8-1" }, system_package: null, host_version: "0.1.0",
  },
  stop_engine_on_quit: false,
  update: { state: "idle", version: null, message: null, results: [], host_restart_needed: false },
  update_folder: "~/Downloads",
  drivers: [],
  update_check: {
    auto: true, key_set: true, state: "ok", checked_at: Math.floor(Date.now() / 1000) - 3 * 3600, error: null,
    latest: "0.1.0.e9",
    available: {
      version: "0.1.0.e9", notes: "PyroWave on AMD GPUs. Faster pairing.", published: "2026-11-01",
      page_url: "https://github.com/Pyrovisionstreamer/pyrovision-testers/releases/tag/pyrovision-0.1.0.e9",
      components: [
        { component: "pyrovision", installed: "2:0.1.0.e8-1", available: "2:0.2.0-1" },
      ],
      managed_by: null,
      files: [{ name: "pyrovision-2:0.2.0-1-x86_64.pkg.tar.zst", sha256: "75ae7627d41e23decb9b31c5f5269ce066ae3a6ac7536198222df9d2bbb4c181" }],
    },
    page_url: "https://github.com/Pyrovisionstreamer/pyrovision-testers/releases/tag/pyrovision-0.1.0.e9",
    windows: false,
    install: null,
  },
  stream_screen: { policy: "match", monitor: null, workspace: "focused", refresh_cap: 240, keep_monitors_on: true, notice: true },
  engine_makes_screen: false,
  makes_screen: true,
  manages_windows: true,
  tray_shown: true,
};

// ------------------------------------------------------------ Apps (mock)

function entry(id: string, name: string, command: string, extra: Partial<AppEntry> = {}): AppEntry {
  return { id, name, command, working_dir: null, env: {}, icon: null, window: {}, start_timeout_s: 30, if_running: "reuse", on_end: "leave", hidden: false, ...extra };
}
function detail(e: AppEntry, state: AppDetail["state"], program: string | null = null): AppDetail {
  return { id: e.id, name: e.name, state, program, icon: e.icon ? `/v1/thumbnails/app/${encodeURIComponent(e.id)}` : null, entry: e };
}
state.sources.apps = [
  detail(entry("app:7f3a0001", "Steam Big Picture", "steam -gamepadui", { icon: "app-7f3a0001.png", window: { class: "steam", title: "*Big Picture*" }, start_timeout_s: 60 }), "running", "win:0x1001"),
  detail(entry("app:7f3a0002", "Hades II", "steam steam://rungameid/1145350", { icon: "app-7f3a0002.png", window: { class: "steam_app_1145350" }, start_timeout_s: 90 }), "stopped"),
  detail(entry("app:7f3a0003", "Firefox", "firefox", { icon: "app-7f3a0003.png", window: { class: "firefox" } }), "stopped"),
  detail(entry("app:7f3a0004", "RetroArch", "flatpak run org.libretro.RetroArch", { on_end: "close_window" }), "starting"),
  detail(entry("app:7f3a0005", "Discord", "discord", { hidden: true }), "stopped"),
];

/** A square app icon (SVG data URL) for the mock. */
function appIconSvg(letter: string, bg: string, fg: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128"><rect x="8" y="8" width="112" height="112" rx="26" fill="${bg}"/><text x="64" y="86" text-anchor="middle" font-family="sans-serif" font-weight="700" font-size="62" fill="${fg}">${letter}</text></svg>`;
  return "data:image/svg+xml;base64," + btoa(svg);
}
const mockIcons: Record<string, string> = {
  "app:7f3a0001": appIconSvg("S", "#1b2838", "#66c0f4"),
  "app:7f3a0002": appIconSvg("H", "#5a1a1a", "#ffb38a"),
  "app:7f3a0003": appIconSvg("F", "#20123a", "#ff9500"),
  "/usr/share/icons/hicolor/256x256/apps/firefox.png": appIconSvg("F", "#20123a", "#ff9500"),
  "/usr/share/icons/hicolor/256x256/apps/steam.png": appIconSvg("S", "#1b2838", "#66c0f4"),
  "/usr/share/icons/hicolor/256x256/apps/org.libretro.RetroArch.png": appIconSvg("R", "#222", "#ddd"),
  "/usr/share/icons/hicolor/128x128/apps/obs.png": appIconSvg("O", "#302e31", "#fff"),
  "/usr/share/icons/hicolor/256x256/apps/discord.png": appIconSvg("D", "#5865f2", "#fff"),
  "/home/u/.local/share/Steam/appcache/librarycache/1145350_icon.jpg": appIconSvg("H", "#5a1a1a", "#ffb38a"),
  "/home/u/.local/share/Steam/appcache/librarycache/808910_icon.jpg": appIconSvg("R", "#2a3550", "#e8d27a"),
};

const pick = (key: string, name: string, command: string, icon: string | null, cls: string | null = null, terminal = false): PickerApp =>
  ({ key, name, command, icon, window_class: cls, window_title: null, start_timeout_s: null, terminal });
const installed: PickerApp[] = [
  pick("com.discordapp.Discord", "Discord", "flatpak run com.discordapp.Discord", "/usr/share/icons/hicolor/256x256/apps/discord.png", "discord"),
  pick("firefox", "Firefox", "/usr/lib/firefox/firefox", "/usr/share/icons/hicolor/256x256/apps/firefox.png", "firefox"),
  pick("htop", "htop", "htop", null, null, true),
  pick("com.obsproject.Studio", "OBS Studio", "obs", "/usr/share/icons/hicolor/128x128/apps/obs.png", "obs"),
  pick("org.libretro.RetroArch", "RetroArch", "flatpak run org.libretro.RetroArch", "/usr/share/icons/hicolor/256x256/apps/org.libretro.RetroArch.png", "retroarch"),
  pick("steam", "Steam", "/usr/bin/steam", "/usr/share/icons/hicolor/256x256/apps/steam.png", "steam"),
  pick("org.gnome.TextEditor", "Text Editor", "gnome-text-editor", null, "org.gnome.TextEditor"),
];
const steamGame = (id: number, name: string, icon: string | null): PickerApp =>
  ({ key: `steam:${id}`, name, command: `steam steam://rungameid/${id}`, icon, window_class: `steam_app_${id}`, window_title: null, start_timeout_s: 90, terminal: false });
let steamLib: SteamLibrary = {
  found: true, flatpak: false,
  big_picture: { key: "preset:steam-big-picture", name: "Steam Big Picture", command: "steam -gamepadui", icon: null, window_class: "steam", window_title: "*Big Picture*", start_timeout_s: 60, terminal: false },
  games: [
    steamGame(1145350, "Hades II", "/home/u/.local/share/Steam/appcache/librarycache/1145350_icon.jpg"),
    steamGame(808910, "Star Wars Episode I: Racer", "/home/u/.local/share/Steam/appcache/librarycache/808910_icon.jpg"),
    steamGame(1086940, "Baldur's Gate 3", null),
  ],
};

const checks: Check[] = [
  { id: "engine", title: "Engine running", state: "ok", detail: "Version 2026.914.233613-pyrovision.1", fix: null },
  { id: "engine_build", title: "Engine build (CUDA)", state: "ok", detail: "NVENC with CUDA", fix: null },
  { id: "encoders", title: "Encoders", state: "ok", detail: "HEVC (nvenc_legacy), H.264 (nvenc_legacy), PyroWave", fix: null },
  { id: "gpu", title: "Graphics chip", state: "ok", detail: "Encoding on AMD Radeon RX 7900 XT (/dev/dri/renderD128)", fix: null },
  { id: "priority", title: "Stream thread priority", state: "ok", detail: "Raised for the last stream", fix: null },
  { id: "outputs", title: "Displays", state: "ok", detail: "Capture found its display", fix: null },
  { id: "capture", title: "Capture backend", state: "ok", detail: "wlr (event-driven)", fix: null },
  { id: "firewall", title: "Firewall", state: "fail", detail: "TCP 47970 (Pyrovision link) isn't allowed: the TV can't find or control this PC. 1 port rule(s) missing for 192.168.7.0/24", fix: { label: "Open the ports to the LAN", command: "pkexec sh -c 'ufw allow from 192.0.2.0/24 to any port 47970 proto tcp'", confirm: null } },
  { id: "autostart", title: "Start at login", state: "warn", detail: "Off. Devices can't connect until you open Pyrovision Host.", fix: { label: "Start Pyrovision at login", command: null, confirm: null } },
  { id: "package", title: "Engine package pinned", state: "ok", detail: "The package is pinned in /etc/pacman.conf", fix: null },
];

const encodersRow = () => checks.find((c) => c.id === "encoders")!;
const encodersFound = encodersRow().detail;
/** The encoders row as the core gives it while the engine's probe runs, and once it found them. */
const startProbe = () => void Object.assign(encodersRow(), { state: "unknown", pending: true, detail: "The engine is still probing its encoders." });
const endProbe = () => void Object.assign(encodersRow(), { state: "ok", pending: undefined, blocks_all: undefined, detail: encodersFound });
/** The service runs and its API doesn't answer yet, then it does. */
function engineStarts() {
  state.engine.active = true;
  Object.assign(checks.find((c) => c.id === "engine")!, { state: "unknown", pending: true, blocks_all: undefined, detail: "Pyrovision Engine is starting. Check again in a moment.", fix: null });
  emit("config");
}
function engineAnswers() {
  state.status.engine.running = true;
  Object.assign(checks.find((c) => c.id === "engine")!, { state: "ok", pending: undefined, detail: "Version 2026.914.233613-pyrovision.1" });
  emit("config");
}

// Screenshot presets (mock only): ?state=streaming (default) | healthy | idle | engine-down | empty |
// pair-again
function applyPreset(name: string | null) {
  const allOk = () => checks.forEach((c) => { if (c.state !== "ok") { c.state = "ok"; c.fix = null; c.detail = "OK"; } });
  const notStreaming = () => {
    Object.assign(state.status, { streaming: false, source: null, session: null, latency_ms: null, client: null, health: "unknown" });
    state.current_label = null;
    state.sources.programs.forEach((p) => (p.active = false));
  };
  switch (name) {
    case "healthy":
      allOk();
      state.pending = [];
      break;
    case "idle":
      allOk();
      state.pending = [];
      notStreaming();
      break;
    case "engine-down": {
      notStreaming();
      state.pending = [];
      state.status.engine = { running: false, version: null } as typeof state.status.engine;
      state.engine.active = false;
      const e = checks.find((c) => c.id === "engine")!;
      Object.assign(e, { state: "fail", blocks_all: true, detail: "Pyrovision Engine is stopped.", fix: { label: "Start the engine", command: null, confirm: null } });
      break;
    }
    case "no-encoder":
      Object.assign(checks.find((c) => c.id === "encoders")!, { state: "fail", blocks_all: true, detail: "The engine found no working video encoder. Check the graphics driver, then restart the engine." });
      break;
    // The engine started a moment ago; its probe has no result until pvMock.endProbe()
    case "probing":
      allOk();
      state.pending = [];
      notStreaming();
      startProbe();
      break;
    case "apps-empty":
      allOk();
      state.pending = [];
      state.sources.apps = [];
      steamLib = { found: false, flatpak: false, big_picture: null, games: [] };
      break;
    case "two":
      // Two devices on one picture
      allOk();
      state.pending = [];
      state.status.sessions = [
        { client_name: "Basement Fire TV", width: 1920, height: 1080, fps: 60, codec: "hevc", bitrate_kbps: 40000, host_latency_ms: { host_avg: 7.0, host_max: 11.7 },
          client: { network_ms: 3, network_var_ms: 0.8, decode_ms: 4.1, frames_dropped_pct: 0, bitrate_kbps: 38000 }, client_uuid: "AAAA" },
        { client_name: "Android phone", width: 2560, height: 1440, fps: 60, codec: "pyrowave", bitrate_kbps: 200000, host_latency_ms: { host_avg: 3.1, host_max: 4.4 },
          client: { network_ms: 0.6, network_var_ms: 0.1, decode_ms: 1.2, frames_dropped_pct: 0, bitrate_kbps: 190000 }, client_uuid: "BBBB" },
      ];
      break;
    case "launching":
      allOk();
      state.pending = [];
      state.status.launch = { app_id: "app:7f3a0004", name: "RetroArch", state: "starting", message: null, elapsed_s: 12 };
      break;
    case "launch-failed":
      allOk();
      state.pending = [];
      state.sources.apps[3].state = "stopped";
      state.status.launch = { app_id: "app:7f3a0004", name: "RetroArch", state: "failed", message: "RetroArch did not open a window within 30 s", elapsed_s: 30 };
      break;
    case "pair-again":
      for (const d of state.devices) d.pair_again = d.encrypted;
      break;
    case "empty":
      allOk();
      notStreaming();
      state.pending = [];
      state.devices = [];
      state.sources.displays = [];
      state.sources.programs = [];
      break;
    default:
      break;
  }
}
applyPreset(new URLSearchParams(location.search).get("state"));
// ?drivers=off|on|…: the Windows driver rows, in that state (DriverRowState, or updating) or as a change that
// ended so left them (DRIVER_ENDS); two with a comma: display, controllers. Without it there are
// none, as in every build until win_driver.rs' switch_ready. ?driverend=…: how the next change
// ends (else it works). ?devices=none: no device is paired yet
const DRIVER_ENDS: Record<string, string> = {
  declined: "Windows didn't get your permission. Nothing was changed.",
  failed: "The driver didn't install. Try again and choose Install if Windows asks. If that doesn't help, restart Windows.",
  refused: "Pyrovision Host couldn't make this change. Install Pyrovision again.",
  streaming: "Nothing was changed. End the stream or restart the engine, then try again.",
  files: "The driver's files are missing or changed. Install Pyrovision again.",
  "engine-down": "The change is made, but the engine didn't come back. Restart the engine.",
  "failed-engine-down": "The change didn't go through, and the engine didn't come back. Restart the engine, then try again.",
  kept: "This PC already has a newer driver or another publisher's, so it stays. Nothing was installed.",
  "not-ours": "Pyrovision has no record of adding this driver. Remove it in Windows' Device Manager.",
  "other-host": "Another streaming program on this PC may use this driver, so it stays. Remove that program first.",
  "not-confirmed": "Windows didn't trust the driver's publisher or didn't get your OK. Try again and choose Install if Windows asks.",
  "failed-restart": "The driver wasn't installed. Restart Windows, then try again.",
  disabled: "The driver is on this PC, but Windows keeps it off. Restart Windows, then try again.",
  busy: "Another installation is running. Try again when it's done.",
  "on-not-ours": "Pyrovision has no record of adding this driver, so it can't turn it off.",
  "next-start": "It works once the engine restarts. Restart it in Settings.",
  stopped: "The change didn't go through. Try again in a moment (code 101).",
};
const DRIVER_FOREIGN = ["not-ours", "on-not-ours", "kept"];
/** The ends that made the change, and those that leave the driver on. */
const DRIVER_MADE = ["on-not-ours", "next-start"];
const driverAfter = (end: string): DriverRowState => (end === "disabled" ? "not_started" : [...DRIVER_MADE, "engine-down", "not-ours", "other-host", "kept"].includes(end) ? "on" : "off");
{
  const q = new URLSearchParams(location.search);
  const how = q.get("drivers")?.split(",") ?? [];
  if (how.length) state.drivers = (["display", "gamepad"] as const).map((driver, i): DriverView => {
    const s = how[i] ?? how[0];
    return s in DRIVER_ENDS ? { driver, state: driverAfter(s), turning_on: false, updating: false, ours: !DRIVER_FOREIGN.includes(s), message: DRIVER_ENDS[s], made: DRIVER_MADE.includes(s), engine_down: s.endsWith("engine-down") }
      : { driver, state: (s === "updating" ? "working" : s) as DriverRowState, turning_on: true, updating: s === "updating", ours: true, message: null, made: true, engine_down: false };
  });
  if (q.get("devices") === "none") state.devices = [];
}
async function switchDriver(driver: string, on: boolean): Promise<DriverView> {
  const d = state.drivers.find((x) => x.driver === driver)!;
  const was = d.state;
  const end = new URLSearchParams(location.search).get("driverend") ?? "";
  const step = async (next: DriverRowState, ms: number) => {
    Object.assign(d, { state: next, turning_on: on, updating: on && was === "update", message: null, made: true, engine_down: false });
    emit("config");
    await new Promise((r) => setTimeout(r, ms));
  };
  await step("asking", 1500);
  if (end !== "declined") await step("working", 2500);
  d.updating = false;
  if (end === "restart") d.state = "restart";
  else if (end in DRIVER_ENDS) Object.assign(d, { ours: !DRIVER_FOREIGN.includes(end), state: end === "engine-down" || DRIVER_MADE.includes(end) ? (on ? "on" : "off") : was,
    message: DRIVER_ENDS[end], made: DRIVER_MADE.includes(end), engine_down: end.endsWith("engine-down") });
  else d.state = on ? "on" : "off";
  emit("config");
  return structuredClone(d);
}
// ?platform=windows|linux: the platform-only parts (approval on the device, Remove Pyrovision);
// linux-gnome or linux-kde: a desk monitor only (no screen choices, no Programs)
{
  const platform = new URLSearchParams(location.search).get("platform");
  if (platform) state.settings.platform = platform;
  if (platform === "linux-gnome" || platform === "linux-kde") {
    state.makes_screen = false;
    state.manages_windows = false;
    // Nothing lists programs there yet; GNOME lists its monitors (P1.9), KDE's are left out here
    if (platform === "linux-kde") state.sources.displays = [];
    state.sources.programs = [];
    if (platform === "linux-gnome") {
      // Stock GNOME: no tray; screen sharing not allowed yet (P1.11)
      state.tray_shown = false;
      checks.push({ id: "screen_share", title: "Screen sharing", state: "warn", detail: "GNOME asks once which monitor devices may see. Click Allow screen sharing at this PC, then tick the one monitor devices should see and click Share.", fix: { label: "Allow screen sharing", command: null, confirm: null } });
    }
    // The session setup: login guidance, the lock turned off by the Host, sleep still on
    checks.push(
      { id: "session_autologin", title: "Automatic login", state: "warn", detail: "Off, so devices can't connect after a restart until you log in. Turn it on in Settings › System › Users if only you use this PC.", fix: null },
      { id: "session_lock", title: "Automatic lock", state: "ok", detail: "Off. Devices can connect after this PC sits idle.", fix: null,
        undo: { label: "Lock again", command: null, confirm: "This PC locks itself again when it sits idle." } },
      { id: "session_sleep", title: "Sleep when idle", state: "warn", detail: "On. Once this PC sleeps, devices can't connect until someone wakes it.",
        fix: { label: "Never sleep", command: "gsettings set org.gnome.settings-daemon.plugins.power sleep-inactive-ac-type \"'nothing'\"", confirm: "This PC stays on while plugged in, but its monitors still turn off. You can undo this in Settings." } },
    );
  }
}

function thumb(label: string, hue: number): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="480" height="270"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="hsl(${hue},45%,22%)"/><stop offset="1" stop-color="hsl(${hue + 40},45%,12%)"/></linearGradient></defs><rect width="480" height="270" fill="url(#g)"/><text x="24" y="246" fill="rgba(255,247,251,.55)" font-family="sans-serif" font-size="22">${label}</text></svg>`;
  return "data:image/svg+xml;base64," + btoa(svg);
}

const later = (ms: number, f: () => void) => setTimeout(f, ms);

/** Moonlight waiting for a PIN: 1234 pairs, anything else is wrong. */
let moonlightWaiting: MoonlightRequest[] = [{ id: "0123456789abcdef0123456789abcdef", name: "Surface laptop", address: "192.0.2.60", asked_by: null, asked_by_why: null }];
/** ?moonlight=churn: the client asks again before every poll. ?moonlight=flaky: every other poll fails.
 * ?moonlight=refused: a paired TV's relayed PIN was refused for it (&why= another reason). */
let mockCodeDevices = [{ uuid: "c0de", name: "Surface laptop" }];
const moonlightMode = new URLSearchParams(location.search).get("moonlight");
if (moonlightMode === "refused") {
  const why = new URLSearchParams(location.search).get("why");
  moonlightWaiting.forEach((m) => {
    m.asked_by = "Living room Fire TV";
    m.asked_by_why = why === "no_stored_cert" || why === "engine_no_fingerprint" ? why : "mismatch";
  });
}
let moonlightAsks = 0;

/** The browser tests' hooks (ui-tests/): `calls` lists every command, `failNext` fails the
 *  next call of one, `answers` lists the pairing requests answered, `delay` is how long a call
 *  takes. `window.pvMockFail`, set before the page loads, fails the first calls. */
const calls: string[] = [];
const failures = new Map<string, string>(Object.entries((window as unknown as { pvMockFail?: Record<string, string> }).pvMockFail ?? {}));
const hooks = {
  state, emit, calls, checks, startProbe, endProbe, engineStarts, engineAnswers,
  answers: [] as string[], delay: 60,
  addPending(r: Pending) { state.pending.push(r); emit("pairing"); },
  addMoonlight(m: MoonlightRequest) { moonlightWaiting.push(m); },
  addCodeDevice(d: CodeDevice) { mockCodeDevices.push(d); },
  failNext(cmd: string, message: string) { failures.set(cmd, message); },
};
(window as unknown as { pvMock: typeof hooks }).pvMock = hooks;

export async function invoke(cmd: string, args: Record<string, any> = {}): Promise<unknown> {
  calls.push(cmd);
  await new Promise((r) => setTimeout(r, hooks.delay));
  const failure = failures.get(cmd);
  if (failure !== undefined) {
    failures.delete(cmd);
    throw failure; // a string, as the real invoke rejects
  }
  const s = state;
  switch (cmd) {
    case "code_devices":
      return structuredClone(mockCodeDevices);
    case "unpair_code_device":
      mockCodeDevices = mockCodeDevices.filter((d) => d.uuid !== args.uuid);
      return null;
    case "rename_code_device":
      mockCodeDevices.forEach((d) => { if (d.uuid === args.uuid) d.name = String(args.name); });
      return args.name;
    case "restore_displays":
      return null;
    case "engine_log_view":
      return "[2026-11-05 20:10:23]: Info: Pyrovision Engine started\n[2026-11-05 20:10:24]: Info: Waiting for a device\n";
    case "moonlight_requests":
      (window as unknown as { pvMoonlightAsks: number }).pvMoonlightAsks = ++moonlightAsks;
      if (moonlightMode === "flaky" && moonlightAsks % 2 === 0) return { waiting: [], problem: "Pyrovision Engine isn't answering. Check Health." };
      if (moonlightMode === "churn") moonlightWaiting.forEach((m) => (m.id = String(moonlightAsks).padStart(32, "0")));
      return { waiting: structuredClone(moonlightWaiting), problem: null };
    case "pair_moonlight": {
      const known = moonlightWaiting.some((m) => m.id === args.id);
      if (known && new TextEncoder().encode(args.name).length > 128) throw "That name is too long. Use a shorter one.";
      moonlightWaiting = moonlightWaiting.filter((m) => m.id !== args.id);
      if (!known) throw "That request expired. Pair again on the device.";
      if (args.pin !== "1234") throw "Wrong code, or the device stopped waiting. Pair again on the device.";
      return args.name || "Device";
    }
    case "cancel_moonlight":
      moonlightWaiting = moonlightWaiting.filter((m) => m.id !== args.id);
      return null;
    case "get_state":
      return structuredClone(s);
    case "select_source": {
      s.sources.displays.forEach((d) => (d.active = args.kind === "display" && d.id === args.id));
      s.sources.programs.forEach((p) => (p.active = args.kind === "program" && p.id === args.id));
      s.status.source = { kind: args.kind, id: args.id };
      const d = s.sources.displays.find((x) => x.id === args.id);
      const p = s.sources.programs.find((x) => x.id === args.id);
      s.current_label = d ? `Monitor · ${d.name}` : `Program · ${p?.name}`;
      emit("sources");
      later(400, () => emit("source_changed"));
      return null;
    }
    case "rename_display": {
      const d = s.sources.displays.find((x) => x.id === args.id)!;
      d.name = args.name.trim() || d.default_name;
      emit("sources");
      return null;
    }
    case "set_display_hidden":
      s.sources.displays.find((x) => x.id === args.id)!.hidden = args.hidden;
      emit("sources");
      return null;
    case "set_screen":
      Object.assign(s.sources.screen, { width: args.width, height: args.height, fps: args.fps, refresh: args.fps * 2, match_tv: args.matchTv });
      emit("sources");
      return false;
    case "set_stream_screen":
      s.stream_screen = { ...args.screen, notice: s.stream_screen.notice };
      emit("config");
      return null;
    case "set_device_screen":
      s.devices.find((d) => d.device_id === args.deviceId)!.screen = args.screen;
      emit("pairing");
      return null;
    case "dismiss_screen_notice":
      s.stream_screen.notice = false;
      emit("config");
      return null;
    case "stop_stream":
      s.status = { ...s.status, streaming: false, session: null, source: null, latency_ms: null, client: null, health: "unknown", sessions: [] };
      emit("status");
      return null;
    case "disconnect_session":
      s.status.sessions = (s.status.sessions ?? []).filter((x) => x.client_uuid !== args.clientUuid);
      if (!s.status.sessions.length) s.status = { ...s.status, streaming: false, session: null, source: null, latency_ms: null, client: null, health: "unknown" };
      emit("status");
      return null;
    case "apply_profile":
      s.active_profile = args.id;
      emit("config");
      return null;
    case "approve_pairing":
    case "deny_pairing": {
      const r = s.pending.find((x) => x.request_id === args.requestId);
      hooks.answers.push(`${cmd === "approve_pairing" ? "approve" : "deny"} ${args.requestId}`);
      s.pending = s.pending.filter((x) => x.request_id !== args.requestId);
      if (cmd === "approve_pairing" && r) s.devices.push({ device_id: r.device_id, device_name: r.device_name, paired_at: Date.now() / 1000, last_seen: Date.now() / 1000, encrypted: true, pair_again: false });
      emit("pairing");
      return null;
    }
    case "rename_device":
      s.devices.find((d) => d.device_id === args.deviceId)!.device_name = args.name;
      emit("pairing");
      return null;
    case "unpair_device":
      s.devices = s.devices.filter((d) => d.device_id !== args.deviceId);
      emit("pairing");
      return null;
    case "reset_link_identity":
      for (const d of s.devices) d.pair_again ||= d.encrypted;
      emit("pairing");
      return null;
    case "run_health":
      s.health = structuredClone(checks);
      return s.health;
    case "run_fix": {
      const undone = checks.find((x) => `${x.id}_undo` === args.id);
      if (undone) { undone.state = "warn"; undone.undo = null; undone.detail = "On"; }
      const c = checks.find((x) => x.id === args.id);
      if (c) { c.state = "ok"; c.fix = null; c.detail = "Fixed"; }
      s.health = structuredClone(checks);
      if (args.id === "autostart") { s.autostart = true; s.engine.enabled = true; }
      emit("config");
      return null;
    }
    case "save_settings":
      Object.assign(s.settings, { link_port: args.input.link_port, host_name: args.input.host_name });
      emit("config");
      return null;
    case "set_autostart":
      s.autostart = args.on;
      s.engine.enabled = args.on;
      emit("config");
      return null;
    case "restart_engine":
      for (const d of s.drivers.filter((x) => x.engine_down || x.message === DRIVER_ENDS["next-start"])) Object.assign(d, { engine_down: false, message: null, made: true });
      emit("config");
      return null;
    case "end_stream_for_approval":
      s.status.streaming = false;
      emit("status");
      return null;
    case "start_engine":
      engineStarts();
      setTimeout(engineAnswers, 400);
      return null;
    case "stop_engine":
      s.engine.active = s.status.engine.running = false;
      // As the core: the row changes when Health runs next
      Object.assign(checks.find((c) => c.id === "engine")!, { state: "fail", pending: undefined, blocks_all: true, detail: "Pyrovision Engine is stopped.", fix: { label: "Start the engine", command: null, confirm: null } });
      emit("config");
      return null;
    case "engine_info":
      return structuredClone(s.engine);
    case "set_stop_engine_on_quit":
      s.stop_engine_on_quit = args.on;
      emit("config");
      return null;
    case "scan_updates": {
      s.update_folder = args.path;
      const f = (pkg: string, v: string) => ({ path: `${args.path}/${pkg}-${v}-x86_64.pkg.tar.zst`, package: pkg, version: v });
      return {
        path: args.path, installer_ready: true,
        sets: [
          { version: "2:0.2.0.e9-1", package: f("pyrovision", "2:0.2.0.e9-1"), newer: true },
          { version: "2:0.1.0.e8-1", package: f("pyrovision", "2:0.1.0.e8-1"), newer: false },
        ],
        last: { time: "2026-10-22T16:24:05Z", result: "installed", results: [
          { file: "pyrovision-engine-2:0.1.0.e8-1-x86_64.pkg.tar.zst", package: "pyrovision-engine", result: "installed", version: "2:0.1.0.e8-1" },
          { file: "pyrovision-host-2:0.1.0.e8-1-x86_64.pkg.tar.zst", package: "pyrovision-host", result: "installed", version: "2:0.1.0.e8-1" },
        ] },
      };
    }
    case "start_update": {
      const version = (args.paths as string[])[0].match(/-(\d+:[^-]+-\d+)-x86_64/)?.[1] ?? "?";
      s.update = { state: "waiting", version, message: "Waiting for the auto-installer (it checks and installs as root)", results: [], host_restart_needed: false };
      emit("config");
      later(1500, () => {
        s.update = {
          state: "installed", version, host_restart_needed: true,
          message: "Installed. The engine restarted with the new version. Restart Pyrovision Host to run its new version",
          results: [
            { file: `pyrovision-${version}-x86_64.pkg.tar.zst`, package: "pyrovision", result: "installed", version },
          ],
        };
        s.engine.packages = { pyrovision: version };
        emit("config");
      });
      return null;
    }
    case "restart_host":
      throw new Error("mock: the Host would restart now");
    case "check_updates_now":
      s.update_check.state = "ok";
      s.update_check.checked_at = Math.floor(Date.now() / 1000);
      emit("config");
      return structuredClone(s.update_check);
    case "switch_driver":
      return switchDriver(args.driver, !!args.on);
    case "install_update":
      s.update_check.install = { version: "0.2.5", version_code: Number(args.versionCode), state: "waiting",
        message: "Installing the update. Windows may ask for permission first. If its installer says another installation is in progress, let that one end, then choose Retry." };
      emit("config");
      return new Promise((resolve) => setTimeout(() => {
        s.update_check.install = { version: null, version_code: null, state: "done", message: "The update is installed." };
        emit("config");
        resolve(structuredClone(s.update_check));
      }, 3000));
    case "set_update_auto":
      s.update_check.auto = !!args.on;
      emit("config");
      return null;
    case "open_update_page":
      if (s.update_check.page_url) window.open(s.update_check.page_url, "_blank", "noopener");
      return null;
    case "take_pending_page":
    case "take_pending_notice":
      return null;
    // ---- Apps
    case "list_apps":
      return structuredClone(s.sources.apps);
    case "add_app": {
      const e: AppEntry = { ...args.entry, id: "app:" + Math.random().toString(16).slice(2, 10), icon: null };
      if (!e.name.trim()) throw "The name must be 1 to 60 characters";
      if (!e.command.trim()) throw "The command is empty";
      s.sources.apps.push(detail(e, "stopped"));
      emit("sources");
      return e;
    }
    case "update_app": {
      const a = s.sources.apps.find((x) => x.id === args.entry.id);
      if (!a) throw "Unknown app";
      if (!args.entry.name.trim()) throw "The name must be 1 to 60 characters";
      if (!args.entry.command.trim()) throw "The command is empty";
      a.entry = { ...args.entry, icon: a.entry.icon };
      a.name = a.entry.name;
      emit("sources");
      return a.entry;
    }
    case "delete_app":
      s.sources.apps = s.sources.apps.filter((x) => x.id !== args.id);
      emit("sources");
      return null;
    case "reorder_apps": {
      const rank = (id: string) => { const i = args.ids.indexOf(id); return i < 0 ? 1e9 : i; };
      s.sources.apps.sort((a, b) => rank(a.id) - rank(b.id));
      emit("sources");
      return null;
    }
    case "set_app_icon":
    case "set_app_icon_file": {
      const a = s.sources.apps.find((x) => x.id === args.id);
      if (!a) throw "Unknown app";
      a.entry.icon = a.id.replace(":", "-") + ".png";
      a.icon = `/v1/thumbnails/app/${encodeURIComponent(a.id)}`;
      mockIcons[a.id] = cmd === "set_app_icon" ? args.data : mockIcons[args.path] ?? appIconSvg("?", "#333", "#fff");
      emit("sources");
      return null;
    }
    case "app_icon": {
      const a = s.sources.apps.find((x) => x.id === args.id);
      return a?.entry.icon ? mockIcons[args.id] ?? null : null;
    }
    case "test_app": {
      const a = s.sources.apps.find((x) => x.id === args.id);
      if (!a) throw "Unknown app";
      await new Promise((r) => setTimeout(r, 900));
      if (a.state === "running") return { found: true, was_running: true, class: a.entry.window.class ?? "steam", title: a.name, waited_ms: 40, message: `${a.name} is already running`, started: true };
      // A launch the OS refused: the sentence, and the OS's words on their own line
      if (a.id === "app:7f3a0005") return { found: false, was_running: false, class: "", title: "", waited_ms: 20, message: "Discord didn't start. Check its command in Pyrovision Host on the PC.", started: false, reason: "systemd-run exit status: 1: Failed to find executable /usr/bin/discord" };
      if (a.id === "app:7f3a0004") return { found: false, was_running: false, class: "", title: "", waited_ms: 30000, message: "No window appeared within 30 s. Check the command and the window pattern.", started: true };
      return { found: true, was_running: false, class: a.entry.window.class || a.entry.command.split(" ")[0], title: `${a.name} — Home`, waited_ms: 2400, message: `${a.name} opened a window`, started: true };
    }
    case "picker_installed":
      await new Promise((r) => setTimeout(r, 200));
      return structuredClone(installed);
    case "picker_steam":
      return structuredClone(steamLib);
    case "picker_icon":
      return mockIcons[args.path] ?? null;
    case "report_prepare":
      await new Promise((r) => setTimeout(r, 400));
      return reportPreview(["users", "computers", "devices", "ips", "macs", "wifi", "serials", "emails"]);
    case "report_preview":
      return reportPreview(args.remove);
    case "report_file": {
      const ips = !(args.remove as string[]).includes("ips");
      return args.name === "engine.log"
        ? `[x]: Info: client ${ips ? "192.168.7.50" : "<lan-ip-1>"} connected\n[x]: Info: stream started\n`
        : `{\n  "file": "${args.name}"\n}\n`;
    }
    case "report_save":
      return {
        path: "/home/me/.local/state/pyrovision/reports/pyrovision-report-20261101-142233.zip",
        folder: "/home/me/.local/state/pyrovision/reports",
        file_name: "pyrovision-report-20261101-142233.zip",
        shown_path: "~/.local/state/pyrovision/reports/pyrovision-report-20261101-142233.zip",
        bytes: 182_000, removed: args.remove,
        issue_title: "Report: Pyrovision 0.1.0 on linux-hyprland",
        public: false,
        issue_text: "### Versions\n- Pyrovision: 0.1.0 (pyrovision-engine 2:0.1.0.e16-2, pyrovision-host 2:0.1.0.e16-2)\n…\n\n### What happened?\n…\n\n### The report file\nAttach the file: ~/.local/state/pyrovision/reports/pyrovision-report-20261101-142233.zip\n",
      };
    case "report_open_form":
    case "report_show_file":
    case "report_close":
      return null;
    case "leftovers": {
      const c = "/home/jo/.config", st = "/home/jo/.local/state", d = "/home/jo/.local/share";
      return {
        user: withCommands([
          { id: "engine-login", label: "Pyrovision service at login", help: "The link that starts the Pyrovision service when you log in.", kind: "link", path: `${c}/systemd/user/graphical-session.target.wants/pyrovision-engine.service`, found: "present", remove_by_default: true },
          { id: "autostart", label: "Start at login entry", help: "Starts Pyrovision Host when you log in.", kind: "file", path: `${c}/autostart/pyrovision-host.desktop`, found: "present", remove_by_default: true },
          { id: "state", label: "Reports and stream records", help: "Saved reports, the stream history and crash records.", kind: "folder", path: `${st}/pyrovision`, found: "present", remove_by_default: true },
          { id: "web-data", label: "Window data", help: "What the Pyrovision Host window keeps between starts.", kind: "folder", path: `${d}/app.pyrovision.host`, found: "nothing", remove_by_default: true },
          { id: "config", label: "Pairings and settings", help: "Keep them to reinstall without pairing again. Removed, every device has to pair again.", kind: "folder", path: `${c}/pyrovision`, found: "present", remove_by_default: false },
        ]),
        root: [
          { id: "installer-service", label: "Auto-installer service", help: "While it stays, it installs as root any Pyrovision package put in its inbox.", paths: ["/etc/systemd/system/pyrovision-engine-install.path", "/etc/systemd/system/pyrovision-engine-install.service"], found: true,
            commands: ["sudo systemctl disable --now pyrovision-engine-install.path", "sudo rm -f /etc/systemd/system/pyrovision-engine-install.path", "sudo rm -f /etc/systemd/system/pyrovision-engine-install.service", "sudo systemctl daemon-reload"] },
          { id: "installer-checker", label: "Auto-installer checker", help: "The program that checks a package before it installs.", paths: ["/usr/local/lib/pyrovision-installer"], found: true, commands: ["sudo rm -rf /usr/local/lib/pyrovision-installer"] },
          { id: "installer-inbox", label: "Auto-installer inbox", help: "Its inbox, work folder and last result.", paths: ["/var/lib/pyrovision-installer"], found: false, commands: ["sudo rm -rf /var/lib/pyrovision-installer"] },
        ],
        remove_app: "sudo pacman -R pyrovision",
        session: [{ id: "session_lock", label: "Automatic lock" }],
      };
    }
    case "remove_pyrovision": {
      // ?remove=fail: one item stays; ?remove=stuck: the engine didn't stop, nothing goes
      const how = new URLSearchParams(location.search).get("remove");
      // ?remove=broken: the removal stopped part way (an error, not an outcome)
      if (how === "stuck") return { state: "not_stopped", reason: "The Pyrovision service didn't stop, so nothing was removed. Stop it in a terminal with systemctl --user stop pyrovision-engine.service, then try again." };
      if (how === "broken") throw "Pyrovision Host couldn't finish that. Try again.";
      // ?remove=changed: the first item no longer looks like Pyrovision's, so it stays
      const fail = how === "fail", changed = how === "changed";
      // The lock setting goes back first; ?remove=session: that fails
      const session = { id: "session_lock", path: null, ok: how !== "session", reason: how === "session" ? "gsettings: No such schema" : null, changed: false, command: null };
      return { state: "removed", items: [session, ...(args.ids as string[]).map((id, i) => {
        const path = `/home/jo/.local/state/${id}`, first = i === 0;
        return { id, path, ok: !((fail || changed) && first),
          reason: fail && first ? "Permission denied (os error 13)" : changed && first ? "Not removed: it changed since the list was shown." : null,
          changed: changed && first, command: changed && first ? null : `rm -rf -- '${path}'` };
      })] };
    }
    case "quit_host":
    case "quit_from_window":
      return null;
    case "thumbnail": {
      if (args.kind === "current") {
        const src = s.status.source;
        if (!src) return null;
        return invoke("thumbnail", src);
      }
      const all = [...s.sources.displays.map((d) => ({ id: d.id, l: d.connector })), ...s.sources.programs.map((p) => ({ id: p.id, l: p.name }))];
      const i = all.findIndex((x) => x.id === args.id);
      return i < 0 ? null : thumb(all[i].l, 280 + i * 37);
    }
  }
  throw new Error(`mock: unknown command ${cmd}`);
}

function reportPreview(remove: RedactGroup[]): ReportPreview {
  const labels: [RedactGroup, string, number][] = [
    ["users", "user names", 2], ["computers", "computer names", 1], ["devices", "device names", 2],
    ["ips", "IP addresses", 4], ["macs", "MAC addresses", 1], ["wifi", "Wi-Fi names", 0], ["serials", "serial numbers", 2], ["emails", "email addresses", 1],
  ];
  const files = [
    ["summary.json", "Versions and commits, the platform, the engine's state and service", 1200, 40],
    ["system.json", "The OS, CPU, memory, graphics and monitors (make, model, mode)", 1800, 60],
    ["engine.log", "The engine's log (its journal this boot, else its log file)", 412_000, 5200],
    ["host.log", "Pyrovision Host's own log (its journal this boot, else its log file)", 96_000, 1100],
    ["README.txt", "What made these files, what was removed and the list of files", 2100, 30],
  ].map(([name, about, bytes, lines]) => ({ name, about, bytes, lines }) as ReportFile);
  return {
    draft_id: 1, files, total_bytes: files.reduce((a, f) => a + f.bytes, 0),
    groups: labels.map(([id, label, found]) => ({ id, label, found, removed: remove.includes(id) })),
    never: "Never in it: the engine's key, link or pairing tokens (or their hashes), private keys, …",
  };
}

export function listen(cb: (e: PvEvent) => void) {
  listeners.push(cb);
  setInterval(() => {
    if (state.status.latency_ms) {
      state.status.latency_ms.host_avg = Math.round((2.2 + Math.random() * 0.6) * 100) / 100;
      cb({ type: "status" });
    }
  }, 1000);
}

/** Settings › Remove Pyrovision's hand commands, as the core words them. */
function withCommands<T extends { kind: string; path: string | null }>(items: T[]): (T & { command: string | null })[] {
  return items.map((i) => ({ ...i, command: i.path ? `rm ${i.kind === "folder" ? "-rf" : "-f"} -- '${i.path}'` : null }));
}
