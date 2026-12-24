// The Host window on the mock backend (src/mock.ts) in a headless Chromium. Run through
// tools/dev/host-ui-check, which sets the browser, the scratch folder and TMPDIR.
import { after, afterEach } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "vite";
import { chromium } from "playwright-core";
import path from "node:path";
import { fileURLToPath } from "node:url";

const APP = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const { PV_HOST_UI_BROWSER: BROWSER, PV_HOST_UI_SCRATCH: SCRATCH } = process.env;
// 0: the system picks a free one, so runs side by side don't meet
const PORT = Number(process.env.PV_HOST_UI_PORT ?? 0);
if (!BROWSER || !SCRATCH) throw new Error("run through tools/dev/host-ui-check");

let server = null, browser = null, started = null, base = "";

async function start() {
  server = await createServer({
    root: APP,
    // vite.config.ts only pins port 1420 and the build, and loading it writes a bundled copy
    configFile: false,
    cacheDir: path.join(SCRATCH, "vite"),
    logLevel: "error",
    clearScreen: false,
    // Without this a missing file is answered with index.html and 200
    appType: "mpa",
    // Vite reloads the page when it finds a dependency to bundle, or when a file changes: a
    // reload in the middle of a test fails it. The dependencies are ES modules, so none needs it.
    optimizeDeps: { noDiscovery: true },
    // Vite's own way of printing the page's errors would hide where they come from
    server: { forwardConsole: false, host: "127.0.0.1", port: PORT, strictPort: true, hmr: false, ws: false, watch: null },
  });
  await server.listen();
  base = `http://127.0.0.1:${server.httpServer.address().port}`;
  browser = await chromium.launch({
    executablePath: BROWSER,
    env: { HOME: process.env.HOME, PATH: process.env.PATH, TMPDIR: process.env.TMPDIR, DBUS_SESSION_BUS_ADDRESS: "disabled:" },
  });
}

/** The pages the running test opened: { page, errors, expected }. */
let opened = [];

/** `query` opened in a fresh context: { page, errors }. `errors` collects page errors, console
 *  errors, failed requests and requests to anything but the test server. Any of them fails the
 *  test at its end, unless a pattern in `expected` matches it. */
export async function open(query, { width = 1280, height = 800, reducedMotion = "no-preference",
  init = null, ready = "main h1", expected = [] } = {}) {
  await (started ??= start());
  const context = await browser.newContext({ viewport: { width, height }, reducedMotion, locale: "en-CA", timezoneId: "UTC" });
  // By origin: other ports of this PC may be the owner's engine
  await context.route((url) => url.origin !== base, (r) => r.abort());
  const errors = [];
  context.on("request", (r) => { if (/^https?:/.test(r.url()) && new URL(r.url()).origin !== base) errors.push(`request to another host: ${r.url()}`); });
  context.on("requestfailed", (r) => errors.push(`request failed: ${r.url()} ${r.failure()?.errorText}`));
  // Vite's client complains that it has no websocket (off, see start)
  const vite = (m) => m.location().url === `${base}/@vite/client` && /websocket/i.test(m.text());
  context.on("console", (m) => { if (m.type() === "error" && !vite(m)) errors.push(`console: ${m.text()} ${m.location().url}`); });
  const page = await context.newPage();
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("websocket", (ws) => { if (!/^ws:\/\/127\.0\.0\.1:\d+\/\?token=/.test(ws.url())) errors.push(`websocket: ${ws.url()}`); });
  opened.push({ page, errors, expected });
  if (init) await page.addInitScript(init);
  await page.goto(`${base}/${query}`);
  await page.waitForSelector(ready);
  // Text measured before the font arrives has another width
  await page.evaluate(() => document.fonts.ready.then(() => {}));
  return { page, errors };
}

afterEach(async () => {
  const pages = opened;
  opened = [];
  for (const { page, errors, expected } of pages) {
    // What the page reported before this answer has arrived with it
    if (!page.isClosed()) await page.evaluate(() => {});
    assert.deepEqual(errors.filter((e) => !expected.some((x) => x.test(e))), [], page.url());
  }
});

export async function close() {
  await Promise.allSettled([browser?.close(), server?.close()]);
  browser = server = started = null;
}
// Also for a test file that forgets it: an open server keeps node running
after(close);

/** n renders through both product paths: a status event carrying the status (takeStatus,
 *  as the real Host sends one a second while streaming) and a sources event (queueRefresh). */
export async function refreshes(page, n) {
  for (let i = 0; i < n; i++) {
    // Counted, sent and waited for inside the page, so its own tick can't be taken for ours
    await page.evaluate(async () => {
      const m = window.pvMock;
      const asked = () => m.calls.filter((c) => c === "get_state").length;
      const wait = (ms) => new Promise((r) => setTimeout(r, ms));
      const before = asked();
      m.emit({ type: "status", status: structuredClone(m.state.status) });
      m.emit("sources");
      const late = performance.now() + 10000;
      while (asked() === before) {
        if (performance.now() > late) throw new Error("the sources event led to no refresh");
        await wait(10);
      }
      await wait(150); // the mock answers after 60 ms, then the page renders
    });
  }
}

/** Computed values of `props` on the first match of `selector`. */
export const styleOf = (page, selector, props) => page.evaluate(([s, p]) => {
  const cs = getComputedStyle(document.querySelector(s));
  return Object.fromEntries(p.map((k) => [k, cs.getPropertyValue(k)]));
}, [selector, props]);

/** The same for markup a page doesn't show: `html` goes into <main>, its [data-probe] is read. */
export const probe = (page, html, props) => page.evaluate(([h, p]) => {
  const box = document.createElement("div");
  box.innerHTML = h;
  document.querySelector("main").append(box);
  const cs = getComputedStyle(box.querySelector("[data-probe]"));
  const out = Object.fromEntries(p.map((k) => [k, cs.getPropertyValue(k)]));
  box.remove();
  return out;
}, [html, props]);
