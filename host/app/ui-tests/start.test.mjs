import { test, after } from "node:test";
import assert from "node:assert/strict";
import { open, close, styleOf } from "./harness.mjs";

after(close);

test("Sources has no Deals box and the latency card fills the right column", async () => {
  const edges = (page, side) => page.evaluate((side) =>
    [document.querySelector("section.grid-2 > .card"), document.querySelector(side)]
      .map((e) => e.getBoundingClientRect()).map((r) => [r.top, r.bottom]), side);
  const level = ([[t1, b1], [t2, b2]], what) =>
    assert.ok(Math.abs(t1 - t2) <= 1 && Math.abs(b1 - b2) <= 1, `${what}: ${[t1, b1, t2, b2]}`);
  for (const [width, height] of [[1280, 860], [720, 560]]) {
    for (const q of ["?page=sources", "?page=sources&state=idle"]) {
      const what = `${q} at ${width}`;
      const { page, errors } = await open(q, { width, height, ready: "main .lat-card" });
      assert.equal(await page.locator('main .deals, main [aria-label="Deals"]').count(), 0, what);
      level(await edges(page, "section.grid-2 .lat-card"), what);
      assert.equal((await styleOf(page, ".lat-total .n", ["font-size"]))["font-size"], "64px");
      assert.ok(await page.evaluate(() => {
        const card = document.querySelector(".lat-card"), edge = card.getBoundingClientRect().right;
        return [...card.querySelectorAll("*")].every((e) => e.getBoundingClientRect().right <= edge);
      }), `${what}: something passes the card's edge`);
      assert.deepEqual(errors, [], what);
    }
  }
  // several streams: the sessions card fills the column too
  for (const [width, height] of [[1920, 1080], [720, 560]]) {
    const { page, errors } = await open("?page=sources&state=two", { width, height, ready: "section.grid-2 .now-side > .card" });
    level(await edges(page, "section.grid-2 .now-side > .card"), `two streams at ${width}`);
    assert.deepEqual(errors, []);
  }
});

test("only a check that stops every device makes the PC not ready", async () => {
  // the mock's firewall misses the link port only: devices paired with a code still stream
  const { page } = await open("?page=health", { ready: "main .list-item.fail" });
  assert.equal(await page.textContent(".pc-card .pc-value"), "Ready for devices");
  assert.equal(await page.getAttribute(".pc-card .pc-line", "class"), "pc-line fair-text");
  assert.ok((await page.locator("main .list-item.fail").count()) > 0, "Health keeps red");
  const down = (await open("?page=health&state=no-encoder", { ready: "main .list-item.fail" })).page;
  assert.equal(await down.textContent(".pc-card .pc-value"), "Not ready");
  assert.equal(await down.textContent(".pc-card .pc-line"), "1 check needs attention");
  assert.equal(await down.getAttribute(".pc-card .pc-line", "class"), "pc-line poor-text");
});

/** The This PC card: value, line and the line's tone. */
const card = (page) => page.evaluate(() => {
  const line = document.querySelector(".pc-card .pc-line");
  return [document.querySelector(".pc-card .pc-value").textContent, line.textContent, line.className];
});
const shows = (page, value, line) => page.waitForFunction(([v, l]) =>
  document.querySelector(".pc-card .pc-value")?.textContent === v
    && document.querySelector(".pc-card .pc-line")?.textContent === l, [value, line], { timeout: 8000 });
const healthRuns = (page) => page.evaluate(() => window.pvMock.calls.filter((c) => c === "run_health").length);
const CHECKING = ["Not ready", "Checking…", "pc-line idle-text"];
const PASSING = ["Ready for devices", "All checks passing", "pc-line good-text"];

test("Start runs the checks again, so the card doesn't keep the stopped engine's", async () => {
  const { page, errors } = await open("?page=health&state=engine-down", { ready: "main .list-item.fail" });
  await page.waitForSelector('.pc-card .pv-btn:text-is("Start")');
  await page.waitForFunction(() => window.pvMock.state.health.some((c) => c.id === "engine" && c.blocks_all));
  const before = await healthRuns(page);
  await page.click('.pc-card .pv-btn:text-is("Start")');
  // the mock's firewall still misses the link port
  await shows(page, "Ready for devices", "1 check needs attention");
  assert.ok((await healthRuns(page)) > before);
  assert.equal(await page.locator("main .list-item.fail").count(), 1);
  assert.deepEqual(errors, []);
});

test("an engine started from elsewhere gets its checks again too", async () => {
  const { page } = await open("?page=health&state=engine-down", { ready: "main .list-item.fail" });
  await page.waitForSelector('.pc-card .pv-btn:text-is("Start")');
  await page.evaluate(() => {
    const { checks, state, emit } = window.pvMock;
    Object.assign(checks.find((c) => c.id === "engine"), { state: "ok", blocks_all: undefined, fix: null });
    state.engine.active = state.status.engine.running = true;
    emit("config");
  });
  await shows(page, "Ready for devices", "1 check needs attention");
});

test("Restart shows Checking until the encoder probe has a result", async () => {
  const { page, errors } = await open("?page=settings&state=idle", { ready: "main h1" });
  await shows(page, "Ready for devices", "All checks passing");
  await page.evaluate(() => window.pvMock.startProbe());
  await page.click('main .pv-btn:text-is("Restart")');
  await page.waitForFunction(() => document.querySelector(".pc-card .pc-line")?.textContent === "Checking…");
  await page.waitForFunction(() => window.pvMock.state.health.some((c) => c.pending));
  await page.waitForTimeout(300);
  assert.deepEqual(await card(page), CHECKING);
  await page.evaluate(() => window.pvMock.endProbe());
  await shows(page, "Ready for devices", "All checks passing");
  assert.deepEqual(await card(page), PASSING);
  assert.deepEqual(errors, []);
});

test("a pending probe keeps the card on Checking, however long it takes", async () => {
  const { page, errors } = await open("?page=health&state=idle", { ready: "main .list" });
  await shows(page, "Ready for devices", "All checks passing");
  await page.clock.install();
  await page.evaluate(() => window.pvMock.startProbe());
  const before = await healthRuns(page);
  await page.click('main .pv-btn:text-is("Check again")');
  await page.clock.runFor(1000);
  assert.deepEqual(await card(page), CHECKING);
  // The window still answers meanwhile
  await page.click('.pv-nav:has-text("Devices")');
  assert.equal(await page.textContent("main h1"), "Devices");
  await page.clock.runFor(62_000);
  assert.deepEqual(await card(page), CHECKING);
  assert.equal((await healthRuns(page)) - before, 6);
  await page.clock.runFor(600_000);
  assert.deepEqual(await card(page), CHECKING);
  assert.equal((await healthRuns(page)) - before, 26, "every 30 s");
  // Check again asks quickly again
  await page.evaluate(() => { document.querySelector(".pc-card-open").click(); });
  await page.clock.runFor(500);
  await page.click('main .pv-btn:text-is("Check again")');
  const again = await healthRuns(page);
  await page.clock.runFor(16_000);
  assert.equal((await healthRuns(page)) - again, 3);
  // The probe ends: the next run turns the card, and it is the last one
  await page.evaluate(() => window.pvMock.endProbe());
  await page.clock.runFor(31_000);
  assert.deepEqual(await card(page), PASSING);
  const done = await healthRuns(page);
  await page.clock.runFor(300_000);
  assert.equal(await healthRuns(page), done);
  assert.deepEqual(errors, []);
});

test("an engine that is starting shows Checking, not an unreachable service", async () => {
  const { page } = await open("?page=health&state=engine-down", { ready: "main .list-item.fail" });
  await page.waitForSelector('.pc-card .pv-btn:text-is("Start")');
  await page.clock.install();
  // Every line the card shows from the start on
  await page.evaluate(() => {
    window.lines = new Set();
    const line = () => window.lines.add(document.querySelector(".pc-card .pc-line").textContent);
    new MutationObserver(line).observe(document.body, { childList: true, subtree: true, characterData: true });
    window.pvMock.engineStarts();
  });
  await page.clock.runFor(10_000);
  assert.deepEqual(await card(page), CHECKING);
  await page.evaluate(() => window.pvMock.engineAnswers());
  await page.clock.runFor(1000);
  assert.deepEqual(await card(page), ["Ready for devices", "1 check needs attention", "pc-line fair-text"]);
  assert.ok(!(await page.evaluate(() => [...window.lines])).includes("Pyrovision service not reachable"));
  // systemd starts a crashed one again; once the Host gives up on it, the card is red
  const down = (state) => page.evaluate((state) => {
    Object.assign(window.pvMock.state.status.engine, { running: false, state });
    window.pvMock.emit("config");
  }, state);
  await down("restarting");
  await page.clock.runFor(1000);
  assert.deepEqual(await card(page), CHECKING);
  await down("unreachable");
  await page.clock.runFor(1000);
  assert.deepEqual(await card(page), ["Not ready", "Pyrovision service not reachable", "pc-line poor-text"]);
});

test("a crash loop doesn't run Health at every start", async () => {
  const { page } = await open("?page=health&state=idle", { ready: "main .list" });
  await shows(page, "Ready for devices", "All checks passing");
  await page.clock.install();
  const loop = async (cycles) => {
    const before = await healthRuns(page);
    for (let i = 0; i < cycles; i++) {
      await page.evaluate(() => {
        const { state, emit } = window.pvMock;
        state.engine.active = state.status.engine.running = false;
        emit("config");
      });
      await page.clock.runFor(2000);
      await page.evaluate(() => window.pvMock.engineStarts());
      await page.clock.runFor(1500);
      await page.evaluate(() => window.pvMock.engineAnswers());
      await page.clock.runFor(1500);
    }
    return (await healthRuns(page)) - before;
  };
  const first = await loop(18);
  assert.ok(first <= 9, `${first} runs in the first 90 s`);
  const later = await loop(60);
  assert.ok(later > 0 && later <= 11, `${later} runs in the next 5 min`);
  // It stays up: the card has its result within the longest wait
  await page.clock.runFor(31_000);
  assert.deepEqual(await card(page), PASSING);
});

test("a failed encoder probe is asked about again", async () => {
  const { page } = await open("?page=health&state=no-encoder", { ready: "main .list-item.fail" });
  await shows(page, "Not ready", "1 check needs attention");
  await page.clock.install();
  const before = await healthRuns(page);
  await page.click('main .pv-btn:text-is("Check again")');
  await page.clock.runFor(305_000);
  assert.deepEqual(await card(page), ["Not ready", "1 check needs attention", "pc-line poor-text"]);
  assert.equal((await healthRuns(page)) - before, 14);
  // The engine's next stream found one
  await page.evaluate(() => window.pvMock.endProbe());
  await page.clock.runFor(31_000);
  assert.equal((await card(page))[0], "Ready for devices");
});

test("a hidden window doesn't ask, and goes on when it is shown", async () => {
  const { page } = await open("?page=health&state=idle", { ready: "main .list" });
  await shows(page, "Ready for devices", "All checks passing");
  await page.clock.install();
  const hidden = (on) => page.evaluate((on) => {
    Object.defineProperty(document, "hidden", { configurable: true, get: () => on });
    document.dispatchEvent(new Event("visibilitychange"));
  }, on);
  await page.evaluate(() => window.pvMock.startProbe());
  await page.click('main .pv-btn:text-is("Check again")');
  await page.clock.runFor(1000);
  await hidden(true);
  const before = await healthRuns(page);
  await page.clock.runFor(120_000);
  assert.equal(await healthRuns(page), before);
  await page.evaluate(() => window.pvMock.endProbe());
  await hidden(false);
  await page.clock.runFor(5000);
  assert.deepEqual(await card(page), PASSING);
});

const NO_ANSWER = "Pyrovision Host's service isn't answering.";
const failFirst = () => { window.pvMockFail = { get_state: "Pyrovision Host's service isn't answering." }; };
/** Every toast since the page loaded: the next one replaces its text. */
const keepToasts = () => {
  window.toasts = [];
  new MutationObserver(() => {
    const t = document.getElementById("toast")?.textContent;
    if (t && window.toasts.at(-1) !== t) window.toasts.push(t);
  }).observe(document, { subtree: true, childList: true, characterData: true });
};
/** Before the page's own scripts: every call takes `ms`. */
const slowMock = (ms) => `Object.defineProperty(window, "pvMock", { configurable: true, set(m) {
  m.delay = ${ms};
  Object.defineProperty(window, "pvMock", { value: m });
} });`;
const RETRY = "main .empty .pv-btn";
const onSources = (page) => page.waitForFunction(() => document.querySelector("main h1")?.textContent === "Sources");
const startText = async (page) => (await page.locator("main .empty").innerText()).trim();

test("a failed first state shows its reason and Try again", async () => {
  // idle: no status tick, whose refresh would clear the error before the asserts
  const { page, errors } = await open("?page=sources&state=idle", { ready: RETRY, init: `(${failFirst})(); (${keepToasts})();` });
  assert.equal(await page.textContent('main .empty [role="alert"]'), NO_ANSWER);
  await page.waitForTimeout(400);
  assert.equal(await page.evaluate((t) => window.toasts.includes(t), NO_ANSWER), false, "said once, not in a toast too");
  await page.click(RETRY);
  await onSources(page);
  assert.equal(await page.locator('main [role="alert"]').count(), 0);
  assert.deepEqual(errors, []);
});

test("the window draws before the backend answers", async () => {
  const { page, errors } = await open("?page=sources", { init: () => {
    new MutationObserver((_, o) => {
      if (!document.querySelector("#app main")) return;
      window.firstMainCalls = [...(window.pvMock?.calls ?? [])];
      o.disconnect();
    }).observe(document, { subtree: true, childList: true });
  } });
  assert.equal(await page.evaluate(() => window.firstMainCalls.includes("get_state")), false);
  assert.deepEqual(errors, []);
});

test("a slow first answer shows Starting until it is there", async () => {
  const { page, errors } = await open("?page=sources&state=idle", { ready: "main .empty", init: slowMock(700) });
  assert.equal(await startText(page), "Starting…");
  await page.waitForFunction(() => window.pvMock.calls.includes("get_state"));
  await page.waitForTimeout(300);
  assert.equal(await startText(page), "Starting…");
  assert.equal(await page.locator(RETRY).count(), 0);
  await onSources(page);
  assert.deepEqual(errors, []);
});

test("a first answer that never comes leaves Starting, and the next event draws the page", async () => {
  const { page, errors } = await open("?page=sources&state=idle", { ready: "main .empty", init: slowMock(1e9) });
  await page.waitForTimeout(1500);
  assert.equal(await startText(page), "Starting…");
  await page.evaluate(() => { window.pvMock.delay = 60; window.pvMock.emit("sources"); });
  await onSources(page);
  assert.deepEqual(errors, []);
});

test("a first answer that never comes offers Try again after 10 s, and again after the next 10", async () => {
  const { page, errors } = await open("?page=sources&state=idle", { ready: "main .empty", init: slowMock(1e9) });
  await page.waitForTimeout(8000);
  assert.equal(await page.locator(RETRY).count(), 0);
  await page.waitForSelector(RETRY, { timeout: 4000 });
  assert.equal(await page.isDisabled(RETRY), false);
  assert.match(await startText(page), /^Starting…/);
  await page.focus(RETRY);
  await page.keyboard.press("Enter");
  assert.equal(await page.isDisabled(RETRY), true);
  await page.waitForSelector(`${RETRY}:enabled`, { timeout: 12_000 });
  assert.equal(await page.evaluate((s) => document.activeElement === document.querySelector(s), RETRY), true);
  await page.evaluate(() => { window.pvMock.delay = 60; });
  await page.keyboard.press("Enter");
  await onSources(page);
  await page.waitForTimeout(10_500);
  assert.equal(await page.textContent("main h1"), "Sources");
  assert.deepEqual(errors, []);
});

test("Try again keeps the keyboard's place through a second failure and the recovery", async () => {
  const { page, errors } = await open("?page=sources&state=idle", { ready: RETRY, init: failFirst });
  await page.evaluate(() => { window.pvMock.delay = 400; window.pvMock.failNext("get_state", "Still no answer."); });
  await page.focus(RETRY);
  await page.keyboard.press("Enter");
  assert.match(await startText(page), /^Starting…/);
  assert.equal(await page.isDisabled(RETRY), true);
  await page.waitForSelector('main .empty [role="alert"]');
  assert.equal(await page.textContent('main .empty [role="alert"]'), "Still no answer.");
  assert.equal(await page.evaluate((s) => document.activeElement === document.querySelector(s), RETRY), true);
  await page.keyboard.press("Enter");
  await onSources(page);
  assert.equal(await page.evaluate(() => document.activeElement === document.querySelector("main h1")), true);
  assert.deepEqual(errors, []);
});

test("an event after a failed start asks again: the same error is not said twice, an answer draws the page", async () => {
  const { page, errors } = await open("?page=sources&state=idle", { ready: RETRY, init: failFirst });
  const asked = () => page.evaluate(() => window.pvMock.calls.filter((c) => c === "get_state").length);
  await page.evaluate((why) => {
    window.changes = 0;
    new MutationObserver((l) => { window.changes += l.length; }).observe(document.querySelector("main"), { subtree: true, childList: true, characterData: true, attributes: true });
    window.pvMock.failNext("get_state", why);
    window.pvMock.emit("sources");
  }, NO_ANSWER);
  await page.waitForTimeout(500);
  assert.equal(await asked(), 2);
  assert.equal(await page.evaluate(() => window.changes), 0);
  await page.evaluate(() => window.pvMock.emit("sources"));
  await onSources(page);
  assert.deepEqual(errors, []);
});
