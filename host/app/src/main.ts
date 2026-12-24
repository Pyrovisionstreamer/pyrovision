import "@fontsource-variable/outfit";
import "./style.css";
import {
  api, errorText, type AppDetail, type AppEntry, type AppState, type AppTest, type Check, type CodeDevice, type Display, type DriverId, type DriverRowState, type DriverView, type Health,
  type InstallResult, type MoonlightRequest, type MoonlightRequests, type NetworkTest, type PickerApp, type Pending, type Device, type DeviceScreen, type StreamScreen, type Program, type Status, type SteamLibrary, type StreamSession, type UiState, type UpdateScan, type UpdateSet,
  type RedactGroup, type UpdateInstallView, type ReportPreview, type SavedReport, type Leftovers, type Removed,
} from "./api";
import { h, icon, ICONS, MARK } from "./dom";
import { ask, dialogOpen, type DialogSpec } from "./dialog";
import { formSent, kept, patchChildren } from "./patch";
import "./press";
// The app's licence, the same file the packages and the Windows setup ship
import licenceText from "../LICENSE?raw";

type Page = "sources" | "apps" | "profiles" | "tvs" | "health" | "settings";

let ui: UiState | null = null;
/** Why the first state didn't load, until it is asked for again. */
let startError: string | null = null;
/** It failed or kept us waiting: Try again stays on the page, off while the next answer is awaited. */
let startFailed = false;
let startOverdue = false;
let startTimer = 0;
const START_WAIT_MS = 10_000;
const PAGES: Page[] = ["sources", "apps", "profiles", "tvs", "health", "settings"];
/** ?page=health opens a page directly (the app itself never has a query string). */
const startPage = new URLSearchParams(location.search).get("page") as Page | null;
let page: Page = startPage && PAGES.includes(startPage) ? startPage : "sources";
let editing: string | null = null;
/** What the next render focuses, once: a field that opens, or its button again. Not when the
 *  focus has left `from`: that render may come only with the engine's answer. */
let refocus: { to: string; from: Element | null } | null = null;
const focusNext = (to: string) => { refocus = { to, from: document.activeElement }; };
/** The button that got the focus as its rename closed, and when. */
let renameClosed: { button: Element; at: number } | null = null;
function focusAfterRender(el: HTMLElement | null) {
  el?.focus();
  if (el instanceof HTMLButtonElement) renameClosed = { button: el, at: performance.now() };
}
let busy = false;
const thumbs = new Map<string, string>();

const app = document.getElementById("app")!;
const toastEl = document.getElementById("toast")!;
let toastTimer = 0;

function toast(msg: string, error = false, onSelect?: () => void) {
  // Before the text: a screen reader says it the way the region is marked then
  toastEl.setAttribute("role", onSelect ? "button" : error ? "alert" : "status");
  toastEl.setAttribute("aria-live", error ? "assertive" : "polite");
  toastEl.textContent = msg;
  toastEl.className = "show" + (error ? " error" : "") + (onSelect ? " link" : "");
  // A toast with an action opens it when selected (a TV asking to pair: Devices)
  const select = onSelect ? () => { toastEl.className = ""; onSelect(); } : null;
  toastEl.onclick = select;
  // Reachable by keyboard: Tab to it, Enter or Space (review 4 L5)
  toastEl.onkeydown = select ? (e: KeyboardEvent) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); select(); } } : null;
  if (onSelect) toastEl.tabIndex = 0;
  else toastEl.removeAttribute("tabindex");
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => (toastEl.className = ""), error || onSelect ? 6000 : 2500);
}

/** Run an action, report errors, refresh the state. True when the action worked. */
async function act(f: () => Promise<unknown>, ok?: string): Promise<boolean> {
  try {
    busy = true;
    await f();
    if (ok) toast(ok);
    return true;
  } catch (e) {
    toast(errorText(e), true);
    return false;
  } finally {
    busy = false;
    await refresh();
  }
}

/** Rows (by data-key) whose action runs, and what the last one that failed said. */
const rowBusy = new Set<string>();
const rowError = new Map<string, string>();

/** `act` for one row: it is busy until the page has the answer, and an error stays on it. `redraw`
 *  draws the row. */
async function rowAct(key: string, f: () => Promise<unknown>, ok?: string, redraw: () => void = render) {
  if (rowBusy.has(key)) return;
  rowBusy.add(key);
  rowError.delete(key);
  redraw();
  try {
    await f();
    if (ok) toast(ok);
  } catch (e) {
    rowError.set(key, errorText(e));
  }
  await refresh();
  rowBusy.delete(key);
  redraw();
  const why = rowError.get(key);
  // The row went away, or another page is open. Not asked of the page: its render may be put off
  if (why !== undefined && !(page === "tvs" && rowExists(key))) {
    rowError.delete(key);
    redraw();
    toast(why, true);
  }
}

/** Whether Devices has a row with this data-key. */
const rowExists = (key: string) =>
  !!ui?.pending.some((r) => key === `pending:${r.request_id}`) || !!ui?.devices.some((d) => key === `dev:${d.device_id}`)
  || codeDevices.some((d) => key === `code:${d.uuid}`);

const rowErrorLine = (key: string) =>
  rowError.has(key) ? h("span", { class: "small", role: "alert", style: "color:var(--red)" }, rowError.get(key)) : null;

/** A name inside a dialog's sentence: Text, semibold (Dialog.dc.html). */
const named = (name: string) => h("b", { class: "dl-name" }, name);

/** A whole sentence with `{placeholders}` (voice.md: never a sentence built from pieces); a
 * Node value goes in as it is, such as a device name from `named`. */
function fill(text: string, values: Record<string, Node | string>): (Node | string)[] {
  return text.split(/(\{\w+\})/).filter(Boolean).map((part) => {
    const m = /^\{(\w+)\}$/.exec(part);
    return m && m[1] in values ? values[m[1]] : part;
  });
}

/**
 * Ask before an action that can't be undone or ends a stream: Cancel first, focus on Cancel
 * (a stray Enter does nothing). `danger`: a red label (Unpair, Delete); otherwise the action is
 * the primary button. `focusAction`: nothing is lost (no stream to end), so focus starts on it.
 * `settle`, `until`, `opener`: see DialogSpec.
 */
async function confirmed(title: string, body: (Node | string)[] | string, action: string,
  how: { danger?: boolean; focusAction?: boolean; shield?: boolean } & Pick<DialogSpec, "settle" | "until" | "opener"> = {}): Promise<boolean> {
  const answer = await ask({
    title, body, settle: how.settle, until: how.until, opener: how.opener,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "go", label: action, kind: how.danger ? "danger" : "primary", shield: how.shield }],
    focus: how.focusAction ? "go" : "cancel",
  });
  return answer === "go";
}

// Pairing requests whose toast was seen: one toast per new request (not per count), shown again
// when the window comes back if it was hidden then (review 4 L1, L2)
const pairingToasted = new Set<string>();
function toastNewPairing() {
  if (!ui) return;
  const ids = new Set(ui.pending.map((r) => r.request_id));
  for (const id of pairingToasted) if (!ids.has(id)) pairingToasted.delete(id);
  const fresh = ui.pending.filter((r) => !pairingToasted.has(r.request_id));
  // Seen only in a window that has focus: a minimized WebView2 may not report itself hidden
  // (review 5 L-b); the window's focus event shows it then
  if (!fresh.length || document.hidden || !document.hasFocus()) return;
  for (const r of fresh) pairingToasted.add(r.request_id);
  // Its row is on the page
  if (page === "tvs") return;
  const r = fresh[fresh.length - 1];
  // The window stays on its page (no edit is lost): selecting the toast opens Devices
  toast(`${r.device_name} wants to pair (code ${r.code}).`, false, () => openPage("tvs"));
}
document.addEventListener("visibilitychange", () => { if (!document.hidden) toastNewPairing(); });
window.addEventListener("focus", () => toastNewPairing());

let refreshQueued = false;
/** When the whole state was last fetched (performance.now()). */
let lastFullRefresh = 0;
async function refresh() {
  lastFullRefresh = performance.now();
  const was = ui && { running: ui.status.engine.running, active: ui.engine.active };
  try {
    ui = await api.state();
    startError = null;
  } catch (e) {
    if (ui) {
      toast(errorText(e), true);
    } else {
      startError = errorText(e);
      startFailed = true;
    }
  }
  // A row that went away during its rename must not come back with the field open
  if (ui && !ui.sources.displays.some((d) => d.id === editing) && !ui.devices.some((d) => `dev:${d.device_id}` === editing)) editing = null;
  // However it was started: the checks are about an engine that was down
  if (was && !was.running && ui?.status.engine.running) engineCameUp("running");
  else if (was && !was.active && ui?.engine.active) engineCameUp("active");
  else followHealth();
  toastNewPairing();
  // An update finished: the listed versions' "newer" marks changed
  const updateState = ui?.update.state ?? "";
  if (updateState !== lastUpdateState && ["installed", "rejected", "failed"].includes(updateState) && updateScan) {
    void scanUpdates(updateScan.path);
  }
  lastUpdateState = updateState;
  render();
  if (approving && !waits(approving.id)) approving.gone.abort();
}
let lastUpdateState = "";

// Status and sources events that came while the page was hidden: one refresh when it shows
// (the backend sends them only while the window is watched; this covers what it can't see)
let missedWhileHidden = false;
document.addEventListener("visibilitychange", () => {
  if (!document.hidden && missedWhileHidden) {
    missedWhileHidden = false;
    queueRefresh();
  }
});

/** While a stream runs, a status event (one a second) carries the status: shown as it is, and
 *  everything else is asked for again only every 10 s or when the stream itself changed
 *  (optimization audit H07-frontend-02: each full refresh asks the compositor three times). */
const FULL_REFRESH_MS = 10000;
function sameStream(a: Status, b: Status): boolean {
  const ids = (s: Status) => (s.sessions ?? []).map((x) => `${x.client_name}|${x.client_uuid ?? ""}`).join(";");
  return a.streaming && b.streaming && a.engine.running === b.engine.running
    && a.source?.kind === b.source?.kind && a.source?.id === b.source?.id
    && a.session?.client_name === b.session?.client_name && ids(a) === ids(b)
    && (a.launch?.state ?? null) === (b.launch?.state ?? null);
}
function takeStatus(s: Status): boolean {
  if (!ui || !sameStream(ui.status, s) || performance.now() - lastFullRefresh >= FULL_REFRESH_MS) return false;
  ui.status = s;
  render();
  return true;
}

function queueRefresh() {
  if (refreshQueued) return;
  refreshQueued = true;
  setTimeout(() => {
    refreshQueued = false;
    void refresh();
  }, 120);
}

// ------------------------------------------------------------ formatting

const healthWord: Record<Health, string> = { good: "Great", fair: "OK", poor: "Laggy", unknown: "Idle" };
const hz = (r: number) => `${Math.round(r)} Hz`;
const mbps = (kbps: number) => `${Math.round(kbps / 1000)} Mbps`;
/** Video format names as people know them: "hevc" → HEVC, "pyrowave" → PyroWave. */
/** "unknown" (the engine hasn't said yet) maps to "", so the meta line drops it. */
const CODEC_NAMES: Record<string, string> = { h264: "H.264", hevc: "HEVC", av1: "AV1", pyrowave: "PyroWave", unknown: "" };
const codecName = (c: string) => CODEC_NAMES[c.toLowerCase()] ?? c.toUpperCase();
/** A stream's numbers, the TV's form: "1080p · 60 fps · HEVC · 40 Mbps". */
const streamMeta = (x: { height: number; fps: number; codec: string }, kbps?: number | null) =>
  [`${x.height}p`, `${Math.round(x.fps)} fps`, codecName(x.codec), kbps ? mbps(kbps) : ""].filter(Boolean).join(" · ");
/** "1 check needs attention", "3 checks need attention" (plural rules, not `check${…}`). */
const plural = new Intl.PluralRules("en");
const checksNeedAttention = (n: number) =>
  plural.select(n) === "one" ? `${n} check needs attention` : `${n} checks need attention`;
const ago = (unix: number) => {
  const s = Math.max(0, Date.now() / 1000 - unix);
  if (s < 90) return "just now";
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (s < 86400) return `${Math.round(s / 3600)} h ago`;
  return new Date(unix * 1000).toLocaleDateString();
};
/** A stored time in the user's format; as it stands when it isn't a date. */
const when = (iso: string) => {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleString();
};

function thumbImg(key: string, alt: string): HTMLImageElement | null {
  const src = thumbs.get(key);
  return src ? h("img", { src, alt, "data-thumb": key, draggable: "false" }) : null;
}

// ------------------------------------------------------------ layout

function nav(): HTMLElement {
  const item = (id: Page, label: string, ic: string, badge = 0) =>
    h(
      "button",
      { class: "pv-nav", "data-key": `nav:${id}`, "data-active": String(page === id), onclick: () => { openPage(id); if (id === "health") void runHealth(); } },
      icon(ic),
      label,
      badge > 0 ? h("span", { class: "badge" }, badge) : null,
    );
  const fails = ui?.health.filter((c) => c.state === "fail").length ?? 0;
  return h(
    "nav",
    { class: "nav", "aria-label": "Pyrovision" },
    h("div", { class: "brand", html: MARK },
      h("div", { style: "display:flex;flex-direction:column" }, h("span", { class: "brand-name" }, "Pyrovision"), h("span", { class: "small muted" }, "Host"))),
    item("sources", "Sources", ICONS.sources),
    item("apps", "Apps", ICONS.apps),
    item("profiles", "Profiles", ICONS.profiles),
    item("tvs", "Devices", ICONS.tvs, (ui?.pending.length ?? 0) + moonlight.waiting.length),
    item("health", "Health", ICONS.health, fails),
    item("settings", "Settings", ICONS.settings, ui?.update_check.available ? 1 : 0),
    thisPcCard(),
  );
}

/** "Ready for devices" or "Not ready", in a word and a colour: the PC as devices see it. */
interface PcReadiness { ready: boolean; value: string; line: string; tone: Health | "idle"; canStart: boolean }

function pcReadiness(): PcReadiness | null {
  if (!ui) return null;
  const fails = ui.health.filter((c) => c.state === "fail").length;
  const warns = ui.health.filter((c) => c.state === "warn").length;
  const checking: PcReadiness = { ready: false, value: "Not ready", line: "Checking…", tone: "idle", canStart: false };
  if (!ui.status.engine.running) {
    if (engineStarting()) return checking;
    // A service that is there but stopped can be started from here; otherwise Health says why
    const stopped = ui.engine.installed && !ui.engine.active;
    return { ready: false, value: "Not ready", line: stopped ? "Pyrovision service stopped" : "Pyrovision service not reachable", tone: "poor", canStart: stopped };
  }
  // The engine takes no device before its encoder probe ends, however long that takes
  if (healthStale || ui.health.some((c) => c.pending)) return checking;
  // Only a check that stops every device; any other failing check leaves some that can stream
  const blocking = ui.health.filter((c) => c.state === "fail" && c.blocks_all).length;
  if (blocking) return { ready: false, value: "Not ready", line: checksNeedAttention(blocking), tone: "poor", canStart: false };
  if (!ui.health.length) return { ready: true, value: "Ready for devices", line: "Health not checked yet", tone: "idle", canStart: false };
  // Failing checks first, then warnings, as Sources' banner counts them
  const n = fails || warns;
  return { ready: true, value: "Ready for devices", line: n ? checksNeedAttention(n) : "All checks passing", tone: n ? "fair" : "good", canStart: false };
}

/** The sidebar's This PC card (Main.dc.html): readiness in place of the engine card. Opens Health. */
function thisPcCard(): HTMLElement | null {
  const r = pcReadiness();
  if (!r) return null;
  return h("div", { class: "pc-card" },
    h("button", { class: "pc-card-open", "data-key": "pc-card", title: "Open Health", onclick: () => { openPage("health"); void runHealth(); } },
      h("span", { class: "small muted" }, "This PC"),
      h("span", { class: "pc-value" }, r.value),
      h("span", { class: `pc-line ${r.tone}-text` }, h("span", { class: `dot ${r.tone}` }), r.line)),
    r.canStart
      ? h("button", { class: "pv-btn small", disabled: busy, onclick: () => act(() => thenHealth(api.startEngine()), "Pyrovision service started") }, "Start")
      : null);
}

function header(title: string, sub: string, extra?: Node | null) {
  return h("header", { class: "page-head" },
    h("div", { style: "display:flex;flex-direction:column;gap:4px" }, h("h1", { tabindex: "-1" }, title), h("span", { class: "sub" }, sub)),
    extra ?? null);
}

function streamPill(): HTMLElement {
  const s = ui!.status;
  if (!s.engine.running) return h("div", { class: "pill" }, h("span", { class: "dot poor" }), "Not ready");
  if (!s.streaming) return h("div", { class: "pill" }, h("span", { class: "dot idle" }), "Not streaming");
  return h("div", { class: "pill" }, h("span", { class: `dot ${s.health === "unknown" ? "good" : s.health}` }),
    h("span", null, "Streaming to ", h("b", { style: "font-weight:600" }, streamingTo(s) ?? "a TV")));
}

/** The devices streaming now (v1.7); an older status has only `session`. */
function sessionsOf(s: Status): StreamSession[] {
  if (!s.streaming) return [];
  if (s.sessions && s.sessions.length) return s.sessions;
  return s.session ? [{ ...s.session, host_latency_ms: s.latency_ms, client: s.client ?? null }] : [];
}

/** "Fire TV", "Fire TV and Phone", "Fire TV, Phone and Tablet". */
function streamingTo(s: Status): string | null {
  const names = sessionsOf(s).map((x) => x.client_name || "a device");
  if (!names.length) return null;
  return names.length === 1 ? names[0] : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** Several devices share one picture: a switch changes it for all of them (H3). */
function sharedNote(): HTMLElement | null {
  const n = sessionsOf(ui!.status).length;
  if (n < 2) return null;
  return h("div", { class: "card pad", "data-key": "shared", role: "note" },
    h("span", { class: "muted" }, `${n} devices are watching. Switching changes it for everyone.`));
}

// ------------------------------------------------------------ Sources

function nowCard(): HTMLElement {
  const s = ui!.status;
  const label = ui!.current_label ?? (s.streaming ? "Engine default display" : "Nothing selected");
  const line = s.streaming ? `Live · ${label}` : ui!.current_label ? `Staged for the next stream · ${label}` : "Start a stream from the TV";
  return h("div", { class: "card" },
    h("div", { class: "preview" },
      thumbImg("current", "Live preview") ?? h("div", { class: "placeholder" }, "Live preview"),
      h("span", { class: "label" }, label)),
    h("div", { class: "row" },
      h("span", { class: "muted", style: "color:var(--text-2)" }, line),
      sessionsOf(s).length > 1
        ? h("button", { class: "pv-btn danger", onclick: () => act(() => api.stop(), "Stream ended for everyone") }, "End for everyone")
        : h("button", { class: "pv-btn", disabled: !s.streaming, onclick: () => act(() => api.stop(), "Stream ended") }, "End stream")));
}

const ms = (v: number | null | undefined) => (v == null ? "–" : `${v < 10 ? v.toFixed(1) : Math.round(v)} ms`);

/** Same bands as the TV's badge: green below 10 ms, amber below 20, red above. */
const totalHealth = (total: number): Health => (total < 10 ? "good" : total < 20 ? "fair" : "poor");

/** Several devices: one row each, with its own latency and a Disconnect (H1, H2). */
function sessionsCard(list: StreamSession[]): HTMLElement {
  const row = (x: StreamSession) => {
    // One device can have two streams. With their number in the name, both names change when one
    // ends, so a click meant for it doesn't count for the other (press.ts)
    const own = list.filter((o) => o.client_uuid === x.client_uuid);
    const press = `disconnect:${x.client_uuid}:${own.indexOf(x) + 1}/${own.length}`;
    const l = x.host_latency_ms;
    const c = x.client ?? null;
    const total = l && c && c.network_ms != null && c.decode_ms != null ? l.host_avg + c.network_ms + c.decode_ms : null;
    const cls: Health = total != null ? totalHealth(total) : l ? (l.host_avg < 5 ? "good" : l.host_avg < 10 ? "fair" : "poor") : "unknown";
    const kbps = c?.bitrate_kbps ?? x.bitrate_kbps;
    return h("div", { class: "list-item", "data-key": `session:${x.client_name}|${x.client_uuid ?? ""}` },
      h("div", { class: "grow" },
        h("h3", null, x.client_name || "A device"),
        h("span", { class: "small muted" }, streamMeta(x, kbps)),
        h("span", { class: "small muted" }, [
          `PC ${ms(l?.host_avg)}`,
          c?.network_ms != null ? `Network ${ms(c.network_ms)}` : "",
          c?.decode_ms != null ? `Decode ${ms(c.decode_ms)}` : "",
        ].filter(Boolean).join(" · "))),
      h("span", { class: `lat-pill ${cls}` }, total != null ? `${total.toFixed(1)} ms` : l ? `${l.host_avg.toFixed(1)} ms` : "–"),
      x.client_uuid
        ? h("button", { class: "pv-btn small", "aria-label": `Disconnect ${x.client_name}`, "data-press": press, onclick: () => act(() => api.disconnect(x.client_uuid!), `${x.client_name} disconnected`) }, "Disconnect")
        : null);
  };
  return h("div", { class: "card pad" },
    h("div", { class: "row", style: "align-items:baseline" },
      h("span", { class: "muted" }, `Streaming to ${list.length} devices`),
      h("span", { class: "small muted" }, "Video format, size and latency per device")),
    h("div", { class: "list" }, list.map(row)),
    h("span", { class: "small muted" }, "Disconnect ends one device's stream. The app keeps running."));
}

/** One card (Main.dc.html): total and rating, the three stages, the mode line. */
function latencyCard(): HTMLElement {
  const s = ui!.status;
  const list = sessionsOf(s);
  if (list.length > 1) return sessionsCard(list);
  const l = s.latency_ms;
  const sess = s.session;
  const c = s.streaming ? s.client ?? null : null;
  // Total latency = PC + network + decode once the device reports; PC alone before that.
  const total = l && c && c.network_ms != null && c.decode_ms != null ? l.host_avg + c.network_ms + c.decode_ms : null;
  const cls: Health = total != null ? totalHealth(total) : s.health;
  const kbps = c?.bitrate_kbps ?? sess?.bitrate_kbps;
  const n = total != null ? total : s.streaming && l ? l.host_avg : null;
  const stage = (k: string, v: number | null | undefined, title: string) =>
    h("span", { class: "lat-stage", title }, k, " ", h("b", null, ms(v)));
  const caption = !s.streaming ? "Start a stream from the TV."
    : total == null ? "PC latency, until the device reports"
    : c?.frames_dropped_pct ? `Latency before display · ${c.frames_dropped_pct.toFixed(1)}% frames dropped`
    : "Latency before display";
  return h("div", { class: "card lat-card" },
    h("div", { class: "lat-row" },
      h("span", { class: "lat-total" },
        h("span", { class: `n ${s.streaming ? `${cls}-text` : ""}` }, n != null ? n.toFixed(1) : "–"),
        h("span", { class: "u" }, "ms"),
        h("span", { class: `lat-pill ${s.streaming ? cls : "unknown"}` }, healthWord[s.streaming ? cls : "unknown"])),
      stage("PC", l?.host_avg, l ? `Max ${l.host_max.toFixed(1)} ms` : ""),
      stage("Network", c?.network_ms, [c?.network_var_ms != null ? `Variance ${c.network_var_ms.toFixed(1)} ms` : "", c?.wifi_rssi_dbm != null ? `Signal ${c.wifi_rssi_dbm} dBm` : ""].filter(Boolean).join(" · ")),
      stage("Decode", c?.decode_ms, [c?.decoder ?? "", c?.rendered_fps != null ? `${c.rendered_fps.toFixed(1)} fps shown` : "", c?.pacing ? `pacing ${c.pacing}` : "", c?.bitrate_control ? `bitrate ${c.bitrate_control}` : ""].filter(Boolean).join(" · "))),
    h("div", { class: "lat-foot" },
      h("span", null, caption),
      h("span", null, sess ? streamMeta(sess, kbps) : "No stream")));
}

function profilesStrip(): HTMLElement {
  return h("section", { "aria-label": "Profile", style: "gap:12px" },
    h("h3", null, "Profile"),
    h("div", { class: "segs" }, ui!.profiles.map((p) =>
      h("button", { class: "pv-seg", "data-key": `profile:${p.id}`, "data-active": String(ui!.active_profile === p.id), onclick: () => act(() => api.applyProfile(p.id), `${p.name}: applies from the next engine restart`) },
        h("span", { style: "font-size:15px" }, p.name), h("span", { class: "d" }, p.description)))));
}

/** "The device's own screen" (the desktop at the device's size), first among the displays. */
function screenTile(): HTMLElement | null {
  const sc = ui!.sources.screen;
  if (ui!.engine_makes_screen || !ui!.makes_screen || !ui!.status.streaming) return null;
  const active = !!sc.active;
  const mode = sc.mode ? `${sc.mode.width} × ${sc.mode.height} · ${sc.mode.refresh} Hz` : "Your desktop at the device's size";
  return h("button", { class: "pv-tile", "data-key": "screen", "data-selected": String(active), "aria-pressed": String(active), onclick: () => act(() => api.select({ kind: "screen", id: "screen" })) },
    h("div", { class: "thumb" }, "Device's display"),
    h("div", { class: "tile-text", style: "padding:0 2px" },
      h("span", { class: "tile-name" }, "The device's display"),
      h("span", { class: "tile-meta" }, mode)));
}

/** The part `selector` of the row or tile with this data-key. */
const inRow = (key: string, selector: string) => `[data-key="${CSS.escape(key)}"] ${selector}`;

function displayTile(d: Display): HTMLElement {
  const isEditing = editing === d.id;
  const key = `display:${d.id}`;
  const nameEl = isEditing
    ? h("input", {
        class: "pv-input", "aria-label": "Monitor name", value: d.name, maxlength: 40,
        onkeydown: (e: KeyboardEvent) => {
          if (e.key === "Enter") (e.target as HTMLInputElement).blur();
          if (e.key === "Escape") { editing = null; focusNext(inRow(key, '[data-act="rename"]')); render(); }
        },
        onblur: (e: FocusEvent) => {
          const v = (e.target as HTMLInputElement).value;
          editing = null;
          if (v !== d.name) void act(() => api.rename(d.id, v));
          else render();
        },
      })
    : h("span", { class: "tile-name", title: d.name }, d.name);
  const tile = h("div", { class: "pv-tile static", "data-key": key, "data-selected": String(d.active), "data-hidden": String(d.hidden) },
    h("button", { class: "pv-thumb", "data-act": "stream", "aria-label": `Stream ${d.name}`, onclick: () => act(() => api.select({ kind: "display", id: d.id })) },
      thumbImg(d.id, d.name) ?? d.connector),
    h("div", { class: "tile-body" },
      h("div", { class: "tile-text" }, nameEl,
        h("span", { class: "tile-meta" }, `${d.connector} · ${d.model} · ${d.width} × ${d.height} · ${hz(d.refresh)}`)),
      h("button", { class: "pv-icon", "data-act": "rename", "aria-label": `Rename ${d.name}`, title: "Rename (empty restores the default)", onclick: () => {
        editing = isEditing ? null : d.id;
        if (editing) focusNext(inRow(key, ".pv-input"));
        render();
      } }, icon(ICONS.pencil, 18))),
    h("label", { class: "check" },
      h("input", { type: "checkbox", checked: !d.hidden, onchange: (e: Event) => act(() => api.setHidden(d.id, !(e.target as HTMLInputElement).checked)) }),
      "Show on TV"));
  return tile;
}

function programTile(p: Program): HTMLElement {
  return h("button", { class: "pv-tile", "data-key": `program:${p.id}`, "data-selected": String(p.active), "aria-pressed": String(p.active), onclick: () => act(() => api.select({ kind: "program", id: p.id })) },
    h("div", { class: "thumb" }, thumbImg(p.id, p.name) ?? p.app),
    h("div", { class: "tile-text", style: "padding:0 2px" },
      h("span", { class: "tile-name", title: p.title }, p.name),
      h("span", { class: "tile-meta", title: p.title }, [p.title !== p.name ? p.title : "", p.meta].filter(Boolean).join(" · "))));
}

/** `set_screen` saved a size the device's display takes the next time it is made (a program runs on it;
 * a reconnect within the grace period keeps the screen as it is). */
const SCREEN_DEFERRED = "Saved. Applies when the device's display is next made.";

function screenControls(): HTMLElement {
  const sc = ui!.sources.screen;
  const resValue = sc.match_tv ? "match" : `${sc.width}x${sc.height}`;
  const apply = (res: string, fps: number) => {
    const match = res === "match";
    const [w, hh] = match ? [sc.width, sc.height] : res.split("x").map(Number);
    void act(async () => {
      if (await api.setScreen(w, hh, fps, match)) toast(SCREEN_DEFERRED);
    });
  };
  const resSel = h("select", { class: "pv-select", onchange: (e: Event) => apply((e.target as HTMLSelectElement).value, sc.fps) },
    sc.presets.map(([w, hh]) => h("option", { value: `${w}x${hh}` }, `${w} × ${hh}${w === 1920 ? " (default)" : ""}`)),
    h("option", { value: "match" }, "Match TV"));
  resSel.value = resValue;
  const fpsSel = h("select", { class: "pv-select", onchange: (e: Event) => apply(resValue, Number((e.target as HTMLSelectElement).value)) },
    [30, 60, 120].map((f) => h("option", { value: f }, `${f} fps (output ${f * 2} Hz)`)));
  fpsSel.value = String(sc.fps);
  return h("div", { class: "fields" },
    h("label", { class: "field" }, "Screen size", resSel),
    h("label", { class: "field" }, "Frame rate", fpsSel));
}

/** The one-time notice after the update that gave each device a screen at its own size. */
function screenNotice(): HTMLElement | null {
  if (!ui!.stream_screen.notice || !ui!.makes_screen) return null;
  return h("div", { class: "card pad", "data-key": "notice", role: "status" },
    h("div", { class: "row", style: "align-items:flex-start" },
      h("div", { style: "display:flex;flex-direction:column;gap:4px;flex:1 1 320px;min-width:0" },
        h("h3", null, "Displays match each device"),
        h("span", { class: "muted" }, "While a device streams, your desktop moves to a display at its size. To stream a monitor instead: Settings › Streaming.")),
      h("button", { class: "pv-btn small", onclick: () => { page = "settings"; void act(() => api.dismissScreenNotice()); } }, "Settings"),
      h("button", { class: "pv-btn small", onclick: () => act(() => api.dismissScreenNotice()) }, "OK")));
}

/** The "Advanced" folds the user has open: back on its page, a fold is built anew. */
const openFolds = new Set<string>();

function fold(id: string, ...fields: HTMLElement[]): HTMLElement {
  return h("details", {
    open: openFolds.has(id) || undefined,
    ontoggle: (e: Event) => {
      const el = e.target as HTMLDetailsElement;
      // A fold built open says so too, also one that never reaches the page
      if (el.isConnected) openFolds[el.open ? "add" : "delete"](id);
    },
  }, h("summary", null, "Advanced"), h("div", { class: "fields", style: "margin-top:12px" }, ...fields));
}

/** Settings › Streaming: what devices see, and the advanced choices. */
function streamingCard(): HTMLElement {
  const ss = ui!.stream_screen;
  // GNOME: which monitor devices see (GNOME shares only the ones ticked in its window, P1.11)
  if (!ui!.makes_screen && ui!.settings.platform === "linux-gnome" && ui!.sources.displays.length > 1) {
    const mons = ui!.sources.displays;
    const pick = h("select", { class: "pv-select", onchange: (e: Event) => {
      const id = (e.target as HTMLSelectElement).value;
      void (async () => {
        await act(() => api.setStreamScreen(id ? { ...ss, policy: "monitor", monitor: id } : { ...ss, policy: "match", monitor: null }), "Saved");
        if (!id) return;
        // GNOME shares only the monitors ticked in its window: offer to ask again now. Checked
        // afresh here (a Health run already going may have read the old choice)
        let checks: Check[];
        try {
          checks = await api.runHealth();
        } catch {
          return;
        }
        if (ui) ui.health = checks;
        render();
        const c = checks.find((x) => x.id === "screen_share");
        if (c?.state === "warn" && c.fix?.confirm) runFix(c);
      })();
    } }, h("option", { value: "" }, "The one ticked in GNOME's window"),
      mons.map((d) => h("option", { value: d.id }, d.name)));
    pick.value = ss.policy === "monitor" && ss.monitor && mons.some((d) => d.id === ss.monitor) ? ss.monitor : "";
    return h("div", { class: "card pad", "data-key": "streaming" },
      h("h2", null, "Streaming"),
      h("div", { class: "fields" },
        h("label", { class: "field" }, "Monitor devices see", pick,
          h("span", { class: "small muted" }, "GNOME shares only the monitors ticked in its window. After a change: Health › Screen sharing › Ask again."))));
  }
  // GNOME and KDE (for now): no display of the device's own, nothing to choose
  if (!ui!.makes_screen) return h("div", { class: "card pad", "data-key": "streaming" },
    h("h2", null, "Streaming"),
    h("span", { class: "muted" }, "Devices see this PC's monitor as it is. On this desktop they don't get a display at their own size yet."));
  const sc = ui!.sources.screen;
  const displays = ui!.sources.displays;
  const save = (change: Partial<StreamScreen>) => act(() => api.setStreamScreen({ ...ss, ...change }), "Saved");
  const what = h("select", { class: "pv-select", onchange: (e: Event) => {
    const v = (e.target as HTMLSelectElement).value;
    if (v === "fixed") void act(async () => {
      toast((await api.setScreen(sc.width, sc.height, sc.fps, false)) ? SCREEN_DEFERRED : "Saved");
    });
    else if (v.startsWith("monitor:")) void save({ policy: "monitor", monitor: v.slice(8) || null });
    else void save({ policy: "match" });
  } },
    h("option", { value: "match" }, "Each device's native resolution (recommended)"),
    displays.map((d) => h("option", { value: "monitor:" + d.id }, `A PC monitor: ${d.name}`)),
    h("option", { value: "fixed" }, `Fixed: ${sc.width} × ${sc.height} · ${sc.fps} fps`));
  what.value = ss.policy === "monitor" ? "monitor:" + (ss.monitor ?? displays[0]?.id ?? "") : ss.policy;
  const cap = h("select", { class: "pv-select", onchange: (e: Event) => save({ refresh_cap: Number((e.target as HTMLSelectElement).value) }) },
    h("option", { value: 240 }, "Up to 240 Hz (smoother)"),
    h("option", { value: 120 }, "Up to 120 Hz (lighter on the GPU)"));
  cap.value = String(ss.refresh_cap);
  const ws = h("select", { class: "pv-select", onchange: (e: Event) => save({ workspace: (e.target as HTMLSelectElement).value }) },
    h("option", { value: "focused" }, "The one I'm using (focused)"),
    displays.map((d) => h("option", { value: d.id }, `${d.name}'s`)));
  ws.value = ss.workspace;
  const field = (label: string, input: HTMLElement, hint?: string) =>
    h("label", { class: "field" }, label, input, hint ? h("span", { class: "small muted" }, hint) : null);
  return h("div", { class: "card pad", "data-key": "streaming" },
    h("h2", null, "Streaming"),
    h("div", { class: "fields" },
      field("What devices see", what, "Set it per device under Devices."),
      ss.policy === "fixed" ? screenControls() : null),
    fold("streaming",
      ui!.engine_makes_screen
        ? field("PC monitors while streaming", h("select", { class: "pv-select", onchange: (e: Event) => save({ keep_monitors_on: (e.target as HTMLSelectElement).value === "on" }) },
            h("option", { value: "off", selected: !ss.keep_monitors_on }, "Turn off (TV only)"),
            h("option", { value: "on", selected: ss.keep_monitors_on }, "Keep on")),
            "Keep on: the monitor stays on with its windows and sound; the TV shows the desktop with the taskbar, and programs open there. Turn off: only the TV stays on, and a monitor's sound goes with it.")
        : field("Which workspace goes to the device", ws, "It comes back when the stream ends."),
      field("Display refresh", cap, "Twice the stream's frame rate, up to this.")));
}

/**
 * A device row's screen choice. "Force Resolution" (its programs' size, or a stored monitor) for a
 * device that streams desktops from real monitors only (`display.desktop`, since 2026-11-02).
 */
function deviceScreenSelect(d: Device): HTMLElement | null {
  if (!ui!.makes_screen) return null;
  const programsOnly = d.display?.desktop === "monitors";
  const displays = ui!.sources.displays;
  // the stored monitor's id (none stored: the first monitor, as the Host reads it), or null
  const storedMonitor = d.screen?.policy === "monitor" ? (d.screen.monitor ?? displays[0]?.id ?? "") : null;
  const native = { tv: "Native TV resolution", phone: "Native phone resolution", tablet: "Native tablet resolution", device: "Native device resolution" }[d.app?.kind ?? "device"];
  const sc = ui!.sources.screen;
  const fixedOpts: [number, number, number][] = [];
  for (const [w, hh] of sc.presets) for (const f of [60, 120]) fixedOpts.push([w, hh, f]);
  const sel = h("select", { class: "pv-select", "aria-label": `Display for ${d.device_name}`, onchange: (e: Event) => {
    const v = (e.target as HTMLSelectElement).value;
    let screen: DeviceScreen | null = null;
    if (v === "match") screen = { policy: "match", width: 0, height: 0, fps: 0 };
    else if (v.startsWith("monitor:")) screen = { policy: "monitor", monitor: v.slice(8), width: 0, height: 0, fps: 0 };
    else if (v.startsWith("fixed:")) {
      const [w, hh, f] = v.slice(6).split("x").map(Number);
      screen = { policy: "fixed", width: w, height: hh, fps: f };
    }
    void act(() => api.setDeviceScreen(d.device_id, screen), "Saved");
  } },
    h("option", { value: "follow" }, "Follow Host setting"),
    h("option", { value: "match" }, programsOnly ? `${native} (recommended)` : native),
    displays.filter((m) => !programsOnly || m.id === storedMonitor)
      .map((m) => h("option", { value: "monitor:" + m.id }, `A PC monitor: ${m.name}`)),
    // a stored monitor that isn't listed now stays visible
    storedMonitor !== null && !displays.some((m) => m.id === storedMonitor)
      ? h("option", { value: "monitor:" + storedMonitor }, storedMonitor ? "A PC monitor: not connected, streams the first" : "A PC monitor: the first")
      : null,
    fixedOpts.map(([w, hh, f]) => h("option", { value: `fixed:${w}x${hh}x${f}` }, `Fixed: ${w} × ${hh} · ${f} fps`)));
  const s = d.screen;
  sel.value = !s ? "follow" : s.policy === "monitor" ? "monitor:" + storedMonitor
    : s.policy === "fixed" ? `fixed:${s.width}x${s.height}x${s.fps}` : "match";
  if (programsOnly) sel.setAttribute("aria-label", `Force Resolution, ${d.device_name}`);
  return h("label", { class: "field" }, programsOnly ? "Force Resolution" : "Display", sel);
}

/** "3840 × 2160 panel · streaming 1920 × 1080 · 60 fps" from the device's own report. */
function displayLine(d: Device): HTMLElement | null {
  const c = d.display;
  if (!c) return null;
  const parts = [
    c.panel ? `${c.panel.width} × ${c.panel.height} panel` : "",
    c.stream ? `streaming ${c.stream.width} × ${c.stream.height} · ${Math.round(c.stream.fps)} fps` : "",
    c.hdr ? "HDR" : "",
    c.pc_screen === "monitor" && c.desktop !== "monitors" ? "set to show a PC monitor" : "",
  ].filter(Boolean);
  return parts.length ? h("span", { class: "small muted" }, parts.join(" · ")) : null;
}

function sourcesPage(): (HTMLElement | null)[] {
  const s = ui!.sources;
  return [
    header("Sources", "Pick what the TV shows.", streamPill()),
    screenNotice(),
    moonlightBanner(),
    healthBanner(),
    ui!.devices.length ? null : driversCard("Set up this PC"),
    launchCard(),
    h("section", { "aria-label": "Now streaming", class: "grid-2" }, nowCard(),
      // The latency card fills the column: its top and bottom meet the preview card's
      h("div", { class: "now-side" }, latencyCard())),
    sharedNote(),
    profilesStrip(),
    h("section", { "aria-label": "Displays" },
      h("div", { class: "section-head", style: "align-items:baseline" }, h("h2", null, "Displays"),
        h("span", { class: "sub" }, ui!.makes_screen ? "Whole monitors as they are, and the device's display while it streams." : "Whole monitors as they are.")),
      s.displays.length ? h("div", { class: "tiles" }, screenTile(), s.displays.map(displayTile))
        : h("div", { class: "empty" }, ui!.makes_screen ? "No monitors found. Check Health." : "Devices see this PC's monitor as it is.")),
    // GNOME and KDE (for now): the Host can't list or move programs there
    !ui!.manages_windows ? null : h("section", { "aria-label": "Programs" },
      h("div", { class: "section-head" },
        h("div", { style: "display:flex;flex-direction:column;gap:4px" }, h("h2", null, "Programs"),
          h("span", { class: "sub" }, "One program, full screen on the TV or phone. Switches instantly.")),
        screenControls()),
      s.programs.length ? h("div", { class: "tiles programs" }, s.programs.map(programTile)) : h("div", { class: "empty" }, "No open programs. Open one on this PC to see it here.")),
  ];
}

// ------------------------------------------------------------ Profiles

/** Why Restart is off during a stream; the button names it in aria-describedby. */
const restartWhy = (id: string) => ui!.status.streaming ? h("span", { class: "small muted", id }, "End the stream to restart the engine.") : null;

function profilesPage(): HTMLElement[] {
  const streaming = ui!.status.streaming;
  return [
    header("Profiles", "One click sets the engine's stream settings."),
    h("div", { class: "list" }, ui!.profiles.map((p) =>
      h("div", { class: "list-item", "data-key": `profile:${p.id}` },
        h("div", { class: "grow" },
          h("h3", null, p.name, ui!.active_profile === p.id ? h("span", { class: "state ok", style: "margin-left:10px" }, "Active") : null),
          h("span", { class: "muted" }, p.description),
          h("span", { class: "small muted" }, [`Bitrate cap ${mbps(p.max_bitrate_kbps)}`, p.app ? `suggests “${p.app}”` : "", ...Object.entries(p.engine_config).map(([k, v]) => `${k} = ${v}`)].filter(Boolean).join(" · "))),
        h("button", { class: "pv-btn", onclick: () => act(() => api.applyProfile(p.id), `${p.name} saved to the engine config`) }, "Apply")))),
    h("div", { class: "card pad" },
      h("span", { class: "muted" }, "The engine reads its config at start. Restarting it ends a running stream."),
      h("div", { style: "display:flex;flex-direction:column;align-items:flex-start;gap:8px" },
        h("button", { class: "pv-btn", disabled: streaming, "aria-describedby": streaming ? "restart-why-profiles" : null, onclick: () => act(() => thenHealth(api.restartEngine()), "Engine restarting") }, "Restart engine"),
        restartWhy("restart-why-profiles"))),
  ];
}

// ------------------------------------------------------------ Devices

function tvsPage(): HTMLElement[] {
  const pending = ui!.pending;
  const devices = ui!.devices;
  return [
    header("Devices", "Open Pyrovision on the TV and choose Pair a PC. Approve it here when the codes match."),
    h("section", null,
      h("h2", null, "Waiting for approval"),
      pending.length
        ? h("div", { class: "list" }, pending.map((r) => {
            const key = `pending:${r.request_id}`;
            const off = rowBusy.has(key);
            return h("div", { class: "list-item", "data-key": key, "aria-busy": String(off) },
              h("span", { class: "code", "aria-label": `Code ${r.code.split("").join(" ")}` }, r.code),
              h("div", { class: "grow" }, h("h3", null, r.device_name),
                h("span", { class: "small muted" }, `Check that the device shows the same code · expires in ${Math.ceil(r.expires_in / 60)} min`),
                rowErrorLine(key)),
              h("button", { class: "pv-btn primary", disabled: off, "data-press": `approve:${r.request_id}`, onclick: () => void approvePairing(r) }, "Approve"),
              h("button", { class: "pv-btn", disabled: off, "data-press": `deny:${r.request_id}`, onclick: () => rowAct(key, () => api.deny(r.request_id)) }, "Deny"));
          }))
        : h("div", { class: "empty" }, "No pairing requests right now.")),
    moonlightSection(),
    h("section", null,
      h("h2", null, "Paired"),
      devices.length
        ? h("div", { class: "list" }, devices.map((d) => {
            const key = `dev:${d.device_id}`;
            const isEditing = editing === key;
            const off = rowBusy.has(key);
            return h("div", { class: "list-item", "data-key": key, "aria-busy": String(off) },
              h("div", { class: "grow" },
                h("div", isEditing ? { style: "display:flex;align-items:center" } : null,
                  isEditing
                    ? h("input", {
                        class: "pv-input", value: d.device_name, maxlength: 64, "aria-label": "Device name",
                        // Only Enter saves; Escape or Rename closes the field, leaving it doesn't
                        onkeydown: (e: KeyboardEvent) => {
                          // After Enter the field stays until the new name is there
                          if (editing !== key || (e.key !== "Enter" && e.key !== "Escape")) return;
                          // Else the same Enter presses Rename, which has the focus by then
                          e.preventDefault();
                          const v = (e.target as HTMLInputElement).value.trim();
                          editing = null;
                          focusNext(inRow(key, '[data-act="rename"]'));
                          if (e.key === "Enter" && v && v !== d.device_name) void act(() => api.renameDevice(d.device_id, v));
                          else render();
                        },
                      })
                    : h("h3", { style: "display:inline" }, d.device_name),
                  linkState(d)),
                d.pair_again
                  ? h("span", { class: "small muted" }, "In its Pyrovision app, open Settings › PC & connection › Pair a PC.") : null,
                h("span", { class: "small muted" }, [`Paired ${ago(d.paired_at)}`, `last seen ${ago(d.last_seen)}`, d.app ? `app ${d.app.versionName ?? ""} (${d.app.versionCode})` : ""].filter(Boolean).join(" · ")),
                networkLine(d.network_test),
                displayLine(d),
                rowErrorLine(key)),
              deviceScreenSelect(d),
              h("button", { class: "pv-btn small", "data-act": "rename", disabled: off, onclick: () => {
                editing = isEditing ? null : key;
                if (editing) focusNext(inRow(key, ".pv-input"));
                render();
              } }, "Rename"),
              h("button", { class: "pv-btn small danger", disabled: off, "data-press": `unpair:${d.device_id}`, onclick: () => void unpairDevice(d) }, "Unpair"));
          }))
        : null,
      kept("code-devices", codeDevicesList),
      devices.length || codeDevices.length ? null
        : h("div", { class: "empty" }, "No devices paired yet. Open Pyrovision on the TV and choose Pair a PC.")),
  ];
}

/** Whether the device's link is encrypted, or was with a key this PC no longer has. */
function linkState(d: Device): HTMLElement {
  const [tone, label] = d.pair_again ? ["warn", "Pair again"]
    : d.encrypted ? ["ok", "Encrypted"] : ["unknown", "Not encrypted"];
  return h("span", { class: `state ${tone}`, style: "margin-left:10px;white-space:nowrap" }, label);
}

/** Settings › Advanced › Encryption key. */
async function resetLinkIdentity() {
  const n = ui!.devices.filter((d) => d.encrypted).length;
  const one = plural.select(n) === "one";
  if (!await confirmed("Reset the encryption key?",
    n === 0 ? "No paired device is encrypted, so all of them keep working."
    : one ? fill("{n} encrypted device has to be paired again before it can connect. Devices that aren't encrypted keep working.", { n: String(n) })
    : fill("{n} encrypted devices have to be paired again before they can connect. Devices that aren't encrypted keep working.", { n: String(n) }),
    "Reset", { danger: true })) return;
  if (await act(() => api.resetLinkIdentity(), n ? undefined : "Encryption key reset") && n) {
    toast(one ? `Key reset: ${n} device has to pair again.` : `Key reset: ${n} devices have to pair again.`, false, () => openPage("tvs"));
  }
}

/** The pairing request whose Approve dialog is open; `gone` closes the dialog. */
let approving: { id: string; gone: AbortController } | null = null;
const waits = (id: string) => !!ui?.pending.some((r) => r.request_id === id);

/** Devices › Approve. The dialog names one request and answers only that one: the list behind it
 *  can change, also while nobody sees the window. */
async function approvePairing({ request_id: id, device_name: name, code, expires_in }: Pending) {
  // The page may still show a request that went away: a render waits for the press to end
  if (approving || !waits(id)) return;
  const gone = new AbortController();
  approving = { id, gone };
  // A device that no longer asks makes no event when its request expires. The Host rounds down
  const expiry = setTimeout(() => void refresh(), (expires_in + 1) * 1000 - (performance.now() - lastFullRefresh));
  const yes = await confirmed(`Approve ${name}?`, `Check that the device shows the code ${code}.`, "Approve", {
    settle: true, until: gone.signal,
    opener: () => app.querySelector<HTMLElement>(`[data-press="${CSS.escape(`approve:${id}`)}"]`),
  });
  clearTimeout(expiry);
  approving = null;
  if (yes) void rowAct(`pending:${id}`, () => api.approve(id), `${name} paired`);
}

/** Devices › Unpair. */
async function unpairDevice(d: Device) {
  if (await confirmed(`Unpair ${d.device_name}?`, "It can't connect until it pairs again.", "Unpair", { danger: true })) {
    void rowAct(`dev:${d.device_id}`, () => api.unpair(d.device_id), "Unpaired");
  }
}

// A plain Moonlight pairs with the 4-digit PIN it shows. Only the engine knows who waits, so the
// window asks it: every 2 s on Devices, once when it gets focus or opens Devices, and never
// without focus (the PC may be running a game).
const MOONLIGHT_POLL_MS = 2000;
/** The engine lists a request for up to 10 minutes, whether or not Moonlight still waits. */
const MOONLIGHT_PATIENCE_MS = 60_000;
const MOONLIGHT_TOAST_EVERY_MS = 60_000;

let moonlight: MoonlightRequests = { waiting: [], problem: null };
/** The last Pair's or Cancel's error, until the next try or leaving the page. */
let moonlightNote: string | null = null;
/** The request whose PIN is with the engine now (its answer waits for the handshake). */
let moonlightPairing: string | null = null;
let moonlightAsking = false;
/** Moves on with every Pair and Cancel, so an answer from before them doesn't count. */
let moonlightAsked = 0;
let moonlightAskedAt = 0;
/** When each address last got a toast. */
const moonlightToasted = new Map<string, number>();

interface MoonlightCard {
  req: MoonlightRequest; el: HTMLElement; title: HTMLElement; claim: HTMLElement; askedBy: HTMLElement; stale: HTMLElement;
  pin: HTMLInputElement; name: HTMLInputElement; pair: HTMLButtonElement; cancel: HTMLButtonElement;
  seen: number;
  cancelling: boolean;
}
// A client asking again gets a new id every time, so its address says who it is. The section
// and its cards stay the same nodes across renders and polls: what's typed in them, and the
// focus, survive a request appearing, going or being replaced.
const moonlightKey = (m: MoonlightRequest) => m.address || m.id;
const moonlightCards = new Map<string, MoonlightCard>();
const moonlightLines = h("div", { class: "list" });
const moonlightList = h("div", { class: "list" });
const codeDevicesList = h("div", { class: "list", style: "display:none" });
const moonlightBox = h("section", null, h("h2", null, "Pair with a code"), moonlightLines, moonlightList);
let moonlightLinesShown = "";

/** `touched`: someone just pressed something here, whatever `hasFocus` says. */
async function askMoonlight(touched = false) {
  if (moonlightAsking || moonlightPairing || !(touched || document.hasFocus())) return;
  moonlightAsking = true;
  moonlightAskedAt = Date.now();
  const asked = moonlightAsked;
  try {
    const r = await api.moonlightRequests();
    if (asked === moonlightAsked) showMoonlight(r);
  } catch {
    /* the answer carries the engine's problems; only a closing window ends up here */
  } finally {
    moonlightAsking = false;
  }
}

function showMoonlight(r: MoonlightRequests) {
  // One failed ask says nothing about who waits: the cards and what's typed in them stay
  if (r.problem) r = { ...r, waiting: moonlight.waiting };
  const before = new Set(moonlight.waiting.map(moonlightKey));
  const now = new Set(r.waiting.map(moonlightKey));
  const fresh = r.waiting.filter((m) => !before.has(moonlightKey(m)));
  const gone = [...before].some((k) => !now.has(k));
  moonlight = r;
  if (fresh.length) moonlightNote = null;
  if (fresh.length && page !== "tvs") toastMoonlight(fresh[fresh.length - 1]);
  keepFocus(() => {
    syncMoonlight();
    // The nav's badge and Sources' line; the same people waiting renders nothing
    if (fresh.length || gone) render();
  });
  if (fresh.length && page === "tvs" && !dialogOpen() && !(document.activeElement instanceof HTMLInputElement)) {
    moonlightCards.get(moonlightKey(fresh[fresh.length - 1]))?.pin.focus();
  }
}

/** Off Devices. The name is the client's own claim, so it stays out of this. */
function toastMoonlight(m: MoonlightRequest) {
  const key = moonlightKey(m);
  const t = Date.now();
  for (const [k, at] of moonlightToasted) if (t - at >= MOONLIGHT_TOAST_EVERY_MS) moonlightToasted.delete(k);
  if (moonlightToasted.has(key)) return;
  moonlightToasted.set(key, t);
  toast(m.address ? `A device at ${m.address} is waiting for a code.` : "A device is waiting for a code.");
}

/** Bring the section up to date in place. */
function syncMoonlight() {
  const waiting = new Map(moonlight.waiting.map((m) => [moonlightKey(m), m]));
  for (const [key, card] of moonlightCards) {
    if (card.req.id !== moonlightPairing && !waiting.has(key)) {
      card.el.remove();
      moonlightCards.delete(key);
    }
  }
  const now = Date.now();
  for (const [key, m] of waiting) {
    const card = moonlightCards.get(key);
    if (!card) {
      const made = moonlightCard(m);
      moonlightCards.set(key, made);
      moonlightList.append(made.el);
    } else if (card.req.id !== m.id && card.req.id !== moonlightPairing) {
      replaceMoonlightRequest(card, m, now);
    } else if (card.req.id !== moonlightPairing && (card.req.asked_by !== m.asked_by || card.req.asked_by_why !== m.asked_by_why)) {
      // A device's relayed PIN was refused for this request after the card came up, or the
      // note went (that device paired, or Cancel)
      if (card.name.value === moonlightDefaultName(card.req)) card.name.value = moonlightDefaultName(m);
      card.req = m;
      showMoonlightClaim(card);
    }
  }
  for (const card of moonlightCards.values()) card.stale.hidden = now - card.seen < MOONLIGHT_PATIENCE_MS;
  moonlightList.style.display = moonlightCards.size ? "" : "none";
  const focused = document.hasFocus();
  const lines = JSON.stringify([moonlightNote, moonlight.problem, moonlightCards.size > 0, busy, fixRunning, focused]);
  if (lines === moonlightLinesShown) return;
  moonlightLinesShown = lines;
  const line = (key: string, text: string) =>
    h("div", { class: "list-item pair-error", "data-key": key, role: "alert" }, h("span", { class: "grow" }, text));
  const nodes = [
    moonlightNote ? line("note", moonlightNote) : null,
    moonlight.problem
      ? line("problem", moonlight.problem)
      : moonlightCards.size || moonlightNote ? null
      // Without focus nothing asks, so "nothing waiting" wouldn't be known
      : h("div", { class: "empty" }, focused ? "Nothing waiting. Start pairing on the device to get a code."
        : h("button", { class: "pv-btn small", onclick: () => void askMoonlight(true) }, "Check now")),
  ].filter((n) => n !== null);
  moonlightLines.style.display = nodes.length ? "" : "none";
  patchChildren(moonlightLines, nodes);
}

/** The same client asked again: a new request means a new PIN. Only an edited name stays. */
function replaceMoonlightRequest(card: MoonlightCard, m: MoonlightRequest, now: number) {
  if (card.name.value === moonlightDefaultName(card.req)) card.name.value = moonlightDefaultName(m);
  card.pin.value = "";
  card.pair.disabled = true;
  card.req = m;
  card.seen = now;
  showMoonlightClaim(card);
}

function showMoonlightClaim(card: MoonlightCard) {
  // Anyone on the network can ask to pair under any name: the address is the heading
  const name = card.req.name;
  card.claim.hidden = name === "Device";
  card.claim.textContent = `Calls itself ${name}`;
  const by = card.req.asked_by;
  card.askedBy.hidden = !by;
  card.askedBy.textContent = by ? moonlightAskedBy(by, card.req.asked_by_why) : "";
}

/** A paired device relayed its PIN and the Host didn't pass it on. Only a device paired
 * before codes could be checked is vouched for: with the other reasons the request is another
 * device's, or nobody can say whose. */
function moonlightAskedBy(by: string, why: MoonlightRequest["asked_by_why"]): string {
  switch (why) {
    case "no_stored_cert":
      return `${by} sent a code. Type it here if you are pairing that device now.`;
    case "mismatch":
      return `${by} sent a code, but another device holds this request. Type the code only if you are pairing that device now. Otherwise press Cancel.`;
    default:
      return `${by} sent a code, but the engine can't say which device made this request. Type the code only if you can see it on that device now.`;
  }
}

/** The Name field's first value. A device paired before codes could be checked pairs under its
 * own name, as the Host expects; any other request keeps its claim. */
const moonlightDefaultName = (m: MoonlightRequest) => (m.asked_by_why === "no_stored_cert" && m.asked_by) || m.name;

/** The engine's limit on a client's name, in bytes. */
const MOONLIGHT_NAME_MAX = 128;
const moonlightNameFits = (c: MoonlightCard) => new TextEncoder().encode(c.name.value.trim()).length <= MOONLIGHT_NAME_MAX;
const moonlightPairable = (c: MoonlightCard) => c.pin.value.length === 4 && moonlightPairing === null && !c.cancelling && moonlightNameFits(c);

function moonlightCard(m: MoonlightRequest): MoonlightCard {
  const pin = h("input", {
    class: "pv-field", inputmode: "numeric", maxlength: 4, autocomplete: "off", spellcheck: "false", "aria-label": "Code",
    oninput: () => { pin.value = pin.value.replace(/\D/g, ""); pair.disabled = !moonlightPairable(card); },
    onkeydown: (e: KeyboardEvent) => { if (e.key === "Enter") void pairMoonlight(card); },
  });
  const name = h("input", {
    class: "pv-field", value: moonlightDefaultName(m), autocomplete: "off", spellcheck: "false", "aria-label": "Name",
    oninput: () => { tooLong.hidden = moonlightNameFits(card); pair.disabled = !moonlightPairable(card); },
    onkeydown: (e: KeyboardEvent) => { if (e.key === "Enter") void pairMoonlight(card); },
  });
  const tooLong = h("span", { class: "small", role: "alert", style: "color:var(--red)" }, "Name too long");
  tooLong.hidden = true;
  const pair = h("button", { class: "pv-btn primary", disabled: true, "data-press": `pair:${moonlightKey(m)}`, onclick: () => void pairMoonlight(card) }, "Pair");
  const cancel = h("button", { class: "pv-btn", "data-press": `cancel:${moonlightKey(m)}`, onclick: () => void cancelMoonlight(card) }, "Cancel");
  const title = h("h3", null, m.address ? `Device at ${m.address}` : "Device");
  const claim = h("span", { class: "small muted", style: "overflow-wrap:anywhere" });
  const askedBy = h("span", { class: "small", style: "overflow-wrap:anywhere" });
  const stale = h("span", { class: "small muted" }, "If the device stopped waiting, pair again there. Cancel lets another device pair.");
  stale.hidden = true;
  const el = h("div", { class: "list-item" },
    h("div", { class: "grow" }, title, claim, askedBy,
      h("span", { class: "small muted" }, "Only enter a code you can see on your own device."),
      stale),
    h("label", { class: "field pin" }, "Code", pin),
    h("label", { class: "field pin-name" }, "Name", name, tooLong),
    h("div", { class: "pair-btns" }, pair, cancel));
  const card: MoonlightCard = { req: m, el, title, claim, askedBy, stale, pin, name, pair, cancel, seen: Date.now(), cancelling: false };
  showMoonlightClaim(card);
  return card;
}

async function pairMoonlight(card: MoonlightCard) {
  if (!moonlightPairable(card)) return;
  const id = card.req.id;
  moonlightPairing = id;
  moonlightAsked++;
  moonlightNote = null;
  keepFocus(() => {
    for (const c of moonlightCards.values()) c.pair.disabled = true;
    card.pair.textContent = "Pairing…";
    card.cancel.disabled = card.pin.disabled = card.name.disabled = true;
    syncMoonlight();
  });
  let paired = false;
  try {
    toast(`${await api.pairMoonlight(id, card.pin.value, card.name.value)} paired`);
    paired = true;
  } catch (e) {
    moonlightNote = errorText(e);
    // Leaving Devices took the section's line out of sight
    if (page !== "tvs") toast(moonlightNote, true);
  }
  card.pair.textContent = "Pair";
  card.cancel.disabled = card.pin.disabled = card.name.disabled = false;
  moonlightPairing = null;
  for (const c of moonlightCards.values()) c.pair.disabled = !moonlightPairable(c);
  if (paired) {
    showMoonlight({ ...moonlight, waiting: moonlight.waiting.filter((o) => o.id !== id) });
    void askCodeDevices();
  }
  else keepFocus(syncMoonlight);
  // A PIN the engine got ended its request, which takes the card away with what's typed;
  // one that never got there (a name too long) stays for another try
  void askMoonlight();
}

async function cancelMoonlight(card: MoonlightCard) {
  const id = card.req.id;
  moonlightAsked++;
  moonlightNote = null;
  card.cancelling = true;
  keepFocus(() => { card.pair.disabled = card.cancel.disabled = true; });
  try {
    await api.cancelMoonlight(id);
    // A poll sent while this ran may still list it
    moonlightAsked++;
    showMoonlight({ ...moonlight, waiting: moonlight.waiting.filter((o) => o.id !== id) });
  } catch (e) {
    moonlightNote = errorText(e);
    card.cancel.disabled = false;
  }
  card.cancelling = false;
  card.pair.disabled = !moonlightPairable(card);
  keepFocus(syncMoonlight);
}

function moonlightSection(): HTMLElement {
  syncMoonlight();
  if (Date.now() - codeDevicesAskedAt >= CODE_DEVICES_POLL_MS) void askCodeDevices();
  return kept("moonlight", moonlightBox);
}

// Under Paired, the devices paired with a code: the engine's clients that no paired device owns.
// The list is a node of its own, brought up to date when what it shows changes.
const CODE_DEVICES_POLL_MS = 10_000;
let codeDevices: CodeDevice[] = [];
let codeDevicesShown = "";
let codeDeviceEditing: string | null = null;
let codeDevicesAskedAt = 0;

async function askCodeDevices() {
  codeDevicesAskedAt = Date.now();
  try {
    codeDevices = await api.codeDevices();
    syncCodeDevices();
  } catch {
    /* the rows stay; Health says when the engine can't be reached */
  }
}

function syncCodeDevices() {
  // An open rename keeps what's typed; the next answer after it closes shows any change
  if (codeDevices.some((d) => d.uuid === codeDeviceEditing)) return;
  codeDeviceEditing = null;
  const shown = JSON.stringify(codeDevices);
  if (shown === codeDevicesShown) return;
  showCodeDevices(shown);
}

/** `focus`: what gets the focus (a selector). */
function showCodeDevices(shown: string, focus?: string) {
  codeDevicesShown = shown;
  const wasEmpty = codeDevicesList.childElementCount === 0;
  keepFocus(() => {
    patchChildren(codeDevicesList, codeDevices.map(codeDeviceRow));
    if (focus) focusAfterRender(codeDevicesList.querySelector<HTMLElement>(focus));
  });
  codeDevicesList.style.display = codeDevices.length ? "" : "none";
  // The Paired section's empty text comes and goes with the list
  if (page === "tvs" && wasEmpty !== !codeDevices.length) render();
}

const redrawCodeDevices = (focus?: string) => showCodeDevices(JSON.stringify(codeDevices), focus);

function setCodeDeviceEditing(uuid: string | null, focus?: string) {
  codeDeviceEditing = uuid;
  redrawCodeDevices(focus);
}

function codeDeviceRow(d: CodeDevice): HTMLElement {
  const key = `code:${d.uuid}`;
  const off = rowBusy.has(key);
  return h("div", { class: "list-item", "data-key": key, "aria-busy": String(off) },
    h("div", { class: "grow" },
      codeDeviceEditing === d.uuid
        ? h("input", {
            class: "pv-input", value: d.name, maxlength: 64, "aria-label": "Device name",
            // Only Enter saves; leaving the field keeps it open, and Escape or Rename closes it
            onkeydown: (e: KeyboardEvent) => {
              if (e.key !== "Enter" && e.key !== "Escape") return;
              e.preventDefault(); // else the same Enter presses Rename
              const v = (e.target as HTMLInputElement).value.trim();
              setCodeDeviceEditing(null, inRow(key, '[data-act="rename"]'));
              if (e.key === "Enter" && v && v !== d.name) void act(() => api.renameCodeDevice(d.uuid, v)).then(askCodeDevices);
            },
          })
        : h("h3", null, d.name),
      rowErrorLine(key)),
    h("button", { class: "pv-btn small", disabled: off, "data-act": "rename", onclick: () => {
      if (codeDeviceEditing === d.uuid) setCodeDeviceEditing(null);
      else setCodeDeviceEditing(d.uuid, inRow(key, ".pv-input"));
    } }, "Rename"),
    h("button", { class: "pv-btn small danger", disabled: off, "data-press": `unpair:${d.uuid}`, onclick: async () => {
      if (await confirmed(`Unpair ${d.name}?`, "It needs a new code to stream again.", "Unpair", { danger: true })) {
        void rowAct(key, () => api.unpairCodeDevice(d.uuid).finally(askCodeDevices), "Unpaired", redrawCodeDevices);
      }
    } }, "Unpair"));
}

/** On Sources: someone pressed Pair in Moonlight, and Devices is where the PIN goes. */
function moonlightBanner(): HTMLElement | null {
  const m = moonlight.waiting[moonlight.waiting.length - 1];
  if (!m) return null;
  return h("div", { class: "card pad", "data-key": "moonlight-banner" },
    h("div", { class: "row" },
      h("div", { style: "display:flex;flex-direction:column;gap:4px;flex:1 1 320px;min-width:0" },
        h("h3", null, "A device needs a code"),
        m.address ? h("span", { class: "muted" }, m.address) : null),
      h("button", { class: "pv-btn primary", onclick: () => openPage("tvs") }, "Enter code")));
}

const transportWord: Record<NetworkTest["transport"], string> = { ethernet: "Ethernet", wifi: "Wi-Fi", other: "Network" };

/** A device's last network test on its row: "Ethernet · about 300 Mbps · tested 2 h ago", and a hint when slow. */
function networkLine(t: NetworkTest | null | undefined): HTMLElement | null {
  if (!t) return null;
  const rate = t.at_least ? `${t.link_mbps} Mbps or more` : `about ${Math.max(10, Math.round(t.link_mbps / 10) * 10)} Mbps`;
  const hint = t.verdict === "slow_hub"
    ? "Slower than expected. Plug the USB-C hub into the device before the monitor."
    : t.verdict === "slow_100" ? "100 Mbps adapter. Fine for HEVC, too slow for PyroWave." : null;
  return h("span", { class: "small muted net-test" },
    h("span", { style: "padding-right:8px" }, `${transportWord[t.transport] ?? "Network"} · ${rate} · tested ${ago(t.tested_at)}`),
    hint ? h("span", { class: "state warn", title: hint }, t.verdict === "slow_100" ? "100 Mbps" : "Slow link") : null,
    hint ? h("span", { class: "small muted", style: "display:block" }, hint) : null);
}

// ------------------------------------------------------------ Health

/** Health is running (its button shows it), and when it last finished (ms). */
let healthRunning = false;
let healthCheckedAt: number | null = null;
/** The checks are from before the engine's last start. */
let healthStale = false;
/** Counts those starts, so a run that began before one isn't taken for its result. */
let healthRound = 0;
/** The waits between runs while the engine has no result yet. The last one repeats. */
const HEALTH_RETRY_MS = [2000, 4000, 8000, 16000, 30000];
let healthTries = 0;
let healthTimer = 0;
/** When the engine's service and its API were last seen coming up (performance.now()). */
const NOT_SEEN = { active: -Infinity, running: -Infinity };
let cameUpAt = { ...NOT_SEEN };
/** Another start this soon after the last one may be a crash loop. */
const CRASH_LOOP_MS = 60000;

/** The engine's service runs and its API doesn't answer yet. */
function engineStarting(): boolean {
  if (!ui || ui.status.engine.running) return false;
  return ui.status.engine.state === "restarting"
    || (ui.engine.active && (healthStale || ui.health.some((c) => c.id === "engine" && c.pending)));
}

/** Whether another run can change the result soon. A failed encoder probe may have been a passing
 *  failure (graphics memory full): the engine probes again when a stream starts. */
function healthUnsettled(): boolean {
  if (!ui) return false;
  const running = ui.status.engine.running;
  return healthStale || ui.health.some((c) => (c.pending && (running || c.id === "engine"))
    || (running && c.state === "fail" && c.blocks_all && (c.id === "encoders" || c.id === "engine_build")));
}

async function runHealth() {
  if (healthRunning) return;
  clearTimeout(healthTimer);
  healthTimer = 0;
  healthRunning = true;
  const round = healthRound;
  render();
  try {
    const checks = await api.runHealth();
    // Read after the wait: a refresh meanwhile replaced `ui`
    if (ui) ui.health = checks;
    healthCheckedAt = Date.now();
  } catch (e) {
    toast(errorText(e), true);
  } finally {
    healthRunning = false;
  }
  if (round === healthRound) healthStale = false;
  followHealth();
  render();
}

/** Run Health again, ever later and then every 30 s, while its result isn't settled. */
function followHealth() {
  if (!healthUnsettled()) {
    if (performance.now() - Math.max(cameUpAt.active, cameUpAt.running) >= CRASH_LOOP_MS) healthTries = 0;
    clearTimeout(healthTimer);
    healthTimer = 0;
    return;
  }
  if (healthTimer || healthRunning || document.hidden) return;
  healthTimer = window.setTimeout(() => {
    healthTimer = 0;
    // Hidden meanwhile: the window coming back goes on
    if (document.hidden) return;
    healthTries++;
    void runHealth();
  }, HEALTH_RETRY_MS[Math.min(healthTries, HEALTH_RETRY_MS.length - 1)]);
}
document.addEventListener("visibilitychange", followHealth);

/** The engine started: its checks run again, and the old ones no longer count. */
function recheckHealth() {
  healthStale = true;
  healthRound++;
  healthTries = 0;
  void runHealth();
}

/** The engine's service or API came up. In a crash loop the waits go on instead of starting over. */
function engineCameUp(what: keyof typeof NOT_SEEN) {
  const last = cameUpAt[what];
  cameUpAt[what] = performance.now();
  if (cameUpAt[what] - last >= CRASH_LOOP_MS) return recheckHealth();
  healthStale = true;
  healthRound++;
  followHealth();
}

/** The engine's start or restart, then Health. A failed one leaves the checks as they are. */
async function thenHealth(start: Promise<unknown>) {
  await start;
  cameUpAt = { ...NOT_SEEN };
  recheckHealth();
}

/** Failing checks first, then warnings; otherwise the backend's order. */
const severity: Record<Check["state"], number> = { fail: 0, warn: 1, unknown: 2, ok: 3 };
const bySeverity = (checks: Check[]) => [...checks].sort((a, b) => severity[a.state] - severity[b.state]);

/** The check whose fix runs now: its button says so and every fix button waits (a fix can
 * take seconds before Windows' UAC prompt shows, and a second click ran it twice). */
let fixRunning: string | null = null;

/**
 * Windows streams the secure desktop, so its approval prompt (UAC) raised during a stream shows
 * only on the streaming device; this PC shows a dimmed screen (decision 3, VM 0018 D). An action
 * that asks for approval says so first, and offers only Cancel or End stream: ending it brings
 * the prompt here (owner, 2026-11-08: no "Continue"). `needs`: the action's own sentence.
 */
async function approveAtThePc(needs: string, run: () => Promise<unknown>) {
  if (ui!.settings.platform !== "windows" || !ui!.status.streaming) { await run(); return; }
  const to = streamingTo(ui!.status) ?? "the device";
  // The shield: after "End stream" Windows asks here
  if (!(await confirmed(`Approve on ${to}?`,
    [needs, " ", ...fill("While you stream, Windows shows its prompt on {device}, and this PC's monitors dim. End the stream to approve here.", { device: named(to) })],
    "End stream", { shield: true }))) return;
  try {
    await api.endStreamForApproval();
  } catch (e) {
    toast(errorText(e), true);
    return;
  }
  await run();
}

/** The fixes that ask Windows for approval, with what they say about it. */
const FIXES_WITH_APPROVAL: Record<string, string> = {
  firewall: "Opening the firewall needs administrator approval.",
};

/** Run a check's fix from a click, asking first when the fix says so. */
function runFix(c: Check) {
  if (fixRunning) return;
  const needs = FIXES_WITH_APPROVAL[c.id];
  if (needs) void approveAtThePc(needs, () => runFixNow(c));
  else void runFixNow(c);
}

async function runFixNow(c: Check) {
  if (fixRunning) return;
  const fix = c.fix!;
  if (fix.confirm && !(await confirmed(`${fix.label}?`, fix.confirm, fix.label))) return;
  fixRunning = c.id;
  render();
  // Cleared before act's refresh renders the result
  const running = async (f: () => Promise<unknown>) => {
    try {
      await f();
    } finally {
      fixRunning = null;
    }
  };
  await act(() => running(() => api.runFix(c.id)), "Done");
}

/** Settings › Lock and sleep: put back a setting Health turned off (GNOME and KDE). */
async function runUndo(c: Check) {
  if (fixRunning) return;
  const undo = c.undo!;
  if (!(await confirmed(`${undo.label}?`, undo.confirm ?? "", undo.label))) return;
  fixRunning = c.id;
  render();
  try {
    await act(async () => {
      try {
        await api.runFix(`${c.id}_undo`);
      } finally {
        fixRunning = null;
      }
    }, "Done");
  } finally {
    fixRunning = null;
  }
}

/** A check's fix button: busy while its fix runs, off while any fix runs. */
function fixButton(c: Check, primary: boolean): HTMLElement {
  const mine = fixRunning === c.id;
  return h("button", { class: "pv-btn" + (primary ? " primary" : ""), "data-key": `fix:${c.id}`, disabled: busy || fixRunning !== null, "aria-busy": String(mine), onclick: () => runFix(c) },
    mine ? "Fixing…" : c.fix!.label);
}

function checkItem(c: Check): HTMLElement {
  const word = { ok: "OK", warn: "Check", fail: "Failing", unknown: "Unknown" }[c.state];
  return h("div", { class: `list-item ${c.state}`, "data-key": `check:${c.id}`, style: "align-items:flex-start" },
    h("span", { class: `state ${c.state}` }, word),
    h("div", { class: "grow" },
      h("h3", null, c.title),
      h("span", { class: "muted" }, c.detail),
      // The raw cause on its own line, as under Settings › Updates' check
      c.reason ? h("span", { class: "small muted mono", style: "display:block;word-break:break-word" }, c.reason) : null,
      c.fix?.command ? h("pre", { class: "cmd" }, c.fix.command) : null),
    c.fix ? fixButton(c, c.state === "fail") : null);
}

/** On Sources: failing checks (firewall, engine, …) right away, not only as a nav badge. */
function healthBanner(): HTMLElement | null {
  const fails = bySeverity(ui!.health).filter((c) => c.state === "fail");
  if (!fails.length) return null;
  const first = fails[0];
  return h("div", { class: "card pad alert", "data-key": "health-banner", role: "alert" },
    h("div", { class: "row", style: "align-items:flex-start" },
      h("div", { style: "display:flex;flex-direction:column;gap:4px;flex:1 1 320px;min-width:0" },
        h("h3", null, checksNeedAttention(fails.length)),
        h("span", { class: "muted" }, `${first.title}: ${first.detail}`)),
      h("button", { class: "pv-btn primary", onclick: () => { page = "health"; render(); void runHealth(); } }, "Open Health")));
}

async function openEngineLog() {
  const m: LogModal = { kind: "log", text: null, problem: null };
  modal = m;
  renderModal();
  try {
    m.text = await api.engineLogView();
  } catch (e) {
    m.problem = errorText(e);
  }
  if (modal !== m) return;
  renderModal();
  const pre = document.querySelector<HTMLElement>("#modal-root pre");
  if (pre) pre.scrollTop = pre.scrollHeight;
}

function logModal(m: LogModal): HTMLElement {
  return h("div", { class: "modal", role: "dialog", "aria-modal": "true", "aria-label": "Engine log" },
    h("div", { class: "modal-head" }, h("h2", null, "Engine log"), h("button", { class: "pv-icon", "aria-label": "Close", onclick: closeModal }, icon(ICONS.close, 18))),
    h("div", { class: "modal-body" },
      m.problem ? h("div", { class: "empty" }, m.problem)
      : m.text === null ? h("div", { class: "empty" }, "Reading the log…")
      : m.text ? h("pre", { class: "cmd log-view", tabindex: "0" }, m.text)
      : h("div", { class: "empty" }, "The log is empty.")),
    h("div", { class: "modal-foot" }, h("button", { class: "pv-btn", "data-autofocus": "true", onclick: closeModal }, "Close")));
}

function healthPage(): HTMLElement[] {
  const checks = bySeverity(ui!.health);
  return [
    header("Health", "Checks that keep latency low and the TV able to connect.",
      h("div", { style: "display:flex;gap:8px;flex-wrap:wrap" },
        h("button", { class: "pv-btn", onclick: () => void openEngineLog() }, "Show log"),
        ui!.settings.platform === "windows"
          ? h("button", { class: "pv-btn", onclick: async () => {
              const to = ui!.status.streaming ? streamingTo(ui!.status) : null;
              if (!(await confirmed("Restore displays?",
                to ? fill("The stream to {device} ends, its app closes and the PC's monitors come back.", { device: named(to) })
                  : "Any app left on the device's display closes, and the PC's monitors come back.",
                "Restore", { focusAction: !to }))) return;
              toast("Restoring the monitors…");
              void act(() => api.restoreDisplays(), "Monitors restored");
            } }, "Restore displays")
          : null,
        h("button", { class: "pv-btn", onclick: openReport }, "Send a report…"),
        healthCheckedAt && !healthRunning
          ? h("span", { class: "small muted", style: "align-self:center" }, `Checked ${new Date(healthCheckedAt).toLocaleTimeString()}`)
          : null,
        h("button", { class: "pv-btn", "data-key": "run-health", disabled: healthRunning, "aria-busy": String(healthRunning), onclick: () => { healthTries = 0; void runHealth(); } }, healthRunning ? "Checking…" : "Check again"))),
    checks.length ? h("div", { class: "list" }, checks.map(checkItem)) : h("div", { class: "empty" }, "Checking…"),
  ];
}

// ------------------------------------------------------------ Settings

/** GNOME and KDE: the lock and sleep settings Health turned off, each with its Undo (the
 *  GNOME/KDE plan's session setup). Shown only while one is changed. */
function sessionCard(): HTMLElement | null {
  const changed = ui!.health.filter((c) => c.undo);
  if (!changed.length) return null;
  return h("div", { class: "card pad", "data-key": "session" },
    h("h3", null, "Lock and sleep"),
    h("span", { class: "small muted" }, "Pyrovision Host turned these off so devices can connect any time."),
    changed.map((c) => h("div", { class: "row", "data-key": `undo:${c.id}`, style: "align-items:center" },
      h("span", { class: "grow" }, c.title),
      h("button", { class: "pv-btn", disabled: busy || fixRunning !== null, "aria-busy": String(fixRunning === c.id), onclick: () => void runUndo(c) },
        c.undo!.label))));
}

/** Settings opens: read the engine service and package versions now (the state caches them). */
async function refreshEngineInfo() {
  try {
    if (ui) ui.engine = await api.engineInfo();
  } catch {
    /* shown as unknown */
  }
  if (page === "settings") render();
}

/** Settings → Engine: the engine service, started, stopped and restarted from here. */
function engineCard(): HTMLElement {
  const e = ui!.engine;
  const streaming = ui!.status.streaming;
  const state = !e.installed ? "Not installed as a service" : e.active ? "Running" : "Stopped";
  const version = ui!.status.engine.version;
  return h("div", { class: "card pad", "data-key": "engine" },
    h("div", { class: "row", style: "align-items:flex-start" },
      h("div", { style: "display:flex;flex-direction:column;gap:4px;flex:1 1 320px;min-width:0" },
        h("h3", null, "Pyrovision Engine ",
          h("span", { class: `state ${!e.installed ? "unknown" : e.active ? "ok" : "fail"}`, style: "margin-left:8px" }, state)),
        h("span", { class: "small muted" }, [
          e.service && `Service ${e.service}`,
          version && `version ${version}`,
          e.installed && (e.enabled ? "starts at login" : "doesn't start at login"),
        ].filter(Boolean).join(" · ")),
        h("span", { class: "small muted" }, "Pyrovision Host starts the engine when it starts. Stopping or restarting it ends a running stream.")),
      h("div", { style: "display:flex;flex-direction:column;margin-left:auto;align-items:flex-end;gap:8px" },
        h("div", { style: "display:flex;gap:8px;flex-wrap:wrap" },
          e.active
            ? h("button", { class: "pv-btn", disabled: busy || !e.installed, onclick: () => void stopEngineAsked() }, "Stop")
            : h("button", { class: "pv-btn primary", disabled: busy || !e.installed, onclick: () => act(() => thenHealth(api.startEngine()), "Engine started") }, "Start"),
          h("button", { class: "pv-btn", disabled: busy || streaming, "aria-describedby": streaming ? "restart-why-engine" : null, onclick: () => act(() => thenHealth(api.restartEngine()), "Engine restarting") }, "Restart")),
        restartWhy("restart-why-engine"))));
}

/** Settings › Stop. During a stream: Windows asks for approval, on the device (approveAtThePc
 * says so); elsewhere the stream's end is confirmed. */
async function stopEngineAsked() {
  const stop = () => act(() => api.stopEngine(), "Pyrovision service stopped");
  const to = ui!.status.streaming ? streamingTo(ui!.status) : null;
  if (ui!.settings.platform === "windows") {
    await approveAtThePc("Stopping the Pyrovision service needs administrator approval.", stop);
    return;
  }
  if (to && !(await confirmed("Stop the Pyrovision service?",
    fill("The stream to {device} ends, and devices can't connect until you start it again.", { device: named(to) }), "Stop"))) return;
  void stop();
}

// ------------------------------------------------------------ Settings → Updates

let updatePath: string | null = null;
let updateScan: UpdateScan | null = null;

const resultWord: Record<string, string> = { installed: "Installed", rejected: "Refused", failed: "Didn't install" };
/** The folded last result, as one phrase: "Last update didn't install (time)". */
const lastResultLine: Record<string, string> = { installed: "Last update installed", rejected: "Last update refused", failed: "Last update didn't install" };
const resultClass = (r: string) => (r === "installed" ? "ok" : "fail");

function resultList(results: InstallResult[]): HTMLElement {
  return h("div", { class: "list" }, results.map((r) =>
    h("div", { class: "list-item", style: "align-items:flex-start" },
      h("span", { class: `state ${resultClass(r.result)}` }, resultWord[r.result] ?? r.result),
      h("div", { class: "grow" },
        h("h3", null, r.package || r.file),
        h("span", { class: "small muted" }, r.version ?? r.file),
        r.reason ? h("span", { class: "muted" }, r.reason) : null,
        r.pacman ? h("details", null, h("summary", { class: "small muted" }, "pacman output"), h("pre", { class: "cmd" }, r.pacman)) : null))));
}

async function scanUpdates(path: string) {
  updatePath = path;
  try {
    busy = true;
    updateScan = await api.scanUpdates(path);
    if (!updateScan.sets.length) toast("No Pyrovision packages there");
  } catch (e) {
    updateScan = null;
    toast(errorText(e), true);
  } finally {
    busy = false;
  }
  render();
}

async function installSet(set: UpdateSet) {
  const paths = [set.package.path];
  const to = ui!.status.streaming ? streamingTo(ui!.status) : null;
  // Focus on Install only when nothing is lost by a stray Enter
  if (!(await confirmed(`Install Pyrovision ${set.version}?`,
    !set.newer ? `${set.version} isn't newer than this one, so it won't install.`
      : to ? fill("Pyrovision restarts to finish, and the stream to {device} ends.", { device: named(to) })
      : "Pyrovision restarts to finish.",
    "Install", { focusAction: set.newer && !to }))) return;
  void act(() => api.startUpdate(paths), "Handed to the auto-installer");
}

const componentWord: Record<string, string> = {
  pyrovision: "Pyrovision", windows: "Pyrovision Host", "pyrovision-host": "Pyrovision Host", "pyrovision-engine": "Pyrovision Engine",
};
/** The package a .deb or .rpm install came as, by its package manager. */
const packageKind: Record<string, string> = { dpkg: ".deb", rpm: ".rpm" };

/** The driver rows' texts: the display each device gets, and the controllers. */
const DRIVER_TEXT: Record<DriverId, { name: string; on: { help: string }; off: { help: string } }> = {
  display: {
    name: "Device displays",
    on: { help: "Each device gets a display at its own size." },
    off: { help: "Turn it on to give each device a display at its own size. Off, devices show one of this PC's monitors." },
  },
  gamepad: {
    name: "Controllers",
    on: { help: "Games on this PC see the device's controllers." },
    off: { help: "Turn it on to play with a controller. Keyboard and mouse work without it." },
  },
};
type DriverStateText = { word: string; tone: Check["state"]; help?: string };
const DRIVER_STATE: Record<Exclude<DriverRowState, "asking" | "working">, DriverStateText> = {
  off: { word: "Off", tone: "unknown" },
  on: { word: "On", tone: "ok" },
  update: { word: "On", tone: "ok", help: "This version of Pyrovision Host has a newer driver. The one you have stays until you update it." },
  other: { word: "On", tone: "ok", help: "Another driver on this PC does this." },
  not_started: { word: "Check", tone: "warn", help: "The driver isn't running. Turn it on again, or restart Windows." },
  restart: { word: "Restart needed", tone: "warn", help: "Restart Windows to finish." },
  unknown: { word: "Unknown", tone: "unknown", help: "Windows didn't say whether this is on. Check again in Health." },
};

function driverStateText(d: DriverView): DriverStateText {
  if (d.state !== "asking" && d.state !== "working") return DRIVER_STATE[d.state];
  const word = d.updating ? "Updating…" : d.turning_on ? "Turning on…" : "Turning off…";
  const asking = { help: "Windows is asking for permission. Choose Yes to go on." };
  const installing = { help: "Devices can't stream until this is done. If Windows asks about device software from Pyrovision Inc., choose Install." };
  const removing = { help: "Devices can't stream until this is done." };
  return { word, tone: "unknown", ...(d.state === "asking" ? asking : d.turning_on ? installing : removing) };
}

/** One driver: its state, what it does or waits for, how the last change ended, its buttons. */
function driverRow(d: DriverView, held: boolean): HTMLElement {
  const id = `driver-${d.driver}`;
  const ids = (...parts: string[]) => parts.map((p) => id + "-" + p).join(" ");
  const changing = d.state === "asking" || d.state === "working";
  const text = driverStateText(d);
  const help = text.help ?? DRIVER_TEXT[d.driver][d.state === "off" ? "off" : "on"].help;
  const on = changing ? d.turning_on : d.state !== "on";
  // A driver that was here before Pyrovision has no "Turn off": it would only be refused
  const main = changing || (d.state === "on" ? d.ours : ["off", "update", "not_started"].includes(d.state));
  const button = (part: string, label: string, held: boolean, onclick: () => void) =>
    h("button", { class: "pv-btn", id: ids(part), "data-key": part, "aria-disabled": held ? "true" : null, "aria-busy": String(changing),
      "aria-labelledby": ids(part, "name"), "aria-describedby": ["drivers-note", ids("line", "message")].join(" "),
      onclick: () => { if (!held) onclick(); } }, label);
  // This one is gone while the change runs: the row takes the focus
  const toRow = () => document.getElementById(id)?.focus({ preventScroll: true });
  // Off by aria-disabled, not disabled: a disabled button would drop the keyboard's focus
  return h("div", { class: "row", id, "data-key": id, tabindex: -1, role: "group", "aria-labelledby": ids("name") },
    h("div", { style: "display:flex;flex-direction:column;gap:4px;flex:1 1 320px;min-width:0" },
      h("div", { style: "display:flex;align-items:center;gap:10px" },
        h("span", { id: `${id}-name` }, DRIVER_TEXT[d.driver].name), h("span", { class: `state ${text.tone}` }, text.word)),
      h("span", { class: "small muted", id: `${id}-line` }, help),
      d.message ? h("span", { class: "small", id: `${id}-message` }, d.message) : null),
    h("div", { style: "display:flex;flex-wrap:wrap;gap:8px" },
      d.engine_down && !changing
        ? button("engine", "Restart engine", busy, () => { toRow(); void act(() => api.restartEngine(), "Engine restarting"); })
        : null,
      main
        ? button("button", d.state === "update" || d.updating ? "Update driver" : on ? "Turn on" : "Turn off", held || changing, () => void switchDriver(d.driver, on))
        : null,
      d.ours && ["update", "not_started"].includes(d.state) ? button("off", "Turn off", held, () => { toRow(); void switchDriver(d.driver, false); }) : null));
}

/** The Windows drivers: in Settings, and on Sources until a device is paired. */
function driversCard(title: string): HTMLElement | null {
  const rows = ui!.drivers;
  if (!rows.length) return null;
  const streaming = ui!.status.streaming;
  const held = streaming || rows.some((d) => d.state === "asking" || d.state === "working");
  return h("section", { class: "card pad", "data-key": "drivers", "aria-labelledby": "drivers-title" },
    h("div", { style: "display:flex;flex-direction:column;gap:4px" },
      h("h3", { id: "drivers-title" }, title),
      h("span", { class: "small muted", id: "drivers-note" }, streaming
        ? "End the stream to turn these on or off."
        : "Windows asks for permission, then maybe about device software from Pyrovision Inc. Devices can't stream until the change is done.")),
    rows.map((d) => driverRow(d, held)));
}

async function switchDriver(driver: DriverId, on: boolean) {
  const updates = on && ui!.drivers.some((d) => d.driver === driver && d.state === "update");
  try {
    const d = await api.switchDriver(driver, on);
    // Said too for who left the page, or can't see the row
    toast(d.message ?? (d.state === "restart" ? DRIVER_STATE.restart.help! : updates ? "Updated" : on ? "Turned on" : "Turned off"), !d.made);
  } catch (e) {
    toast(errorText(e), true);
  }
  await refresh();
  // The button is gone when the driver turned out not to be ours
  if (document.activeElement === document.body) document.getElementById(`driver-${driver}`)?.focus({ preventScroll: true });
  // Health has a line for each driver
  void runHealth();
}

/** An update file by its kind: GitHub renames release files (a space becomes a dot), so the
 * name the release list gives isn't always the name of the download. */
function fileKind(name: string): string {
  const low = name.toLowerCase();
  if (low.endsWith(".exe")) return "the .exe installer";
  if (low.endsWith(".msi")) return "the .msi installer";
  if (low.endsWith(".pkg.tar.zst")) return "the package";
  return name;
}

/** Settings › Updates' install button (Windows): the update client's signed offer, installed
 * through one Windows prompt and Windows Installer's own window. */
function installSection(i: UpdateInstallView | null): HTMLElement | null {
  if (!i) return null;
  const code = i.version_code;
  const button = code !== null && i.state !== "waiting" && i.state !== "done";
  return h("div", { class: "card pad", "data-key": "install", role: "status" },
    i.version ? h("h3", null, `Version ${i.version} is ready`) : null,
    i.message ? h("span", { class: i.state === "failed" ? "small" : "small muted" }, i.message) : null,
    button
      ? h("div", null, h("button", { class: "pv-btn primary", "data-act": "install", disabled: busy, onclick: () => act(() => api.installUpdate(code)) },
          i.state === "failed" ? "Try again" : "Install"))
      : null);
}

/** Settings › Updates, the automatic check: on by default, a plain read of a public file. */
function updateCheckSection(): HTMLElement {
  const c = ui!.update_check;
  const checking = c.state === "checking";
  const when = c.checked_at ? `Last checked ${ago(c.checked_at)}.` : "Not checked yet.";
  const a = c.available;
  let result = "";
  if (c.state === "refused") result = "Update file refused and ignored.";
  else if (c.state === "failed") result = "Couldn't check for updates.";
  else if (!a && c.latest) result = `Up to date (Pyrovision ${c.latest}).`;
  // The raw reason goes on its own line, not into the sentence
  const why = !checking && (c.state === "refused" || c.state === "failed") ? c.error ?? (c.state === "refused" ? "bad signature" : null) : null;
  const line = !c.key_set ? "This build can't check for updates." : checking ? "Checking…" : [when, result].filter(Boolean).join(" ");
  return h("div", { style: "display:flex;flex-direction:column;gap:8px" },
    h("label", { class: "check", style: "font-size:15px" },
      h("input", { type: "checkbox", checked: c.auto, disabled: !c.key_set, onchange: (e: Event) => act(() => api.setUpdateAuto((e.target as HTMLInputElement).checked)) }),
      "Check for updates automatically"),
    h("span", { class: "small muted" },
      "Once a day and shortly after Pyrovision Host starts, never while streaming. A check is a plain download of a public version file from GitHub, " +
      "with no identifiers. Like any website, GitHub (and any proxy on the way) sees your network's public IP address and the time. " +
      "Nothing is collected by us or sent to us."),
    a
      ? h("div", { class: "card pad", "data-key": "available", role: "status" },
          h("h3", null, `Version ${a.version} is available`, h("span", { class: "state ok", style: "margin-left:10px" }, "New")),
          a.notes ? h("span", null, a.notes) : null,
          h("span", { class: "small muted" }, a.components.map((x) => `${componentWord[x.component] ?? x.component} ${x.installed} → ${x.available}`).join(" · ")),
          // No hosted apt/dnf repo yet (a later branch): until one is set up, the release page is
          // the only way to the new .deb/.rpm, so the Download button stays
          a.managed_by
            ? h("span", { class: "small muted" },
              `Download the new ${packageKind[a.managed_by] ?? a.managed_by} package from the release page and install it with your package manager.`)
            : h("span", { class: "small muted" }, c.windows
              ? (a.files.length
                ? "Download the installer from the release page, compare its sha256 with the one below, then run it. Pyrovision Host updates in place but doesn't check the file."
                : "Download the installer from the release page and run it. Pyrovision Host updates in place, but doesn't check the installer file itself.")
              : "Download the package from the release page, then pick it below. A file the signed release list names is checked against its sha256 while it is copied."),
          // The expected sha256 from the signed release list, to copy and compare
          a.files.map((f) => h("div", { "data-key": `file:${f.name}`, style: "display:flex;flex-direction:column;gap:4px" },
            h("span", { class: "small muted", style: "overflow-wrap:anywhere" }, `Expected sha256 of ${fileKind(f.name)}`),
            commandBlock([f.sha256]))),
          h("div", null, h("button", { class: "pv-btn primary", onclick: () => act(() => api.openUpdatePage()) }, "Download")))
      : null,
    installSection(c.install),
    h("div", { class: "row", style: "align-items:center;gap:8px" },
      h("button", { class: "pv-btn", disabled: busy || checking || !c.key_set, onclick: () => act(() => api.checkUpdates(), "Checked") }, "Check now"),
      h("span", { class: "small muted" }, line)),
    why ? h("span", { class: "small muted mono", style: "word-break:break-word" }, why) : null);
}

function updatesCard(): HTMLElement {
  const e = ui!.engine;
  const u = ui!.update;
  const running = u.state === "copying" || u.state === "waiting";
  const installed = [
    `Engine package ${e.packages["pyrovision-engine"] ?? "not installed"}`,
    `Pyrovision Host package ${e.packages["pyrovision-host"] ?? "not installed"}`,
    `Pyrovision Host ${e.host_version} running`,
  ].join(" · ");
  // A .deb or .rpm install: its package manager installs the new one, the auto-installer (pacman) can't
  const sys = e.system_package;
  if (sys) {
    return h("div", { class: "card pad", "data-key": "updates" },
      h("h3", null, "Updates"),
      h("span", { class: "small muted" }, `${componentWord[sys.name] ?? sys.name} ${sys.version} (${packageKind[sys.manager] ?? sys.manager} package) · Pyrovision Host ${e.host_version} running`),
      updateCheckSection());
  }
  const path = h("input", {
    class: "pv-field", name: "update-path", value: updatePath ?? ui!.update_folder ?? "",
    placeholder: "~/Downloads, or a pyrovision-engine-….pkg.tar.zst",
    onkeydown: (ev: KeyboardEvent) => { if (ev.key === "Enter") { ev.preventDefault(); void scanUpdates((ev.target as HTMLInputElement).value); } },
  });
  const sets = updateScan?.sets ?? [];
  const last = updateScan?.last ?? null;
  return h("div", { class: "card pad", "data-key": "updates" },
    h("h3", null, "Updates"),
    h("span", { class: "small muted" }, installed),
    updateCheckSection(),
    h("span", { class: "small muted" }, "Installs a Pyrovision package from this PC (a release folder or a package file) through the auto-installer. Pyrovision downloads nothing itself."),
    h("div", { class: "row", style: "align-items:flex-end;gap:8px" },
      h("label", { class: "field", style: "flex:1 1 320px;min-width:0" }, "Folder or package file", path),
      h("button", { class: "pv-btn", disabled: busy, onclick: (ev: Event) => {
        void scanUpdates((ev.currentTarget as HTMLElement).closest(".row")!.querySelector<HTMLInputElement>('input[name="update-path"]')!.value);
      } }, "Find packages")),
    updateScan && !updateScan.installer_ready
      ? h("span", { class: "small muted" }, "The auto-installer isn't set up for this version: run sudo /usr/share/pyrovision/installer/setup-installer.sh once, or install with sudo pacman -U.")
      : null,
    sets.length
      ? h("div", { class: "list" }, sets.map((s) =>
          h("div", { class: "list-item", "data-key": `set:${s.version}` },
            h("div", { class: "grow" },
              h("h3", null, `Pyrovision ${s.version}`,
                h("span", { class: `state ${s.newer ? "ok" : "unknown"}`, style: "margin-left:10px" }, s.newer ? "Newer" : "Installed or older")),
              ),
            h("button", { class: "pv-btn" + (s.newer ? " primary" : ""), disabled: busy || running, onclick: () => void installSet(s) }, "Install"))))
      : null,
    u.state && u.state !== "idle"
      ? h("div", { class: "card pad" + (u.state === "rejected" || u.state === "failed" ? " alert" : ""), "data-key": "update", role: "status" },
          h("h3", null, running ? `Installing Pyrovision ${u.version ?? ""}…` : `Pyrovision ${u.version ?? ""}`,
            h("span", { class: `state ${running ? "warn" : u.state === "installed" ? "ok" : "fail"}`, style: "margin-left:10px" },
              running ? (u.state === "copying" ? "Copying" : "Waiting") : resultWord[u.state] ?? u.state)),
          u.message ? h("span", { class: "muted" }, u.message) : null,
          u.results.length ? resultList(u.results) : null,
          u.host_restart_needed
            ? h("div", null, h("button", { class: "pv-btn primary", onclick: () => act(() => api.restartHost()) }, "Restart Pyrovision Host"))
            : null)
      : last
        ? h("details", null,
            h("summary", { class: "small muted" }, `${lastResultLine[last.result] ?? `Last update: ${last.result}`} (${when(last.time)})`),
            resultList(last.results))
        : null);
}

function settingsPage(): (HTMLElement | null)[] {
  const s = ui!.settings;
  const field = (label: string, input: HTMLElement, hint?: string) =>
    h("label", { class: "field" }, label, input, hint ? h("span", { class: "small muted" }, hint) : null);
  const port = h("input", { class: "pv-field", name: "port", type: "number", min: 1024, max: 65535, value: s.link_port });
  const name = h("input", { class: "pv-field", name: "name", value: s.host_name, maxlength: 40 });
  const form = h("form", {
    class: "settings",
    onsubmit: (e: Event) => {
      e.preventDefault();
      // The live form: the fields built here may never have been on the page
      const live = e.currentTarget as HTMLFormElement;
      const value = (n: string) => (live.elements.namedItem(n) as HTMLInputElement).value;
      const showStored = formSent(live);
      let saved = false;
      void act(async () => {
        await api.saveSettings({ link_port: Number(value("port")), host_name: value("name") });
        saved = true;
      }, "Saved").then(() => {
        // Only after act's refresh: until then a status tick draws the old values
        if (!saved) return;
        showStored();
        render();
      });
    },
  },
    field("Pyrovision link port", port, "The TV connects here. Takes effect after a restart of the app."),
    field("PC name on the TV", name),
    h("div", { style: "display:flex;align-items:flex-end" }, h("button", { class: "pv-btn primary", type: "submit" }, "Save")));
  return [
    header("Settings", "The engine and how the TV finds this PC."),
    streamingCard(),
    h("div", { class: "card pad", "data-key": "link" }, h("h3", null, "Connection"), form),
    h("div", { class: "card pad", "data-key": "link-key" },
      fold("link",
        h("div", { class: "field" }, "Encryption key",
          h("div", null, h("button", { class: "pv-btn small danger", "aria-label": "Reset the encryption key", onclick: () => void resetLinkIdentity() }, "Reset")),
          h("span", { class: "small muted" }, "Makes a new key for this PC. Every encrypted device has to be paired again.")))),
    engineCard(),
    driversCard("Displays and controllers"),
    sessionCard(),
    h("div", { class: "card pad", "data-key": "startup" },
      h("h3", null, "Startup"),
      h("label", { class: "check", style: "font-size:15px" },
        h("input", { type: "checkbox", checked: ui!.autostart, onchange: (e: Event) => act(() => api.setAutostart((e.target as HTMLInputElement).checked)) }),
        "Start Pyrovision at login"),
      h("span", { class: "small muted" }, ui!.tray_shown
        ? "Pyrovision Host (in the tray) and the engine both start when you log in."
        : "Pyrovision Host and the engine start when you log in. This desktop has no tray, so reopen this window from the app list."),
      h("label", { class: "check", style: "font-size:15px" },
        h("input", { type: "checkbox", checked: ui!.stop_engine_on_quit, onchange: (e: Event) => act(() => api.setStopEngineOnQuit((e.target as HTMLInputElement).checked)) }),
        "Stop the engine on quit"),
      h("span", { class: "small muted" }, ui!.tray_shown
        ? "Off: the engine keeps serving paired devices after you quit Pyrovision Host from the tray."
        : "Off: the engine keeps serving paired devices after you quit Pyrovision Host."),
      // No tray, so no tray Quit: the same quit from here
      ui!.tray_shown ? null : h("div", { class: "row" },
        h("button", { class: "pv-btn small", onclick: () => void act(() => api.quitFromWindow()) }, "Quit")),
      h("span", { class: "small muted" }, `Platform: ${s.platform} · Pyrovision Host id ${s.host_id} · ${s.config_path}`)),
    updatesCard(),
    reportCard(),
    licenceCard(),
    removeCard(),
  ];
}

/** Settings › Licence: the app's licence (host/app/LICENSE), as the packages ship it. */
function licenceCard(): HTMLElement {
  return h("div", { class: "card pad", "data-key": "licence" },
    h("div", { class: "row", style: "align-items:flex-start" },
      h("div", { style: "display:flex;flex-direction:column;gap:4px;flex:1 1 320px;min-width:0" },
        h("h3", null, "Licence"),
        h("span", { class: "small muted" }, "Pyrovision Host, the engine and the TV app are free software under the GNU GPL version 3.")),
      h("button", { class: "pv-btn", onclick: () => { modal = { kind: "licence" }; renderModal(); } }, "Read licence")));
}

function licenceModal(): HTMLElement {
  return h("div", { class: "modal", role: "dialog", "aria-modal": "true", "aria-label": "Licence" },
    h("div", { class: "modal-head" }, h("h2", null, "Licence"), h("button", { class: "pv-icon", "aria-label": "Close", onclick: closeModal }, icon(ICONS.close, 18))),
    h("div", { class: "modal-body" }, h("pre", { class: "cmd log-view", tabindex: "0" }, licenceText)),
    h("div", { class: "modal-foot" }, h("button", { class: "pv-btn", "data-autofocus": "true", onclick: closeModal }, "Close")));
}

// ------------------------------------------------------------ Settings › Remove Pyrovision (Linux)
// Owner, 2026-11-08: nothing stays on the PC without the user seeing it and choosing. Each item
// pacman leaves is listed with a toggle; pairings and settings start on keep, the rest on remove.
// Pyrovision Host removes only the items in your own account, by id (the backend works out the
// paths); the root auto-installer's need sudo, so their commands are shown to copy, never run.

const isLinux = () => ui!.settings.platform.startsWith("linux");

function removeCard(): HTMLElement | null {
  if (!isLinux()) return null;
  return h("div", { class: "card pad", "data-key": "remove" },
    h("div", { class: "row", style: "align-items:flex-start" },
      h("div", { style: "display:flex;flex-direction:column;gap:4px;flex:1 1 320px;min-width:0" },
        h("h3", null, "Remove Pyrovision"),
        h("span", { class: "small muted" }, "Lists everything Pyrovision keeps on this PC. You pick what goes, then remove the app.")),
      h("button", { class: "pv-btn danger", onclick: () => void openRemove() }, "Review")));
}

interface RemoveModal {
  kind: "remove";
  data: Leftovers | null;
  problem: string | null;
  /** User items to remove, and root items whose commands are shown. */
  pick: Set<string>;
  rootPick: Set<string>;
  working: boolean;
  /** Why Remove stopped short, shown above the list: the Pyrovision service didn't stop
   *  (nothing removed), or the removal failed part way (the list is read again). */
  failed: { title: string; text: string } | null;
  /** After Remove: each item's result. Only Quit is left then. */
  done: Removed[] | null;
}

async function openRemove() {
  const m: RemoveModal = { kind: "remove", data: null, problem: null, pick: new Set(), rootPick: new Set(), working: false, failed: null, done: null };
  modal = m;
  renderModal();
  try {
    const d = await api.leftovers();
    m.data = d;
    for (const i of d.user) if (i.found === "present" && i.remove_by_default) m.pick.add(i.id);
    for (const r of d.root) if (r.found) m.rootPick.add(r.id);
  } catch (e) {
    m.problem = errorText(e);
  }
  if (modal === m) renderModal();
}

/** Copy a command block; where the clipboard isn't allowed, select it for Ctrl+C. */
async function copyBlock(pre: HTMLElement) {
  try {
    await navigator.clipboard.writeText(pre.textContent ?? "");
    toast("Copied");
  } catch {
    const range = document.createRange();
    range.selectNodeContents(pre);
    const sel = window.getSelection();
    sel?.removeAllRanges();
    sel?.addRange(range);
    toast("Press Ctrl+C to copy the selection");
  }
}

function commandBlock(lines: string[]): HTMLElement {
  const pre = h("pre", { class: "cmd copyable", tabindex: "0" }, lines.join("\n"));
  return h("div", { class: "cmd-block" }, pre,
    h("button", { class: "pv-btn small", onclick: (e: Event) => void copyBlock((e.currentTarget as HTMLElement).previousElementSibling as HTMLElement) }, "Copy"));
}

/** The root items' commands that are picked, then the package's. */
const rootCommands = (m: RemoveModal, d: Leftovers) =>
  d.root.filter((r) => m.rootPick.has(r.id)).flatMap((r) => r.commands);

function leftoverRow(id: string, label: string, help: string, paths: string[], state: "present" | "nothing" | "other", on: boolean,
  toggle: (on: boolean) => void, disabled: boolean): HTMLElement {
  const missing = state !== "present";
  return h("label", { class: "list-item leftover" + (missing ? " missing" : "") },
    h("input", { type: "checkbox", checked: on && !missing, disabled: disabled || missing, "aria-describedby": `lo-${id}`,
      onchange: (e: Event) => toggle((e.target as HTMLInputElement).checked) }),
    h("div", { class: "grow", id: `lo-${id}` },
      h("span", { class: "leftover-name" }, label,
        state === "nothing" ? h("span", { class: "state unknown", style: "margin-left:8px" }, "Not found") : null,
        state === "other" ? h("span", { class: "state warn", style: "margin-left:8px" }, "Left alone") : null),
      h("span", { class: "small muted" }, state === "other" ? "Something else is at this path, so it stays." : help),
      paths.map((p) => h("span", { class: "small muted mono", style: "overflow-wrap:anywhere" }, p))));
}

function removeChoose(m: RemoveModal, d: Leftovers): (HTMLElement | null)[] {
  const keepsPairings = !m.pick.has("config");
  const roots = rootCommands(m, d);
  const anyRoot = d.root.some((r) => r.found);
  return [
    m.failed ? h("div", { class: "card pad alert", role: "alert", style: "gap:6px" },
      h("h3", null, m.failed.title),
      h("span", { class: "muted" }, m.failed.text)) : null,
    h("span", { class: "muted" }, "Pick what goes. Nothing is removed until you confirm."),
    h("section", { style: "gap:10px" },
      h("h3", null, "In your account"),
      h("div", { class: "list" }, d.user.map((i) =>
        leftoverRow(i.id, i.label, i.help, i.path ? [i.path] : [], i.path ? i.found : "nothing", m.pick.has(i.id),
          (on) => { if (on) m.pick.add(i.id); else m.pick.delete(i.id); renderModal(); }, m.working))),
      keepsPairings ? null
        : h("span", { class: "small", role: "note", style: "color:var(--amber)" }, "Every device has to pair again after a reinstall.")),
    d.session.length ? h("section", { style: "gap:10px" },
      h("h3", null, "Lock and sleep"),
      h("span", { class: "small muted" }, "Pyrovision Host turned these off. Remove puts them back as they were."),
      h("div", { class: "list" }, d.session.map((s) => h("div", { class: "list-item" }, h("span", { class: "leftover-name" }, s.label))))) : null,
    h("section", { style: "gap:10px" },
      h("h3", null, "Needs administrator rights"),
      h("span", { class: "small muted" }, "Pyrovision Host doesn't run these. Copy the commands into a terminal."),
      h("div", { class: "list" }, d.root.map((r) =>
        leftoverRow(r.id, r.label, r.help, r.paths, r.found ? "present" : "nothing", m.rootPick.has(r.id),
          (on) => { if (on) m.rootPick.add(r.id); else m.rootPick.delete(r.id); renderModal(); }, m.working))),
      anyRoot && roots.length ? commandBlock(roots) : null),
    h("section", { style: "gap:10px" },
      h("h3", null, "Then remove the app"),
      h("span", { class: "small muted" }, "In a terminal, after this. It removes Pyrovision Host and its service."),
      commandBlock([d.remove_app]),
      h("span", { class: "small muted" }, "Firewall rules you added stay: sudo ufw status numbered lists them.")),
  ];
}

function removeDone(m: RemoveModal, d: Leftovers, done: Removed[]): (HTMLElement | null)[] {
  const stayed = done.filter((r) => !r.ok);
  // Left alone on purpose: never offered to remove by hand
  const yours = stayed.filter((r) => !r.changed);
  const label = (id: string) => d.user.find((i) => i.id === id)?.label ?? d.session.find((s) => s.id === id)?.label
    ?? (id === "session" ? "Lock and sleep" : id);
  // Quit removes the chosen items once more; a logout skips that, and what the app writes
  // while it closes can bring a folder back. These lines remove them by hand.
  const again = done.filter((r) => r.command).map((r) => r.command!);
  // A path that can't be written as a command: removed by hand
  const byHand = done.filter((r) => r.path && !r.command && !r.changed);
  return [
    stayed.length
      ? h("div", { class: "card pad alert", role: "alert", style: "gap:8px" },
          h("h3", null, "Some items stayed"),
          yours.length ? h("span", { class: "muted" }, "Remove them yourself, or quit and try again.") : null,
          stayed.some((r) => !r.path && !r.changed) ? h("span", { class: "muted" }, "Settings that weren't put back: turn them on again in your desktop's settings.") : null,
          h("div", { class: "list" }, stayed.map((r) =>
            h("div", { class: "list-item", style: "align-items:flex-start" },
              h("div", { class: "grow" },
                h("span", { class: "leftover-name" }, label(r.id)),
                r.path ? h("span", { class: "small muted mono", style: "overflow-wrap:anywhere" }, r.path) : null,
                r.changed ? h("span", { class: "small muted" }, "Left alone: it no longer looks like Pyrovision's.")
                  : r.reason ? h("span", { class: "small muted mono" }, r.reason) : null)))))
      : h("div", { class: "card pad", role: "status", style: "gap:6px" },
          h("h3", null, "Removed"),
          h("span", { class: "muted" }, "The Pyrovision service is stopped. Quit Pyrovision Host, then run the commands below.")),
    h("section", { style: "gap:10px" },
      h("h3", null, "In a terminal"),
      again.length ? h("span", { class: "small muted" }, "The rm lines remove the chosen items again, in case any came back after Quit.") : null,
      commandBlock([...again, ...rootCommands(m, d), d.remove_app]),
      byHand.length ? h("span", { class: "small muted" }, "Remove by hand, from a file manager, if they come back:") : null,
      byHand.map((r) => h("span", { class: "small muted mono", style: "overflow-wrap:anywhere" }, `${label(r.id)}: ${r.path}`))),
  ];
}

async function runRemove(m: RemoveModal) {
  const n = m.pick.size;
  const title = plural.select(n) === "one" ? "Remove 1 item?" : `Remove ${n} items?`;
  if (!(await confirmed(title,
    m.pick.has("config")
      ? "Pyrovision Host stops its service and removes them. Every device has to pair again."
      : "Pyrovision Host stops its service and removes them. Pairings and settings stay.",
    "Remove", { danger: true }))) return;
  m.working = true;
  m.failed = null;
  renderModal();
  try {
    const r = await api.removePyrovision([...m.pick]);
    if (r.state === "removed") m.done = r.items;
    else m.failed = { title: "Nothing was removed", text: r.reason };
  } catch (e) {
    // It may have stopped part way: the list shows what is there now
    m.failed = { title: "Removal may be incomplete", text: errorText(e) };
    try {
      m.data = await api.leftovers();
      m.pick = new Set(m.data.user.filter((i) => i.found === "present" && m.pick.has(i.id)).map((i) => i.id));
    } catch {
      /* the list stays as it was */
    }
  } finally {
    m.working = false;
  }
  if (modal === m) renderModal();
}

function removeModal(m: RemoveModal): HTMLElement {
  const d = m.data;
  const body = m.problem ? [h("div", { class: "empty" }, m.problem)]
    : !d ? [h("div", { class: "empty" }, "Looking for what Pyrovision keeps…")]
    : m.done ? removeDone(m, d, m.done)
    : removeChoose(m, d);
  // After Remove only Quit is left: the backend removes the same items again once the window closed
  const foot = m.done
    ? [h("button", { class: "pv-btn primary", "data-autofocus": "true", onclick: () => void api.quitHost() }, "Quit")]
    : [
        h("button", { class: "pv-btn", "data-autofocus": "true", disabled: m.working, onclick: closeModal }, "Cancel"),
        h("button", { class: "pv-btn danger", disabled: !d || m.working || m.pick.size === 0, "aria-busy": String(m.working), onclick: () => void runRemove(m) },
          m.working ? "Removing…" : "Remove"),
      ];
  return h("div", { class: "modal", role: "dialog", "aria-modal": "true", "aria-label": "Remove Pyrovision" },
    h("div", { class: "modal-head" }, h("h2", null, "Remove Pyrovision"),
      m.done ? null : h("button", { class: "pv-icon", "aria-label": "Close", disabled: m.working, onclick: closeModal }, icon(ICONS.close, 18))),
    h("div", { class: "modal-body" }, body),
    h("div", { class: "modal-foot", style: "flex-wrap:wrap" }, foot));
}

// ------------------------------------------------------------ Send a report…

/** Settings › Report a problem. */
function reportCard(): HTMLElement {
  return h("div", { class: "card pad", "data-key": "report" },
    h("div", { class: "row", style: "align-items:flex-start" },
      h("div", { style: "display:flex;flex-direction:column;gap:4px;flex:1 1 320px;min-width:0" },
        h("h3", null, "Report a problem"),
        h("span", { class: "small muted" }, "Saves logs and settings as one file. You see it first and remove personal details, then attach it to GitHub yourself: Pyrovision Host uploads nothing.")),
      h("button", { class: "pv-btn", onclick: openReport }, "Send a report…")));
}

type ReportModal = {
  kind: "report";
  step: "collecting" | "review" | "saved";
  remove: Set<RedactGroup>;
  preview: ReportPreview | null;
  /** The file shown in full, and its text. */
  open: string | null;
  text: string | null;
  saved: SavedReport | null;
  working: boolean;
  /** The kinds removed in the preview shown; Save saves exactly these. */
  previewed: Set<RedactGroup>;
};

const ALL_GROUPS: RedactGroup[] = ["users", "computers", "devices", "ips", "macs", "wifi", "serials", "emails"];
const sameSet = (a: Set<RedactGroup>, b: Set<RedactGroup>) => a.size === b.size && [...a].every((x) => b.has(x));

function openReport() {
  const m: ReportModal = { kind: "report", step: "collecting", remove: new Set(ALL_GROUPS), preview: null, open: null, text: null, saved: null, working: false, previewed: new Set(ALL_GROUPS) };
  modal = m;
  renderModal();
  void (async () => {
    try {
      const p = await api.reportPrepare();
      // Closed while collecting: drop what was collected (only that draft)
      if (modal !== m) { void api.reportClose(p.draft_id).catch(() => {}); return; }
      m.preview = p;
      m.step = "review";
    } catch (e) {
      if (modal !== m) return;
      toast(errorText(e), true);
      if (modal === m) closeModal();
      return;
    }
    renderModal();
  })();
}

const kb = (n: number) => (n < 1024 ? `${n} bytes` : n < 1024 * 1024 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`);

/** The kinds to remove changed, or a file was opened: preview again. */
async function reportRefresh(m: ReportModal) {
  m.working = true;
  renderModal();
  const id = m.preview!.draft_id;
  const want = new Set(m.remove);
  try {
    const remove = [...want];
    const p = await api.reportPreview(id, remove);
    m.text = m.open ? await api.reportFile(id, remove, m.open) : null;
    m.preview = p;
    m.previewed = want;
  } catch (e) {
    // Back to what the preview shows, so Save never saves something not seen
    m.remove = new Set(m.previewed);
    m.text = null;
    toast(errorText(e), true);
  } finally {
    m.working = false;
  }
  if (modal === m) renderModal();
}

async function reportSave(m: ReportModal) {
  m.working = true;
  renderModal();
  try {
    m.saved = await api.reportSave(m.preview!.draft_id, [...m.previewed]);
    m.step = "saved";
  } catch (e) {
    toast(errorText(e), true);
  } finally {
    m.working = false;
  }
  if (modal === m) renderModal();
}

function reportReview(m: ReportModal, p: ReportPreview): (HTMLElement | null)[] {
  const group = (g: ReportPreview["groups"][number]) =>
    h("label", { class: "check" },
      h("input", {
        type: "checkbox", checked: m.remove.has(g.id), disabled: m.working,
        onchange: (e: Event) => {
          if ((e.target as HTMLInputElement).checked) m.remove.add(g.id); else m.remove.delete(g.id);
          void reportRefresh(m);
        },
      }),
      `${g.label[0].toUpperCase()}${g.label.slice(1)}`, h("span", { class: "small muted" }, g.found ? ` (${g.found} found)` : " (none found)"));
  const kept = p.groups.filter((g) => !m.remove.has(g.id) && g.found > 0);
  return [
    h("span", { class: "muted" }, "Nothing is saved or sent yet. Each file opens below exactly as it will be saved."),
    h("div", { class: "card pad", style: "gap:8px" },
      h("h3", null, "Remove from the report"),
      h("div", { class: "fields-grid", style: "gap:6px 16px" }, p.groups.map(group)),
      h("span", { class: "small muted" }, "Each one becomes a numbered placeholder such as <user-1> or <lan-ip-2>. Make and model stay."),
      kept.length ? h("span", { class: "small", style: "color:var(--amber)" }, `Kept in the report: ${kept.map((g) => g.label).join(", ")}.`) : null),
    h("div", { class: "list" }, p.files.map((f) =>
      h("div", { class: "list-item", style: "align-items:flex-start;flex-direction:column;gap:6px" },
        h("div", { class: "row", style: "width:100%;align-items:center" },
          h("div", { class: "grow", style: "display:flex;flex-direction:column;gap:2px;min-width:0" },
            h("h3", { class: "mono" }, f.name),
            h("span", { class: "small muted" }, `${f.about} · ${kb(f.bytes)} · ${f.lines} lines`)),
          h("button", {
            class: "pv-btn small", disabled: m.working,
            onclick: () => { m.open = m.open === f.name ? null : f.name; m.text = null; void reportRefresh(m); },
          }, m.open === f.name ? "Hide" : "View")),
        m.open === f.name
          ? h("pre", { class: "cmd", style: "max-height:320px;overflow:auto;width:100%;box-sizing:border-box" }, m.text ?? "Loading…")
          : null))),
    h("span", { class: "small muted" }, `${p.files.length} files, ${kb(p.total_bytes)} before compression.`),
    h("details", null, h("summary", { class: "small muted" }, "Never in a report"), h("span", { class: "small muted" }, p.never)),
  ];
}

function reportSaved(s: SavedReport): HTMLElement[] {
  return [
    h("div", { class: "card pad", style: "gap:6px" },
      h("h3", null, "Report saved"),
      h("span", { class: "small mono", style: "word-break:break-all" }, s.path),
      h("span", { class: "small muted" }, `${kb(s.bytes)}. Nothing was sent.`)),
    h("ol", { class: "muted", style: "margin:0;padding-left:20px;display:flex;flex-direction:column;gap:6px" },
      s.public
        ? h("li", null, "Open the report form on GitHub, filled in with the versions and what was removed. Sign in with your GitHub account.")
        : h("li", null, "Open the report form on GitHub, filled in with the versions and what was removed. Sign in with the GitHub account invited to the tester repository."),
      h("li", null, "Write what happened."),
      h("li", null, "Show the file and drag it into the form's \"Report file\" box, then submit.")),
    h("div", { class: "card pad", style: "gap:6px" },
      h("h3", null, "What the form gets"),
      h("span", { class: "small muted" }, "Exactly this goes into the web address the browser opens. You can change any of it on GitHub before you submit."),
      h("pre", { class: "cmd", style: "max-height:260px;overflow:auto" }, `Title: ${s.issue_title}\n\n${s.issue_text}`)),
    s.public
      ? h("span", { class: "small muted" }, "Issues there are public: anyone can read the report and the file you attach.")
      : h("span", { class: "small muted" }, "Reports go to a private repository only the Pyrovision team and invited testers can see."),
  ];
}

function reportModal(m: ReportModal): HTMLElement {
  const body = m.step === "collecting" || !m.preview
    ? [h("div", { class: "empty" }, "Collecting Pyrovision Host's logs and settings…")]
    : m.step === "saved" && m.saved ? reportSaved(m.saved) : reportReview(m, m.preview);
  const foot = m.step === "saved"
    ? [
        h("button", { class: "pv-btn", onclick: closeModal }, "Close"),
        h("button", { class: "pv-btn", onclick: () => void act(() => api.reportShowFile()) }, "Show the file"),
        h("button", { class: "pv-btn primary", onclick: () => void act(() => api.reportOpenForm(), "Opened in your browser") }, "Open form"),
      ]
    : [
        h("button", { class: "pv-btn", onclick: closeModal }, "Cancel"),
        h("button", { class: "pv-btn primary", disabled: m.step !== "review" || m.working || !sameSet(m.remove, m.previewed), onclick: () => void reportSave(m) }, "Save the report"),
      ];
  return h("div", { class: "modal", role: "dialog", "aria-modal": "true", "aria-label": "Send a report" },
    h("div", { class: "modal-head" }, h("h2", null, "Send a report"), h("button", { class: "pv-icon", "aria-label": "Close", onclick: closeModal }, icon(ICONS.close, 18))),
    h("div", { class: "modal-body" }, body),
    h("div", { class: "modal-foot", style: "flex-wrap:wrap" }, foot));
}


// ------------------------------------------------------------ Apps

type PickerTab = "installed" | "steam" | "custom";
/** The open dialog: the picker, or the editor for a new (`id` "") or saved app. */
interface LogModal { kind: "log"; text: string | null; problem: string | null }
interface EditorModal {
  kind: "editor"; draft: AppEntry; iconPath: string | null; iconData: string | null; test: AppTest | "running" | null;
  /** Why the last save failed, and the field it is about (null: no single one). */
  error: string | null; invalid: "name" | "command" | null;
  /** Advanced is open. */
  advanced: boolean;
  /** Its save is running. */
  saving: boolean;
}

let modal:
  | LogModal
  | { kind: "licence" }
  | { kind: "picker"; tab: PickerTab; query: string }
  | EditorModal
  | ReportModal
  | RemoveModal
  | null = null;
let pickerInstalled: PickerApp[] | null = null;
let pickerSteam: SteamLibrary | null = null;
const appIcons = new Map<string, string | null>();
const pickerIcons = new Map<string, string | null>();

const appStateWord: Record<AppState, string> = { running: "Running", starting: "Starting", stopped: "Not running" };
const appStateClass: Record<AppState, string> = { running: "ok", starting: "warn", stopped: "unknown" };

function newEntry(p?: PickerApp): AppEntry {
  return {
    id: "", name: p?.name ?? "", command: p?.command ?? "", working_dir: null, env: {}, icon: null,
    window: { class: p?.window_class ?? null, title: p?.window_title ?? null },
    start_timeout_s: p?.start_timeout_s ?? 30, if_running: "reuse", on_end: "leave", hidden: false,
  };
}

function iconBox(src: string | null | undefined, name: string, big = false): HTMLElement {
  return h("div", { class: "app-icon" + (big ? " big" : ""), "aria-hidden": "true" },
    src ? h("img", { src, alt: "" }) : h("span", null, (name.trim()[0] ?? "?").toUpperCase()));
}

/** Load the stored icons of the listed apps (once per change of icon file). */
async function loadAppIcons(apps: AppDetail[]) {
  let changed = false;
  await Promise.all(apps.map(async (a) => {
    const key = a.id + "|" + (a.entry.icon ?? "");
    if (appIcons.has(key)) return;
    appIcons.set(key, a.entry.icon ? await api.appIcon(a.id).catch(() => null) : null);
    changed = true;
  }));
  if (changed && page === "apps") render();
  if (changed && modal?.kind === "editor" && modal.draft.id) renderModal();
}
const iconOf = (a: AppDetail) => appIcons.get(a.id + "|" + (a.entry.icon ?? "")) ?? null;

function launchCard(): HTMLElement | null {
  const l = ui!.status.launch;
  if (!l || l.state === "ready") return null;
  const failed = l.state === "failed";
  // It may have been deleted since
  const editable = failed && ui!.sources.apps.some((a) => a.id === l.app_id);
  return h("div", { class: "card pad" + (failed ? " alert" : ""), "data-key": "launch" },
    h("div", { class: "row", style: "align-items:flex-start" },
      h("div", { style: "display:flex;flex-direction:column;gap:4px;flex:1 1 320px;min-width:0" },
        // Only the title is said: the seconds below it change all the time
        h("h3", { role: "status" }, failed ? `${l.name} didn't start` : `Starting ${l.name}…`),
        h("span", { class: "muted" }, failed ? (l.window_message ?? l.message ?? "Pyrovision Host couldn't start it.") :
          `Waiting for its window (${l.elapsed_s} s). It moves to the TV or phone as soon as it opens.`)),
      h("span", { class: `state ${failed ? "fail" : "warn"}` }, failed ? "Didn't start" : "Starting"),
      editable ? h("button", { class: "pv-btn small", onclick: () => editLaunched(l.app_id) }, "Edit app") : null));
}

function appTile(a: AppDetail, i: number, all: AppDetail[]): HTMLElement {
  const move = (d: number) => {
    const ids = all.map((x) => x.id);
    const j = i + d;
    if (j < 0 || j >= ids.length) return;
    [ids[i], ids[j]] = [ids[j], ids[i]];
    void act(() => api.reorderApps(ids));
  };
  const rule = [a.entry.window.class && `class ${a.entry.window.class}`, a.entry.window.title && `title ${a.entry.window.title}`].filter(Boolean).join(" · ");
  return h("div", { class: "pv-tile static app-tile", "data-key": a.id, "data-hidden": String(a.entry.hidden), "data-selected": String(a.state === "running" && ui!.status.source?.id === a.program) },
    h("div", { class: "app-head" },
      iconBox(iconOf(a), a.name, true),
      h("div", { class: "tile-text" },
        h("span", { class: "tile-name", title: a.name }, a.name),
        h("span", { class: `state ${appStateClass[a.state]}`, style: "align-self:flex-start" }, appStateWord[a.state])),
      h("button", { class: "pv-icon", "data-act": "edit", "aria-label": `Edit ${a.name}`, title: "Edit", onclick: () => openEditor(a.entry) }, icon(ICONS.pencil, 18))),
    h("code", { class: "app-cmd", title: a.entry.command }, a.entry.command),
    rule ? h("span", { class: "tile-meta" }, `Window: ${rule}`) : null,
    h("div", { class: "app-actions" },
      h("label", { class: "check" },
        h("input", { type: "checkbox", checked: !a.entry.hidden, onchange: (e: Event) => act(() => api.updateApp({ ...a.entry, hidden: !(e.target as HTMLInputElement).checked })) }),
        "Show on TV"),
      h("span", { class: "grow-space" }),
      h("button", { class: "pv-icon", "data-act": "left", "aria-label": `Move ${a.name} left`, title: "Move left", disabled: i === 0, onclick: () => move(-1) }, icon(ICONS.left, 18)),
      h("button", { class: "pv-icon", "data-act": "right", "aria-label": `Move ${a.name} right`, title: "Move right", disabled: i === all.length - 1, onclick: () => move(1) }, icon(ICONS.right, 18)),
      h("button", { class: "pv-icon danger", "data-act": "delete", "aria-label": `Delete ${a.name}`, title: "Delete", onclick: () => void deleteApp(a) }, icon(ICONS.trash, 18))));
}

/** Apps › Delete. */
async function deleteApp(a: AppDetail) {
  if (await confirmed(`Delete ${a.name}?`, "Devices won't list it any more. The program itself stays installed.", "Delete", { danger: true })) {
    void act(() => api.deleteApp(a.id), `${a.name} deleted`);
  }
}

function appsPage(): (HTMLElement | null)[] {
  const apps = ui!.sources.apps;
  void loadAppIcons(apps);
  return [
    header("Apps", "Programs the TV can start. Pick one on the TV and Pyrovision Host opens and streams it.",
      h("button", { class: "pv-btn primary", onclick: () => openPicker() }, "Add an app")),
    launchCard(),
    apps.length
      ? h("div", { class: "tiles apps" }, apps.map((a, i) => appTile(a, i, apps)))
      : h("div", { class: "empty" }, "No apps yet. Add any program, Steam Big Picture or a Steam game, then pick it on the TV."),
    h("span", { class: "small muted" }, "The TV only ever sees an app's name, state and icon. Commands stay on this PC."),
  ];
}

// ---- Picker

function openPicker(tab: PickerTab = "installed") {
  modal = { kind: "picker", tab, query: "" };
  renderModal();
  if (!pickerInstalled) void api.pickerInstalled().then((l) => { pickerInstalled = l; renderModalBody(); }).catch((e) => toast(errorText(e), true));
  if (!pickerSteam) void api.pickerSteam().then((l) => { pickerSteam = l; renderModalBody(); }).catch((e) => toast(errorText(e), true));
}

function pickerIcon(path: string | null): string | null {
  if (!path) return null;
  if (!pickerIcons.has(path)) {
    pickerIcons.set(path, null);
    void api.pickerIcon(path).then((u) => {
      pickerIcons.set(path, u);
      if (!u) return;
      if (modal?.kind === "picker") renderModalBody();
      else if (modal?.kind === "editor" && modal.iconPath === path) renderModal();
    });
  }
  return pickerIcons.get(path) ?? null;
}

function pickerItem(p: PickerApp, sub?: string, mono = sub === undefined): HTMLElement {
  return h("button", { class: "picker-item", onclick: () => openEditor(newEntry(p), p.icon) },
    iconBox(pickerIcon(p.icon), p.name),
    h("span", { class: "grow" },
      h("span", { class: "picker-name" }, p.name, p.terminal ? h("span", { class: "state unknown", style: "margin-left:8px" }, "Terminal") : null),
      h("span", { class: "small muted" + (mono ? " mono" : "") }, sub ?? p.command)));
}

function pickerBody(m: { tab: PickerTab; query: string }): (HTMLElement | null)[] {
  const q = m.query.trim().toLowerCase();
  const match = (p: PickerApp) => !q || p.name.toLowerCase().includes(q) || p.command.toLowerCase().includes(q);
  if (m.tab === "custom") {
    return [h("div", { class: "empty" }, "Any program: type its command next. It runs as you, without a shell (write sh -c '…' if you need one).",
      h("div", { style: "margin-top:12px" }, h("button", { class: "pv-btn primary", onclick: () => openEditor(newEntry()) }, "Enter a command")))];
  }
  if (m.tab === "steam") {
    const lib = pickerSteam;
    if (!lib) return [h("div", { class: "empty" }, "Reading the Steam library…")];
    if (!lib.found) return [h("div", { class: "empty" }, "Steam isn't installed here (looked in ~/.local/share/Steam, ~/.steam and Flatpak Steam). Use Custom for other launchers.")];
    const games = lib.games.filter(match);
    return [
      lib.big_picture && match(lib.big_picture) ? h("div", { class: "picker-group" }, h("span", { class: "overline" }, "Steam"), pickerItem(lib.big_picture, "Steam's TV mode: the controller-friendly library")) : null,
      h("div", { class: "picker-group" }, h("span", { class: "overline" }, `Games${lib.flatpak ? " (Flatpak Steam)" : ""}`),
        games.length ? games.map((g) => pickerItem(g, `Steam game · window steam_app_${g.key.split(":")[1]}`, true)) : h("div", { class: "small muted", style: "padding:8px 4px" }, q ? "No game matches." : "No installed games found.")),
    ];
  }
  const list = pickerInstalled;
  if (!list) return [h("div", { class: "empty" }, "Reading the installed apps…")];
  const shown = list.filter(match);
  return [shown.length ? h("div", { class: "picker-group" }, shown.map((p) => pickerItem(p))) : h("div", { class: "empty" }, "No installed app matches.")];
}

function pickerModal(m: { kind: "picker"; tab: PickerTab; query: string }): HTMLElement {
  const tab = (id: PickerTab, label: string) => h("button", {
    class: "pv-tab", role: "tab", "aria-selected": String(m.tab === id),
    onclick: () => { m.tab = id; renderModal(); },
  }, label);
  const search = h("input", {
    class: "pv-field", type: "search", placeholder: "Search", value: m.query, "aria-label": "Search apps", "data-autofocus": "true",
    oninput: (e: Event) => { m.query = (e.target as HTMLInputElement).value; renderModalBody(); },
  });
  return h("div", { class: "modal", role: "dialog", "aria-modal": "true", "aria-label": "Add an app" },
    h("div", { class: "modal-head" }, h("h2", null, "Add an app"), h("button", { class: "pv-icon", "aria-label": "Close", onclick: closeModal }, icon(ICONS.close, 18))),
    h("div", { class: "tabs", role: "tablist" }, tab("installed", "Installed"), tab("steam", "Steam"), tab("custom", "Custom")),
    m.tab !== "custom" ? search : null,
    h("div", { class: "modal-body", id: "modal-body" }, pickerBody(m)));
}

function renderModalBody() {
  const body = document.getElementById("modal-body");
  if (body && modal?.kind === "picker") body.replaceChildren(...pickerBody(modal).filter((x): x is HTMLElement => !!x));
}

// ---- Editor

function openEditor(e: AppEntry, iconPath: string | null = null) {
  modal = {
    kind: "editor", draft: structuredClone(e), iconPath, iconData: null, test: null,
    error: null, invalid: null, advanced: !!(e.window.class || e.window.title), saving: false,
  };
  renderModal();
}

function closeModal() {
  // Removing: it finishes first. Removed: only Quit is left (the items go again once the
  // window closed)
  if (modal?.kind === "remove" && (modal.working || modal.done)) return;
  // The report's collected draft is dropped; a saved file stays
  if (modal?.kind === "report" && modal.preview) void api.reportClose(modal.preview.draft_id).catch(() => {});
  modal = null;
  renderModal();
}

/** What had focus when the dialog opened. */
let modalOpener: Element | null = null;

/** The dialog lives outside <main>, so background refreshes never rebuild it under the user. */
function renderModal() {
  const root = document.getElementById("modal-root")!;
  if (!root.hasChildNodes()) modalOpener = document.activeElement;
  const layer = modalLayer();
  root.replaceChildren(...(layer ? [layer] : []));
  document.body.classList.toggle("modal-open", !!layer);
  const f = root.querySelector<HTMLElement>("[data-autofocus]");
  if (f) f.focus();
  if (!layer) focusBack(modalOpener);
}

async function saveEditor() {
  if (modal?.kind !== "editor" || modal.saving) return;
  const m = modal;
  const d = { ...m.draft, name: m.draft.name.trim(), command: m.draft.command.trim() };
  d.window = { class: d.window.class?.trim() || null, title: d.window.title?.trim() || null };
  m.error = m.invalid = null;
  m.saving = true;
  try {
    busy = true;
    const saved = d.id ? await api.updateApp(d) : await api.addApp(d);
    // If its icon fails now, the next Save must not add the app again
    m.draft.id = saved.id;
    if (m.iconData) await api.setAppIcon(saved.id, m.iconData);
    else if (m.iconPath && !d.id) await api.setAppIconFile(saved.id, m.iconPath);
    toast(d.id ? `${saved.name} saved` : `${saved.name} added to the TV's Apps`);
    // Closed or set aside meanwhile: another dialog may be open
    if (modal === m) {
      modal = null;
      renderModal();
    } else if (parkedEditor === m) {
      parkedEditor = null;
    }
  } catch (e) {
    m.error = errorText(e);
    m.invalid = !d.name ? "name" : !d.command ? "command" : null;
    // Before the dialog is drawn: saving turns its Save off
    m.saving = false;
    if (modal === m) {
      renderModal();
      document.getElementById("editor-error")?.scrollIntoView({ block: "nearest" });
    } else {
      toast(m.error, true);
    }
  } finally {
    busy = false;
    await refresh();
  }
}

async function runTest() {
  if (modal?.kind !== "editor" || !modal.draft.id) return;
  const m = modal;
  m.test = "running";
  renderModal();
  try {
    m.test = await api.testApp(m.draft.id);
  } catch (e) {
    m.test = null;
    toast(errorText(e), true);
  }
  if (modal === m) renderModal();
}

function editorModal(m: EditorModal): HTMLElement {
  const d = m.draft;
  const saved = ui!.sources.apps.find((a) => a.id === d.id);
  const iconSrc = m.iconData ?? (m.iconPath ? pickerIcon(m.iconPath) : saved ? iconOf(saved) : null);
  const error = m.error ? h("span", { class: "small", id: "editor-error", role: "alert", style: "color:var(--red)" }, m.error) : null;
  const text = (label: string, value: string, set: (v: string) => void, hint?: string, attrs: Record<string, unknown> = {}, id?: EditorModal["invalid"]) => {
    const bad = !!id && m.invalid === id;
    return h("label", { class: "field" }, label,
      h("input", {
        class: "pv-field", value, oninput: (e: Event) => set((e.target as HTMLInputElement).value), ...attrs,
        ...(bad ? { "aria-invalid": "true", "aria-describedby": "editor-error", "data-autofocus": "true" } : {}),
      }),
      hint ? h("span", { class: "small muted" }, hint) : null,
      bad ? error : null);
  };
  const fileInput = h("input", {
    type: "file", accept: "image/png,image/jpeg", style: "display:none",
    onchange: (e: Event) => {
      const f = (e.target as HTMLInputElement).files?.[0];
      if (!f) return;
      if (f.size > 1024 * 1024) { toast("The icon must be at most 1 MB", true); return; }
      const r = new FileReader();
      r.onload = () => { m.iconData = String(r.result); renderModal(); };
      r.readAsDataURL(f);
    },
  });
  const select = (label: string, value: string, opts: [string, string][], set: (v: string) => void, hint: string) => {
    const s = h("select", { class: "pv-select", onchange: (e: Event) => set((e.target as HTMLSelectElement).value) }, opts.map(([v, t]) => h("option", { value: v }, t)));
    s.value = value;
    return h("label", { class: "field" }, label, s, h("span", { class: "small muted" }, hint));
  };
  const t = m.test;
  const testResult = t === "running"
    ? h("div", { class: "test-result" }, h("span", { class: "state warn" }, "Testing"), h("span", { class: "muted" }, `Opening ${d.name} on this PC and waiting for its window…`))
    : t ? h("div", { class: "test-result" + (t.found ? "" : " alert") },
        h("span", { class: `state ${t.found ? "ok" : "fail"}` }, t.found ? "Found" : t.started === false ? "Didn't start" : "No window"),
        h("div", { style: "display:flex;flex-direction:column;gap:4px;min-width:0" },
          h("span", null, t.message),
          // Why it didn't start, as the OS said it, on its own line (never in the sentence)
          t.reason ? h("span", { class: "small muted mono", style: "word-break:break-word" }, t.reason) : null,
          t.found ? h("span", { class: "small muted mono" }, `class ${t.class} · title ${t.title} · ${(t.waited_ms / 1000).toFixed(1)} s`) : null))
      : null;
  return h("div", { class: "modal", role: "dialog", "aria-modal": "true", "aria-label": d.id ? `Edit ${d.name}` : "New app" },
    h("div", { class: "modal-head" }, h("h2", null, d.id ? `Edit ${d.name}` : "New app"), h("button", { class: "pv-icon", "aria-label": "Close", onclick: closeModal }, icon(ICONS.close, 18))),
    h("div", { class: "modal-body" },
      h("div", { class: "editor-top" },
        h("div", { class: "icon-pick" }, iconBox(iconSrc, d.name || "?", true),
          h("button", { class: "pv-btn small", onclick: () => fileInput.click() }, "Choose image…"), fileInput,
          h("span", { class: "small muted" }, "PNG or JPEG, 1 MB max")),
        h("div", { class: "editor-fields" },
          text("Name on the TV", d.name, (v) => (d.name = v), undefined, { maxlength: 60, "data-autofocus": error ? undefined : "true" }, "name"),
          text("Command", d.command, (v) => (d.command = v), "Runs as you, without a shell. Quote words with spaces.", { class: "pv-field mono", spellcheck: "false" }, "command"))),
      h("details", { class: "advanced", open: m.advanced, ontoggle: (e: Event) => { m.advanced = (e.currentTarget as HTMLDetailsElement).open; } },
        h("summary", null, "Advanced"),
        h("div", { class: "fields-grid" },
          text("Window class", d.window.class ?? "", (v) => (d.window.class = v), "Glob, any case: steam, steam_app_*. Blank: found by the program name, else its first new window.", { class: "pv-field mono", spellcheck: "false" }),
          text("Window title", d.window.title ?? "", (v) => (d.window.title = v), "Glob: *Big Picture*. Both must match when both are set.", { class: "pv-field mono", spellcheck: "false" }),
          text("Wait for the window (s)", String(d.start_timeout_s), (v) => (d.start_timeout_s = Number(v) || 0), "5 to 300 seconds.", { type: "number", min: 5, max: 300 }),
          select("If it is already running", d.if_running, [["reuse", "Stream its window"], ["launch", "Start another copy"]], (v) => (d.if_running = v as AppEntry["if_running"]), "Steam and most apps: stream the window that's there."),
          select("When the stream ends", d.on_end, [["leave", "Leave it running"], ["close_window", "Close its window"]], (v) => (d.on_end = v as AppEntry["on_end"]), "Closing asks the app to quit. Nothing is killed."),
          h("label", { class: "check", style: "align-self:end;padding-bottom:10px" },
            h("input", { type: "checkbox", checked: d.hidden, onchange: (e: Event) => (d.hidden = (e.target as HTMLInputElement).checked) }), "Hide from the TV"))),
      d.id ? h("div", { class: "test-box" },
        h("div", { class: "row", style: "align-items:flex-start" },
          h("div", { style: "display:flex;flex-direction:column;gap:4px;flex:1 1 300px;min-width:0" },
            h("h3", null, "Test"),
            h("span", { class: "small muted" }, "Starts the saved app on this PC and shows the window Pyrovision Host would stream, without sending it to the TV. Save changes first.")),
          h("button", { class: "pv-btn", disabled: t === "running", onclick: () => void runTest() }, "Run test")),
        testResult) : null,
      m.invalid ? null : error),
    h("div", { class: "modal-foot" },
      h("button", { class: "pv-btn", onclick: closeModal }, "Cancel"),
      h("button", { class: "pv-btn primary", disabled: m.saving, "data-autofocus": error && !m.invalid ? "true" : undefined, onclick: () => void saveEditor() }, d.id ? "Save" : "Add app")));
}

function modalLayer(): HTMLElement | null {
  if (!modal) return null;
  return h("div", { class: "modal-backdrop", onclick: (e: MouseEvent) => { if (e.target === e.currentTarget) closeModal(); } },
    modal.kind === "picker" ? pickerModal(modal) : modal.kind === "report" ? reportModal(modal)
    : modal.kind === "log" ? logModal(modal) : modal.kind === "licence" ? licenceModal() : modal.kind === "remove" ? removeModal(modal) : editorModal(modal));
}

document.addEventListener("keydown", (e) => {
  // A dialog over it takes its own Esc first
  if (e.key === "Escape" && modal && !dialogOpen()) closeModal();
});

// ------------------------------------------------------------ render

// Don't change the page between a press and its release: a row that comes or goes moves the
// button from under the pointer, and the click is lost. Rendering waits for the release.
let pointerDown = false;
let renderAfterPointer = false;
let pointerTimer = 0;
const pointerReleased = () => {
  clearTimeout(pointerTimer);
  pointerDown = false;
  if (renderAfterPointer) { renderAfterPointer = false; setTimeout(render, 0); }
};
const pressed = () => {
  pointerDown = true;
  // A press whose release never reaches the page (context menu, drag, focus change)
  // must not hold rendering for good
  clearTimeout(pointerTimer);
  pointerTimer = window.setTimeout(pointerReleased, 2000);
};
document.addEventListener("pointerdown", pressed, true);
// Space clicks a button when it's released, as a pointer does
document.addEventListener("keydown", (e) => { if (e.key === " " && e.target instanceof HTMLButtonElement) pressed(); }, true);
document.addEventListener("keyup", (e) => { if (e.key === " ") pointerReleased(); }, true);
for (const t of ["pointerup", "pointercancel", "lostpointercapture", "dragend", "contextmenu"]) {
  document.addEventListener(t, pointerReleased, true);
}
window.addEventListener("blur", pointerReleased);

// Holding Enter clicks a button again and again. The button outlives the refresh its action
// causes, so only the first press counts.
// A second Enter just after the one that closed a rename would open it again.
const SECOND_ENTER_MS = 600;
document.addEventListener("keydown", (e) => {
  if (e.key !== "Enter" || !(e.target instanceof HTMLButtonElement)) return;
  if (e.repeat || (e.target === renameClosed?.button && performance.now() - renameClosed.at < SECOND_ENTER_MS)) e.preventDefault();
}, true);

/** The focused control a change turned off: the browser drops its focus, so it gets it back. */
let turnedOff: Element | null = null;

/** Focus for `lost`, which had it, or for the page's title when it is gone. Nothing when the
 *  user has moved on; later when it is turned off. */
function focusBack(lost: Element | null, row?: Element | null) {
  turnedOff = lost?.isConnected && lost.matches(":disabled") ? lost : null;
  if (turnedOff || dialogOpen() || modal || document.activeElement !== document.body) return;
  const to = lost instanceof HTMLElement && lost !== document.body && lost.isConnected ? lost
    : row instanceof HTMLElement && row.isConnected ? row : app.querySelector<HTMLElement>("#app main h1");
  to?.focus({ preventScroll: true });
}

/** Run a change to the page. When what had focus is gone after it, its row gets it if that takes
 *  focus, else the page's title. */
function keepFocus(change: () => void) {
  const had = app.contains(document.activeElement) ? document.activeElement : null;
  const row = had?.closest('[role="group"][tabindex]');
  change();
  const lost = had ?? turnedOff;
  if (lost) focusBack(lost, row);
}

/** An answer that never comes is no error: offer Try again all the same. */
function awaitStart(): void {
  clearTimeout(startTimer);
  startOverdue = false;
  startTimer = window.setTimeout(() => {
    if (ui) return;
    startOverdue = startFailed = true;
    render();
  }, START_WAIT_MS);
}

/** The window until the first state is here. */
function startPart(): HTMLElement {
  const again = () => { startError = null; awaitStart(); render(); void refresh(); };
  return h("div", { class: "empty" },
    startError === null ? "Starting…" : h("span", { role: "alert" }, startError), " ",
    // Turned off rather than taken away, so the keyboard's focus comes back to it (focusBack)
    startFailed ? h("button", { class: "pv-btn small", disabled: startError === null && !startOverdue, onclick: again }, "Try again") : null);
}

function render() {
  if (pointerDown) { renderAfterPointer = true; return; }
  const pages: Record<Page, () => (HTMLElement | null)[]> = {
    sources: sourcesPage, apps: appsPage, profiles: profilesPage, tvs: tvsPage, health: healthPage, settings: settingsPage,
  };
  const to = refocus?.from === document.activeElement ? refocus?.to : null;
  refocus = null;
  keepFocus(() => {
    const main = ui ? h("main", { "data-key": page }, ...pages[page]())
      : h("main", { "data-key": "starting" }, startPart());
    patchChildren(app, ui ? [nav(), main] : [main]);
    const field = to ? app.querySelector<HTMLElement>(to) : null;
    focusAfterRender(field);
    if (field instanceof HTMLInputElement) field.select();
  });
}

/**
 * Keep the thumbnails on Sources fresh, gently: captures load the compositor, and they made a
 * game stutter. Only while this window has the focus, so nothing is captured during a game on
 * the other monitor. One at a time: missing ones straight away, one after the other; the stream's
 * own tile first after a switch; then one refresh every 10 s, the stalest in turn.
 */
const THUMB_CHECK_MS = 2000;
const THUMB_EVERY_MS = 10000;
let thumbsRunning = false;
let thumbLast = -THUMB_EVERY_MS;
let thumbCurrentStale = false;
let thumbNeedsRender = false;
const thumbTried = new Map<string, number>();
async function refreshThumbs() {
  if (!ui || page !== "sources" || document.hidden || !document.hasFocus() || thumbsRunning) return;
  const keys: [string, "display" | "program" | "current", string][] = [
    ["current", "current", ""],
    ...ui.sources.displays.map((d) => [d.id, "display", d.id] as [string, "display", string]),
    ...ui.sources.programs.map((p) => [p.id, "program", p.id] as [string, "program", string]),
  ];
  // A window's id can come back for a new window: forget what's gone
  const known = new Set(keys.map(([key]) => key));
  for (const key of [...thumbs.keys()]) if (!known.has(key)) thumbs.delete(key);
  for (const key of [...thumbTried.keys()]) if (!known.has(key)) thumbTried.delete(key);
  const now = performance.now();
  // A missing one that didn't come isn't asked for again for a while, so it can't hold up the rest
  const missing = keys.find(([key]) => !thumbs.has(key) && now - (thumbTried.get(key) ?? -THUMB_EVERY_MS) >= THUMB_EVERY_MS);
  // New tiles are drawn together, once the last missing one has come
  if (!missing && thumbNeedsRender) {
    thumbNeedsRender = false;
    render();
  }
  let pick = missing;
  if (!pick && thumbCurrentStale) {
    pick = keys[0];
    thumbCurrentStale = false;
  }
  if (!pick) {
    if (now - thumbLast < THUMB_EVERY_MS) return;
    pick = keys.reduce((a, b) => ((thumbTried.get(b[0]) ?? 0) < (thumbTried.get(a[0]) ?? 0) ? b : a));
    thumbLast = now;
  }
  thumbTried.set(pick[0], now);
  thumbsRunning = true;
  const [key, kind, id] = pick;
  try {
    const url = await api.thumbnail(kind, id);
    if (url) {
      const had = thumbs.has(key);
      thumbs.set(key, url);
      const img = app.querySelector<HTMLImageElement>(`img[data-thumb="${CSS.escape(key)}"]`);
      if (img) img.src = url;
      else if (!had) thumbNeedsRender = true;
    }
  } catch {
    /* no thumbnail for this one */
  } finally {
    thumbsRunning = false;
  }
  if (missing) void refreshThumbs();
}

api.onEvent((e) => {
  if (e.type === "source_changed") { toast("Stream refreshed"); thumbCurrentStale = true; }
  if (e.type === "launch" && e.launch?.state === "failed") toast(e.launch.window_message ?? e.launch.message ?? `${e.launch.name} didn't start`, true);
  // Already on that page and on screen: keep it (and any edit in progress); a TV asking to pair
  // again only flashes the window (review 2 H1)
  if (e.type === "open_page" && e.page && PAGES.includes(e.page as Page)) {
    void api.takePendingPage();
    if (e.page !== page || document.hidden) openPage(e.page as Page);
  }
  // The tray's Quit stopped short (Windows: a stream that didn't end), and why
  if (e.type === "notice" && e.message) { void api.takePendingNotice(); toast(e.message, true); }
  // A refused relayed PIN only flashes a window that is on screen: its card comes from the engine
  if (e.type === "pairing") void askMoonlight();
  if ((e.type === "status" || e.type === "sources") && document.hidden) { missedWhileHidden = true; return; }
  if (e.type === "status" && e.status && takeStatus(e.status)) return;
  queueRefresh();
});
/** The Apps editor set aside, with its draft, while another page is open (see `openPage`). */
let parkedEditor: EditorModal | null = null;

/** The editor of an app that didn't start, on Apps. An edit set aside there comes back instead. */
function editLaunched(appId: string): void {
  openPage("apps");
  const app = ui?.sources.apps.find((a) => a.id === appId);
  if (app && !modal) openEditor(app.entry);
}

/** The tray's "Version X is available" made this window: show Settings › Updates. */
function openPage(p: Page) {
  // A dialog belongs to the page it was opened on (VM 0021 #7: the pairing toast opened Devices
  // and the Apps editor stayed drawn over it). The editor is set aside with its draft and opens
  // again as it was back on Apps, so no edit is lost; any other dialog closes.
  if (p !== page && modal) {
    if (modal.kind === "editor") {
      parkedEditor = modal;
      modal = null;
      renderModal();
    } else {
      closeModal();
    }
  }
  if (p === "apps" && parkedEditor && !modal) {
    modal = parkedEditor;
    parkedEditor = null;
    renderModal();
  }
  page = p;
  editing = null;
  moonlightNote = null;
  if (rowError.size) {
    rowError.clear();
    redrawCodeDevices();
  }
  render();
  if (p === "settings") void refreshEngineInfo();
  if (p === "tvs") void askMoonlight();
}
// "Starting…", while the answers below are on their way
awaitStart();
render();
const pendingPage = await api.takePendingPage().catch(() => null);
if (pendingPage && PAGES.includes(pendingPage as Page)) page = pendingPage as Page;
// Said by the tray before this window existed (a Quit that stopped short)
const pendingNotice = await api.takePendingNotice().catch(() => null);
if (pendingNotice) toast(pendingNotice, true);
setInterval(() => void refreshThumbs(), THUMB_CHECK_MS);
setInterval(() => {
  if (page !== "tvs") return;
  void askMoonlight();
  if (document.hasFocus() && Date.now() - codeDevicesAskedAt >= CODE_DEVICES_POLL_MS) void askCodeDevices();
}, MOONLIGHT_POLL_MS);
// Someone comes back to the window after pressing Pair in Moonlight, on whichever page
window.addEventListener("focus", () => void askMoonlight());
window.addEventListener("blur", () => syncMoonlight());
// In case hasFocus or the focus event misreports (WebKitGTK, WebView2): a press here asks too,
// at most as often as the poll. A game has the keys, so it never pays for this
const moonlightTouched = () => { if (Date.now() - moonlightAskedAt >= MOONLIGHT_POLL_MS) void askMoonlight(true); };
document.addEventListener("pointerdown", moonlightTouched, true);
document.addEventListener("keydown", moonlightTouched, true);
await refresh();
void askMoonlight();
// Screenshots (mock only): ?modal=picker|steam|custom|editor|new opens a dialog
const startModal = new URLSearchParams(location.search).get("modal");
if (startModal === "picker" || startModal === "steam" || startModal === "custom") openPicker(startModal === "picker" ? "installed" : startModal);
else if (startModal === "editor") {
  const apps = (ui as UiState | null)?.sources.apps ?? [];
  if (apps.length) openEditor((apps[1] ?? apps[0]).entry);
  if (new URLSearchParams(location.search).get("test")) void runTest();
}
else if (startModal === "new") openEditor(newEntry());
else if (startModal === "remove") {
  await openRemove();
  // &step=confirm: Remove's question; &step=done: after it (with &remove=fail: an item stayed)
  const step = new URLSearchParams(location.search).get("step");
  const rm = modal as RemoveModal | null;
  if (rm?.kind === "remove" && step) void runRemove(rm);
  if (step === "done") setTimeout(() => document.querySelector<HTMLButtonElement>(".dl-btns .pv-btn.danger")?.click(), 300);
}
// Screenshots (mock only): ?dialog=unpair|delete|install|stop|approve|identity opens that dialog
const startDialog = new URLSearchParams(location.search).get("dialog");
const mockUi = ui as UiState | null;
if (startDialog === "unpair" && mockUi?.devices[0]) void unpairDevice(mockUi.devices[0]);
else if (startDialog === "delete" && mockUi?.sources.apps[0]) void deleteApp(mockUi.sources.apps[0]);
else if (startDialog === "install" && ui) {
  void installSet({ version: "0.2.1", newer: true, package: { path: "/home/jo/Downloads/pyrovision-0.2.1.pkg.tar.zst", package: "pyrovision", version: "0.2.1" } });
}
else if (startDialog === "stop") void stopEngineAsked();
else if (startDialog === "identity") void resetLinkIdentity();
else if (startDialog === "approve") void approveAtThePc(FIXES_WITH_APPROVAL.firewall, async () => {});
// Screenshots (mock only): ?page=settings&scan=<folder>[&install=1] shows Updates
const startScan = new URLSearchParams(location.search).get("scan");
if (startScan) {
  await scanUpdates(startScan);
  const first = (updateScan as UpdateScan | null)?.sets[0];
  if (first && new URLSearchParams(location.search).get("install")) {
    await act(() => api.startUpdate([first.package.path]));
  }
}
void refreshThumbs();
void runHealth();
