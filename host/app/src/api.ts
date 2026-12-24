// Backend calls. Inside Tauri these are commands on the Rust side; in a plain browser
// (npm run dev, screenshots) a small in-memory mock answers instead.

export type Kind = "display" | "program" | "screen";
export type Health = "good" | "fair" | "poor" | "unknown";

export interface SourceRef { kind: Kind; id: string }

export interface Status {
  streaming: boolean;
  /** `state` (v1.9) says why `running` is false. */
  engine: { running: boolean; version: string | null; state?: "running" | "restarting" | "stopped" | "unreachable" };
  source: SourceRef | null;
  session: {
    client_name: string; app: string | null; width: number; height: number;
    fps: number; codec: string; bitrate_kbps: number;
  } | null;
  latency_ms: { host_avg: number; host_max: number } | null;
  /** v1.1: the TV's latest numbers (POST /v1/client/stats), null when none in the last 5 s. */
  client?: ClientStats | null;
  health: Health;
  /** v1.3: the last app launch, until 30 s after it finished. */
  launch?: LaunchStatus | null;
  /** v1.7: every device streaming now (several can watch the same picture). */
  sessions?: StreamSession[];
}

/** v1.7: one device's stream. `client_uuid` (the engine's client) is what Disconnect takes. */
export interface StreamSession {
  client_name: string; width: number; height: number; fps: number; codec: string; bitrate_kbps: number;
  host_latency_ms: { host_avg: number; host_max: number } | null;
  /** The device's own latest numbers (without device_name). */
  client?: Omit<ClientStats, "device_name"> | null;
  you?: boolean;
  client_uuid?: string | null;
}

export type LaunchState = "starting" | "ready" | "failed";
/** `window_message`: `message` in the window's own words, when they differ. */
export interface LaunchStatus { app_id: string; name: string; state: LaunchState; message: string | null; window_message?: string | null; elapsed_s: number }

export type AppState = "stopped" | "starting" | "running";
export type IfRunning = "reuse" | "launch";
export type OnEnd = "leave" | "close_window";
/** An app as stored in host.json. `id` is "" for a new one. */
export interface AppEntry {
  id: string; name: string; command: string; working_dir?: string | null;
  env?: Record<string, string>; icon?: string | null;
  window: { class?: string | null; title?: string | null };
  start_timeout_s: number; if_running: IfRunning; on_end: OnEnd; hidden: boolean;
}
/** An app with its live state, as the desktop UI lists it. */
export interface AppDetail {
  id: string; name: string; state: AppState; program: string | null; icon: string | null;
  entry: AppEntry;
}
/** `started`: false when the launch was refused; `reason`: the raw cause then, for its own muted line. */
export interface AppTest { found: boolean; was_running: boolean; class: string; title: string; waited_ms: number; message: string; started?: boolean; reason?: string }
/** One choice in the "Add an app" picker. */
export interface PickerApp {
  key: string; name: string; command: string; icon: string | null;
  window_class: string | null; window_title: string | null; start_timeout_s: number | null; terminal: boolean;
}
export interface SteamLibrary { found: boolean; flatpak: boolean; big_picture: PickerApp | null; games: PickerApp[] }

export interface ClientStats {
  device_name: string;
  network_ms: number | null; network_var_ms: number | null; decode_ms: number | null;
  frames_dropped_pct: number | null; bitrate_kbps: number | null;
  /** v1.5 (missing from older TVs). */
  received_fps?: number | null; rendered_fps?: number | null; decoder?: string | null;
  idr_count?: number | null; wifi_rssi_dbm?: number | null; pacing?: string | null;
  display_hz?: number | null; bitrate_control?: string | null;
}

export interface Display {
  id: string; name: string; connector: string; width: number; height: number; refresh: number;
  /** "Monitor 1" until renamed; `default_name` is what an empty rename goes back to. */
  active: boolean; thumbnail: string; default_name: string;
  /** The hardware, "LG UltraGear". */
  model: string; hidden: boolean;
}

export interface Program {
  /** `name` is the app ("Discord"); `title` is the window's own title. */
  id: string; name: string; title: string; app: string; active: boolean; thumbnail: string; meta: string;
}

export interface Screen {
  width: number; height: number; refresh: number; presets: [number, number][];
  fps: number; match_tv: boolean; exists: boolean;
  /** The stream shows the device's own screen (the desktop at its size). */
  active?: boolean;
  /** The mode the screen runs at now, or the fixed one. */
  mode?: { width: number; height: number; refresh: number } | null;
  policy?: ScreenPolicy;
}

/** What a device sees: a screen at its own size, a fixed one, or a real PC monitor. */
export type ScreenPolicy = "match" | "fixed" | "monitor";
/** Settings › Streaming. */
export interface StreamScreen {
  policy: ScreenPolicy;
  /** For "monitor": a display id; null is Monitor 1. */
  monitor?: string | null;
  /** Linux: "focused" or a display id. */
  workspace: string;
  /** 240 (default) or 120 Hz. */
  refresh_cap: number;
  /** Windows: keep the PC's monitors on while streaming. */
  keep_monitors_on: boolean;
  /** The one-time notice is still to show. */
  notice: boolean;
}
/** A device row's own choice. */
export interface DeviceScreen { policy: ScreenPolicy; monitor?: string | null; width: number; height: number; fps: number }
/** What the device said about its panel (link v1.10). */
export interface ClientDisplay {
  panel?: { width: number; height: number; refresh: number } | null;
  hdr?: boolean | null; vrr?: boolean | null;
  stream?: { width: number; height: number; fps: number } | null;
  pc_screen?: string | null;
  /** "monitors": the device streams desktops from real monitors only; its display is for programs. */
  desktop?: string | null;
}

export interface Pending { request_id: string; device_id: string; device_name: string; code: string; expires_in: number }
/** Why a paired device's relayed PIN went to no request. */
export type PinRefusalWhy = "no_stored_cert" | "mismatch" | "engine_no_fingerprint";
/** A Moonlight waiting for its PIN on the engine. `asked_by`: a paired device whose relayed PIN was refused for it. */
export interface MoonlightRequest { id: string; name: string; address: string; asked_by: string | null; asked_by_why: PinRefusalWhy | null }
/** A device paired with a code. */
export interface CodeDevice { uuid: string; name: string }
/** `problem`: why the engine can't say. */
export interface MoonlightRequests { waiting: MoonlightRequest[]; problem: string | null }
/** A device's last "Test my network" (link v1.8). */
export interface NetworkTest {
  transport: "ethernet" | "wifi" | "other";
  /** What the link carried; at least this when `at_least`. */
  link_mbps: number;
  clean_mbps: number;
  at_least: boolean;
  host_limited: boolean;
  /** fine, slow_hub (Ethernet at 120-250 Mbps) or slow_100 (a 100 Mbps adapter). */
  verdict?: "fine" | "slow_hub" | "slow_100" | null;
  /** Unix seconds, the device's clock. */
  tested_at: number;
}
export interface Device {
  device_id: string; device_name: string; paired_at: number; last_seen: number;
  network_test?: NetworkTest | null;
  /** Its own screen choice; null follows the PC setting. */
  screen?: DeviceScreen | null;
  display?: ClientDisplay | null;
  /** Its app version (link v1.12), null before it said. `kind` since v1.19. */
  app?: { versionCode: number; versionName?: string | null; kind?: "tv" | "phone" | "tablet" } | null;
  /** Its link to this PC is encrypted. */
  encrypted: boolean;
  /** Encrypted with a key this PC no longer has: it can't connect until it pairs again. */
  pair_again: boolean;
}
export interface Profile {
  id: string; name: string; description: string; max_bitrate_kbps: number; app?: string | null;
  engine_config: Record<string, string>;
}
export interface Settings {
  link_port: number; host_name: string; host_id: string; platform: string; config_path: string;
}
export type CheckState = "ok" | "warn" | "fail" | "unknown";
export interface Check {
  id: string; title: string; state: CheckState; detail: string;
  /** The raw cause behind `detail`, shown on its own muted line (never in the sentence). */
  reason?: string;
  /** `confirm`: ask this before running the fix. */
  fix: { label: string; command: string | null; confirm: string | null } | null;
  /** Puts back what the fix changed (GNOME and KDE lock and sleep): Settings shows it, and
   *  `runFix(id + "_undo")` runs it. */
  undo?: { label: string; command: string | null; confirm: string | null } | null;
  /** While this check fails, no device can stream. */
  blocks_all?: boolean;
  /** The engine has no result for it yet: Health runs again by itself. */
  pending?: boolean;
}

/** The engine as a service of this PC, and the installed Pyrovision packages. */
export interface EngineInfo {
  service: string; installed: boolean; active: boolean;
  /** Starts at login. */
  enabled: boolean;
  /** Package name -> version (pyrovision, or the two it replaced); empty when not installed as a package. */
  packages: Record<string, string>;
  /** No package in `packages`, but dpkg or rpm has one (the Host's .deb or .rpm): that package manager installs the new one, not the auto-installer. */
  system_package: SystemPackage | null;
  host_version: string;
}

export type PackageManager = "pacman" | "dpkg" | "rpm";
export interface SystemPackage { manager: PackageManager; name: string; version: string }

export interface PackageFile { path: string; package: string; version: string }
export interface UpdateSet { version: string; package: PackageFile; newer: boolean }
export interface InstallResult {
  file: string; package: string; result: string;
  version?: string | null; reason?: string | null; pacman?: string | null;
}
export interface InstallerStatus { time: string; result: string; results: InstallResult[] }
export interface UpdateScan { path: string; sets: UpdateSet[]; last: InstallerStatus | null; installer_ready: boolean }
export type UpdateState = "" | "idle" | "copying" | "waiting" | "installed" | "rejected" | "failed";
export interface UpdateView {
  state: UpdateState; version: string | null; message: string | null;
  results: InstallResult[]; host_restart_needed: boolean;
}

/** What is newer than this PC runs, from the signed update manifest. */
export interface UpdateAvailable {
  version: string; notes: string; page_url: string; published: string | null;
  /** engine / host (Linux packages) or windows (the Windows Host). */
  components: { component: string; installed: string; available: string }[];
  /** dpkg or rpm installed this copy: the new .deb/.rpm from the release page goes in with that package manager (no hosted repo yet), not the auto-installer. */
  managed_by: PackageManager | null;
  /** The files to download and the sha256 the signed manifest gives (lowercase hex); empty for a .deb/.rpm install. */
  files: { name: string; sha256: string }[];
}
export type UpdateCheckState = "never" | "checking" | "ok" | "failed" | "refused" | "no_key";
/** Settings › Updates: the automatic check (one GET of a public, signed version file). */
export interface UpdateCheckView {
  auto: boolean;
  /** This build has the update signing key; without it nothing is fetched. */
  key_set: boolean;
  state: UpdateCheckState;
  /** Unix seconds. */
  checked_at: number | null;
  error: string | null;
  latest: string | null;
  available: UpdateAvailable | null;
  page_url: string | null;
  windows: boolean;
  /** The install button (Windows): the installer the update client offers, or the install in progress. */
  install: UpdateInstallView | null;
}
export type UpdateInstallState = "ready" | "waiting" | "done" | "failed";
export interface UpdateInstallView {
  version: string | null;
  version_code: number | null;
  state: UpdateInstallState;
  message: string | null;
}

/** A Windows driver the user can turn on and off: the devices' own displays, the controllers. */
export type DriverId = "display" | "gamepad";
/** update: on, and this version came with a newer driver. not_started: installed, but Windows hasn't started it. other: another driver does its job.
 *  asking: Windows asks for permission. restart: Windows has to restart to finish. */
export type DriverRowState = "off" | "on" | "update" | "not_started" | "other" | "unknown" | "asking" | "working" | "restart";
export interface DriverView {
  driver: DriverId;
  state: DriverRowState;
  /** While asking or working: what it changes to. */
  turning_on: boolean;
  /** While asking or working: it replaces an older driver of ours. */
  updating: boolean;
  /** Pyrovision put the driver on this PC, so it can turn it off. */
  ours: boolean;
  /** What there is to say about the last change, or about a driver that isn't ours. */
  message: string | null;
  /** The last change, if any, was made. */
  made: boolean;
  /** The last change left the engine stopped. */
  engine_down: boolean;
}

export interface UiState {
  status: Status;
  sources: { displays: Display[]; programs: Program[]; apps: AppDetail[]; screen: Screen };
  current_label: string | null;
  pending: Pending[];
  devices: Device[];
  profiles: Profile[];
  active_profile: string | null;
  settings: Settings;
  health: Check[];
  /** "Start at login": the Host's login entry and the engine's service. */
  autostart: boolean;
  engine: EngineInfo;
  stop_engine_on_quit: boolean;
  update: UpdateView;
  update_folder: string;
  update_check: UpdateCheckView;
  /** Empty where this build can't switch drivers (Linux; Windows until its drivers are signed). */
  drivers: DriverView[];
  stream_screen: StreamScreen;
  /** The engine makes each device's screen itself (Windows). */
  engine_makes_screen: boolean;
  /** A device can get a screen of its own (false on GNOME and KDE for now: the engine streams a
   *  desk monitor as it is). */
  makes_screen: boolean;
  /** The Host lists programs and moves them to a device's screen (false on GNOME and KDE for now). */
  manages_windows: boolean;
  /** The desktop shows tray icons (false on stock GNOME: open the window from the app launcher). */
  tray_shown: boolean;
}

/** "Send a report…": the kinds of personal details the user can remove (all by default). */
export type RedactGroup = "users" | "computers" | "devices" | "ips" | "macs" | "wifi" | "serials" | "emails";
export interface ReportFile { name: string; about: string; bytes: number; lines: number }
export interface ReportPreview {
  /** The draft this previews: every later call names it, so a closed dialog's calls change nothing. */
  draft_id: number;
  files: ReportFile[]; total_bytes: number;
  /** `found`: different values of it in the report, whatever is removed. */
  groups: { id: RedactGroup; label: string; found: number; removed: boolean }[];
  /** What is never in a report. */
  never: string;
}
export interface SavedReport {
  path: string; folder: string; file_name: string; shown_path: string; bytes: number;
  removed: RedactGroup[];
  /** The prefilled issue exactly as the form gets it. */
  issue_title: string; issue_text: string;
  /** The form is on the public repository (a public build): anyone can read the issue. */
  public: boolean;
}

export interface SettingsInput {
  link_port: number; host_name: string;
}

type Invoke = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
/** An event from the backend; `launch` carries the launch status, `status` a status event's
 *  status. `resync`: the window is watched again after events it wasn't sent. */
export interface PvEvent { type: string; launch?: LaunchStatus; status?: Status; page?: string; message?: string }
type Listen = (cb: (e: PvEvent) => void) => void;

const inTauri = "__TAURI_INTERNALS__" in window;

let invokeImpl: Invoke;
let listenImpl: Listen;

if (inTauri) {
  const core = await import("@tauri-apps/api/core");
  const event = await import("@tauri-apps/api/event");
  invokeImpl = core.invoke as Invoke;
  listenImpl = (cb) => {
    void event.listen<PvEvent>("pv-event", (e) => cb(e.payload));
  };
} else {
  const mock = await import("./mock");
  invokeImpl = mock.invoke as Invoke;
  listenImpl = mock.listen;
}

export const api = {
  state: () => invokeImpl<UiState>("get_state"),
  select: (s: SourceRef) => invokeImpl<void>("select_source", { kind: s.kind, id: s.id }),
  rename: (id: string, name: string) => invokeImpl<void>("rename_display", { id, name }),
  setHidden: (id: string, hidden: boolean) => invokeImpl<void>("set_display_hidden", { id, hidden }),
  /** Resolves `true` when the size was saved but applies the next time the TV screen is
   *  made (a program runs on it now). */
  setScreen: (width: number, height: number, fps: number, matchTv: boolean) =>
    invokeImpl<boolean>("set_screen", { width, height, fps, matchTv }),
  setStreamScreen: (screen: StreamScreen) => invokeImpl<void>("set_stream_screen", { screen }),
  /** `null`: follow the PC setting. */
  setDeviceScreen: (deviceId: string, screen: DeviceScreen | null) =>
    invokeImpl<void>("set_device_screen", { deviceId, screen }),
  dismissScreenNotice: () => invokeImpl<void>("dismiss_screen_notice"),
  /** Ends the stream for every device and the app. */
  stop: () => invokeImpl<void>("stop_stream"),
  /** Ends one device's stream; the app and the other devices keep going. */
  disconnect: (clientUuid: string) => invokeImpl<void>("disconnect_session", { clientUuid }),
  applyProfile: (id: string) => invokeImpl<void>("apply_profile", { id }),
  restartEngine: () => invokeImpl<void>("restart_engine"),
  startEngine: () => invokeImpl<void>("start_engine"),
  stopEngine: () => invokeImpl<void>("stop_engine"),
  /** Windows: end the stream so an approval prompt shows at the PC; resolves once none is left. */
  endStreamForApproval: () => invokeImpl<void>("end_stream_for_approval"),
  engineInfo: () => invokeImpl<EngineInfo>("engine_info"),
  setStopEngineOnQuit: (on: boolean) => invokeImpl<void>("set_stop_engine_on_quit", { on }),
  /** A folder, or one package file (its folder is searched for the other package of its version). */
  scanUpdates: (path: string) => invokeImpl<UpdateScan>("scan_updates", { path }),
  /** The package files of one version; progress comes as `config` events in `state().update`. */
  startUpdate: (paths: string[]) => invokeImpl<void>("start_update", { paths }),
  restartHost: () => invokeImpl<void>("restart_host"),
  /** "Check now": works with automatic checks off. */
  checkUpdates: () => invokeImpl<UpdateCheckView>("check_updates_now"),
  switchDriver: (driver: DriverId, on: boolean) => invokeImpl<DriverView>("switch_driver", { driver, on }),
  /** "Install": one UAC prompt, then Windows Installer's own window; resolves when it ends. */
  installUpdate: (versionCode: number) => invokeImpl<UpdateCheckView>("install_update", { versionCode }),
  setUpdateAuto: (on: boolean) => invokeImpl<void>("set_update_auto", { on }),
  /** Opens the release page of the signed manifest in the browser. */
  openUpdatePage: () => invokeImpl<void>("open_update_page"),
  /** The page the tray asked for before this window's script ran (once). */
  takePendingPage: () => invokeImpl<string | null>("take_pending_page"),
  takePendingNotice: () => invokeImpl<string | null>("take_pending_notice"),
  approve: (requestId: string) => invokeImpl<void>("approve_pairing", { requestId }),
  deny: (requestId: string) => invokeImpl<void>("deny_pairing", { requestId }),
  moonlightRequests: () => invokeImpl<MoonlightRequests>("moonlight_requests"),
  /** Waits for Moonlight's handshake; resolves with the name it got. */
  pairMoonlight: (id: string, pin: string, name: string) => invokeImpl<string>("pair_moonlight", { id, pin, name }),
  cancelMoonlight: (id: string) => invokeImpl<void>("cancel_moonlight", { id }),
  codeDevices: () => invokeImpl<CodeDevice[]>("code_devices"),
  unpairCodeDevice: (uuid: string) => invokeImpl<void>("unpair_code_device", { uuid }),
  renameCodeDevice: (uuid: string, name: string) => invokeImpl<string>("rename_code_device", { uuid, name }),
  engineLogView: () => invokeImpl<string>("engine_log_view"),
  restoreDisplays: () => invokeImpl<void>("restore_displays"),
  renameDevice: (deviceId: string, name: string) => invokeImpl<void>("rename_device", { deviceId, name }),
  unpair: (deviceId: string) => invokeImpl<void>("unpair_device", { deviceId }),
  resetLinkIdentity: () => invokeImpl<void>("reset_link_identity"),
  runHealth: () => invokeImpl<Check[]>("run_health"),
  runFix: (id: string) => invokeImpl<void>("run_fix", { id }),
  saveSettings: (input: SettingsInput) => invokeImpl<void>("save_settings", { input }),
  setAutostart: (on: boolean) => invokeImpl<void>("set_autostart", { on }),
  thumbnail: (kind: Kind | "current", id: string) => invokeImpl<string | null>("thumbnail", { kind, id }),
  onEvent: (cb: (e: PvEvent) => void) => listenImpl(cb),
  // Apps
  listApps: () => invokeImpl<AppDetail[]>("list_apps"),
  addApp: (entry: AppEntry) => invokeImpl<AppEntry>("add_app", { entry }),
  updateApp: (entry: AppEntry) => invokeImpl<AppEntry>("update_app", { entry }),
  deleteApp: (id: string) => invokeImpl<void>("delete_app", { id }),
  reorderApps: (ids: string[]) => invokeImpl<void>("reorder_apps", { ids }),
  /** `data`: a data: URL (from a file input) or base64. */
  setAppIcon: (id: string, data: string) => invokeImpl<void>("set_app_icon", { id, data }),
  /** An icon path from a picker listing. */
  setAppIconFile: (id: string, path: string) => invokeImpl<void>("set_app_icon_file", { id, path }),
  appIcon: (id: string) => invokeImpl<string | null>("app_icon", { id }),
  /** Starts the program on this PC (unless it runs) and reports its window; moves nothing. */
  testApp: (id: string) => invokeImpl<AppTest>("test_app", { id }),
  pickerInstalled: () => invokeImpl<PickerApp[]>("picker_installed"),
  pickerSteam: () => invokeImpl<SteamLibrary>("picker_steam"),
  pickerIcon: (path: string) => invokeImpl<string | null>("picker_icon", { path }),
  // Send a report… (nothing is uploaded: the user attaches the saved file themselves)
  /** Collects the diagnostics in memory; the preview removes every kind of personal detail. */
  reportPrepare: () => invokeImpl<ReportPreview>("report_prepare"),
  reportPreview: (id: number, remove: RedactGroup[]) => invokeImpl<ReportPreview>("report_preview", { id, remove }),
  /** One file's whole text as it will be saved. */
  reportFile: (id: number, remove: RedactGroup[], name: string) => invokeImpl<string>("report_file", { id, remove, name }),
  reportSave: (id: number, remove: RedactGroup[]) => invokeImpl<SavedReport>("report_save", { id, remove }),
  /** Opens the browser at the prefilled new-issue form (the tester repo's, or the public one's). */
  reportOpenForm: () => invokeImpl<void>("report_open_form"),
  /** Opens the folder that holds the saved report. */
  reportShowFile: () => invokeImpl<void>("report_show_file"),
  reportClose: (id: number) => invokeImpl<void>("report_close", { id }),
  // Settings › Remove Pyrovision (Linux)
  leftovers: () => invokeImpl<Leftovers>("leftovers"),
  /** Item ids only (the paths are worked out in the backend). Stops the engine first. */
  removePyrovision: (ids: string[]) => invokeImpl<RemoveOutcome>("remove_pyrovision", { ids }),
  quitHost: () => invokeImpl<void>("quit_host"),
  /** The tray's Quit, from Settings where the desktop shows no tray. */
  quitFromWindow: () => invokeImpl<void>("quit_from_window"),
};

/** Settings › Remove Pyrovision (Linux): what `pacman -R pyrovision` leaves behind. */
export interface UserLeftover {
  id: string; label: string; help: string; kind: "link" | "file" | "folder";
  /** null: HOME isn't known, so neither is the path. */
  path: string | null;
  /** other: something else is there (a folder where a file belongs); it is left alone. */
  found: "nothing" | "present" | "other";
  /** Removes it by hand (rm, the path quoted); null without a path, or when the path can't
   *  be written as a command (then it is removed by hand, from a file manager). */
  command: string | null;
  remove_by_default: boolean;
}
export interface RootLeftover { id: string; label: string; help: string; paths: string[]; found: boolean; commands: string[] }
/** session: the lock and sleep settings Pyrovision Host turned off (GNOME, KDE); Remove puts
 *  them back first, each result a Removed with its id and no path. */
export interface Leftovers { user: UserLeftover[]; root: RootLeftover[]; remove_app: string; session: { id: string; label: string }[] }
/** changed: an older-location item that no longer looks like Pyrovision's, left alone.
 *  command: removes it by hand after Quit; null when it changed or can't be written. */
export interface Removed { id: string; path: string | null; ok: boolean; reason: string | null; changed: boolean; command: string | null }
/** not_stopped: the Pyrovision service wasn't confirmed stopped, so nothing was removed. */
export type RemoveOutcome = { state: "removed"; items: Removed[] } | { state: "not_stopped"; reason: string };

export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e && typeof e === "object" && "message" in e) return String((e as { message: unknown }).message);
  return JSON.stringify(e);
}
