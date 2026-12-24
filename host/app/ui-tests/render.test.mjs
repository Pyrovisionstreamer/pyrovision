import { test, after } from "node:test";
import assert from "node:assert/strict";
import { open, close, refreshes } from "./harness.mjs";

after(close);

const PAGES = { sources: "main h1", apps: "main h1", profiles: "main h1", tvs: 'main [aria-label="Code"]', health: "main .list-item", settings: "main h1" };
const called = (page, cmd) => page.evaluate((c) => window.pvMock.calls.filter((x) => x === c).length, cmd);
const focusedIs = (page, selector) => page.evaluate((s) => document.activeElement === document.querySelector(s), selector);
/** The start-up health run has ended (it draws the page twice more), and the rows have been in
 *  place long enough for a click to count (src/press.ts). */
const settled = (page) => page.waitForTimeout(800);
const request = (id, device, name) => ({ request_id: id, device_id: device, device_name: name, code: "5150", expires_in: 280 });

test("focus and the focused node survive refreshes on every page", async () => {
  for (const [p, ready] of Object.entries(PAGES)) {
    const { page, errors } = await open(`?page=${p}`, { ready });
    await settled(page);
    const btn = await page.evaluateHandle(() => document.querySelector("main button:not([disabled])"));
    const navItem = await page.evaluateHandle(() => document.querySelector('nav .pv-nav[data-active="true"]'));
    await btn.focus();
    await refreshes(page, 5);
    assert.equal(await btn.evaluate((el) => el.isConnected && document.activeElement === el), true, p);
    assert.equal(await navItem.evaluate((el) => el.isConnected), true, p);
    assert.deepEqual(errors, [], p);
  }
});

test("every control keeps its focus through a refresh", async () => {
  for (const q of ["?page=sources", "?page=sources&state=two", "?page=apps", "?page=profiles", "?page=tvs", "?page=health", "?page=settings&platform=linux&scan=~/Downloads"]) {
    const { page, errors } = await open(q);
    await settled(page);
    const lost = await page.evaluate(async () => {
      const m = window.pvMock, out = [];
      document.querySelectorAll("#app details").forEach((d) => { d.open = true; });
      for (const el of document.querySelectorAll("#app :is(button, input, select, summary, pre[tabindex])")) {
        if (el.disabled) continue;
        el.focus();
        // takeStatus renders at once while the stream is the same; else a queued refresh does
        m.emit({ type: "status", status: structuredClone(m.state.status) });
        if (!m.state.status.streaming || document.activeElement !== el) await new Promise((r) => setTimeout(r, 250));
        if (document.activeElement !== el) out.push(el.outerHTML.slice(0, 120));
      }
      return out;
    });
    assert.deepEqual(lost, [], q);
    assert.deepEqual(errors, [], q);
  }
});

test("focus stays on a row's button through refreshes when rows before it come and go", async () => {
  const { page, errors } = await open("?page=tvs&state=idle");
  await page.waitForSelector('[data-key="code:c0de"]');
  await settled(page);
  const btn = await page.evaluateHandle(() => document.querySelector('[data-key="dev:phone-1"] .pv-btn.danger'));
  await btn.focus();
  const kept = () => btn.evaluate((el) => el.isConnected && document.activeElement === el);
  await page.evaluate(() => { window.tv = window.pvMock.state.devices.shift(); });
  await refreshes(page, 1);
  assert.equal(await page.locator('[data-key^="dev:"]').count(), 1);
  assert.equal(await kept(), true, "a row before it went");
  await page.evaluate(() => { window.pvMock.state.devices.unshift({ ...window.tv, device_id: "tv-3", device_name: "Den TV" }, window.tv); });
  await refreshes(page, 1);
  assert.deepEqual(await page.locator('[data-key^="dev:"] h3').allTextContents(), ["Den TV", "Basement Fire TV", "Android phone"]);
  assert.equal(await kept(), true, "rows before it came");
  await page.evaluate(() => { window.pvMock.state.devices.reverse(); });
  await refreshes(page, 1);
  assert.deepEqual(await page.locator('[data-key^="dev:"] h3').allTextContents(), ["Android phone", "Basement Fire TV", "Den TV"]);
  assert.equal(await kept(), true, "the rows changed places");
  assert.deepEqual(errors, []);
});

test("a moved app tile keeps the focus on its button", async () => {
  const { page, errors } = await open("?page=apps&state=healthy");
  await settled(page);
  const left = '[data-key="app:7f3a0003"] [data-act="left"]';
  await page.focus(left);
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelectorAll(".app-tile")[1].dataset.key === "app:7f3a0003");
  assert.equal(await focusedIs(page, left), true);
  assert.deepEqual(errors, []);
});

test("a held Space or Enter counts once across refreshes", async () => {
  const { page, errors } = await open("?page=profiles");
  await settled(page);
  await page.focus('main [data-key="profile:movie"] .pv-btn');
  await page.keyboard.down(" ");
  await refreshes(page, 2);
  assert.equal(await called(page, "apply_profile"), 0);
  await page.keyboard.up(" ");
  await refreshes(page, 1);
  assert.equal(await called(page, "apply_profile"), 1);
  await page.keyboard.down("Enter");
  await refreshes(page, 1);
  await page.keyboard.down("Enter"); // the key repeats
  await page.keyboard.down("Enter");
  await page.keyboard.up("Enter");
  await refreshes(page, 1);
  assert.equal(await called(page, "apply_profile"), 2);
  assert.deepEqual(errors, []);
});

test("a click counts once when refreshes come between press and release", async () => {
  // Over 2 s the held-back render is drawn under the press as well
  for (const hold of [0, 2300]) {
    const { page, errors } = await open("?page=profiles");
    await settled(page);
    await page.hover('main [data-key="profile:movie"] .pv-btn');
    await page.mouse.down();
    await refreshes(page, 2);
    await page.waitForTimeout(hold);
    await page.mouse.up();
    await refreshes(page, 2);
    assert.equal(await called(page, "apply_profile"), 1, `held ${hold} ms`);
    assert.deepEqual(errors, []);
  }
});

test("a press on a row that goes away never acts on the next row", async () => {
  for (const how of ["mouse", "keyboard"]) {
    const { page, errors } = await open("?page=tvs&state=idle");
    await page.evaluate((rs) => rs.forEach((r) => window.pvMock.addPending(r)), [request("r8", "tv-8", "Attic TV"), request("r9", "tv-9", "Kitchen TV")]);
    await page.waitForSelector('[data-key="pending:r9"]');
    await settled(page);
    const first = '[data-key="pending:r8"] .pv-btn.primary';
    if (how === "mouse") { await page.hover(first); await page.mouse.down(); }
    else { await page.focus(first); await page.keyboard.down(" "); }
    await page.evaluate(() => { window.pvMock.state.pending.shift(); });
    await refreshes(page, 1);
    if (how === "mouse") await page.waitForTimeout(2300); // past the held-back render's limit
    await page.waitForSelector('[data-key="pending:r8"]', { state: "detached" });
    if (how === "mouse") await page.mouse.up(); else await page.keyboard.up(" ");
    await refreshes(page, 1);
    assert.equal(await called(page, "approve_pairing"), 0, how);
    assert.equal(await page.locator(".dl-card").count(), 0, how);
    if (how === "keyboard") assert.equal(await focusedIs(page, "main h1"), true);
    // The row that is left approves its own device
    await settled(page);
    await page.click('[data-key="pending:r9"] .pv-btn.primary');
    await page.waitForTimeout(700);
    await page.click(".dl-btns .primary");
    await page.waitForSelector('[data-key="dev:tv-9"]');
    assert.equal(await page.evaluate(() => window.pvMock.state.devices.at(-1).device_name), "Kitchen TV");
    assert.deepEqual(errors, []);
  }
});

test("a row that stays acts with its new data, once", async () => {
  const { page, errors } = await open("?page=tvs&state=idle");
  await settled(page);
  await page.evaluate(() => { window.pvMock.state.devices[0].device_name = "Den TV"; });
  await refreshes(page, 4);
  await page.click('[data-key="dev:tv-1"] .pv-btn.danger');
  assert.equal(await page.textContent(".dl-title"), "Unpair Den TV?");
  await page.click(".dl-btns .pv-btn.danger");
  await page.waitForSelector('[data-key="dev:tv-1"]', { state: "detached" });
  assert.equal(await called(page, "unpair_device"), 1);
  assert.deepEqual(await page.evaluate(() => window.pvMock.state.devices.map((d) => d.device_id)), ["phone-1"]);
  assert.deepEqual(errors, []);
});

test("a button that takes another's place never takes its press after a refresh", async () => {
  // Stop goes and Start comes, right before Restart
  const { page, errors } = await open("?page=settings&state=idle");
  await settled(page);
  const restart = await page.evaluateHandle(() => [...document.querySelectorAll('[data-key="engine"] .pv-btn')].find((b) => b.textContent === "Restart"));
  await restart.focus();
  await page.keyboard.down(" ");
  await page.evaluate(() => { window.pvMock.state.engine.active = false; });
  await refreshes(page, 1);
  // A held Space puts the redraw off for 2 seconds at most, so it comes with the key still down
  await page.waitForFunction(() => {
    const labels = [...document.querySelectorAll('[data-key="engine"] .pv-btn')].map((b) => b.textContent);
    return labels.join() === "Start,Restart";
  }, null, { timeout: 6000 });
  assert.equal(await called(page, "restart_engine"), 0);
  await page.keyboard.up(" ");
  await page.waitForFunction(() => window.pvMock.calls.includes("restart_engine"));
  assert.equal(await called(page, "start_engine") + await called(page, "stop_engine"), 0);
  assert.deepEqual(errors, []);
});

test("a button a refresh turns off gets its focus back", async () => {
  const { page, errors } = await open("?page=health&state=idle", { ready: "main .list-item" });
  await settled(page);
  const again = '[data-key="run-health"]';
  await page.focus(again);
  await page.keyboard.press("Enter");
  await page.waitForFunction((s) => document.querySelector(s).disabled, again);
  await page.waitForFunction((s) => !document.querySelector(s).disabled, again);
  assert.equal(await focusedIs(page, again), true);
  // Moved on meanwhile: nothing pulls the focus back
  await page.keyboard.press("Enter");
  await page.waitForFunction((s) => document.querySelector(s).disabled, again);
  await page.focus('nav [data-key="nav:health"]');
  await page.waitForFunction((s) => !document.querySelector(s).disabled, again);
  assert.equal(await focusedIs(page, 'nav [data-key="nav:health"]'), true);
  assert.deepEqual(errors, []);
});

test("a request is drawn while someone types in Code", async () => {
  const { page, errors } = await open("?page=tvs&state=idle", { ready: 'main [aria-label="Code"]' });
  await page.click('main [aria-label="Code"]');
  await page.keyboard.type("12");
  await page.evaluate((r) => window.pvMock.addPending(r), request("r9", "tv-9", "Kitchen TV"));
  await page.waitForSelector('[data-key="pending:r9"]', { timeout: 3000 });
  assert.equal(await page.evaluate(() => document.activeElement.getAttribute("aria-label")), "Code");
  assert.equal(await page.evaluate(() => document.activeElement.value), "12");
  assert.deepEqual(errors, []);
});

test("a typed code and name are still there after a visit to another page", async () => {
  const { page, errors } = await open("?page=tvs&state=idle", { ready: 'main [aria-label="Code"]' });
  await page.fill('main [aria-label="Code"]', "12");
  await page.fill('main [aria-label="Name"]', "Den laptop");
  await page.click('nav [data-key="nav:health"]');
  await page.click('nav [data-key="nav:tvs"]');
  assert.equal(await page.inputValue('main [aria-label="Code"]'), "12");
  assert.equal(await page.inputValue('main [aria-label="Name"]'), "Den laptop");
  assert.equal(await page.locator("template").count(), 0);
  assert.deepEqual(errors, []);
});

test("Esc closes the unpair dialog after refreshes", async () => {
  const { page } = await open("?page=tvs&dialog=unpair", { ready: ".dl-card" });
  await refreshes(page, 3);
  await page.keyboard.press("Escape");
  assert.equal(await page.evaluate(() => document.getElementById("dialog-root").childElementCount), 0);
});

test("Cancel returns focus to Unpair after refreshes", async () => {
  const { page, errors } = await open("?page=tvs&state=idle");
  const unpair = '[data-key="dev:tv-1"] .pv-btn.danger';
  await settled(page);
  await page.click(unpair);
  await page.waitForSelector(".dl-card");
  await refreshes(page, 3);
  await page.click('.dl-btns [data-id="cancel"]');
  await refreshes(page, 3);
  assert.equal(await focusedIs(page, unpair), true);
  await page.click(unpair);
  await page.click(".dl-btns .pv-btn.danger");
  await page.waitForFunction(() => !document.querySelector('[data-key="dev:tv-1"]'));
  assert.equal(await page.evaluate(() => document.activeElement.matches("main h1")), true);
  assert.deepEqual(errors, []);
});

test("focus goes to the title when the dialog's row went away in a refresh", async () => {
  const { page, errors } = await open("?page=tvs&state=idle");
  await settled(page);
  await page.click('[data-key="dev:tv-1"] .pv-btn.danger');
  await page.evaluate(() => { window.pvMock.state.devices.shift(); });
  await refreshes(page, 1);
  await page.keyboard.press("Escape");
  assert.equal(await focusedIs(page, "main h1"), true);
  assert.deepEqual(errors, []);
});

/** Counts what a screen reader would hear again: nodes that come, go or change in a live region. */
const watchLive = (page) => page.evaluate(() => {
  window.liveHits = 0;
  const live = "[role=alert],[role=status]";
  const inside = (n) => n.nodeType === 1 ? !!(n.closest(live) || n.querySelector(live)) : !!n.parentElement?.closest(live);
  new MutationObserver((ms) => { for (const m of ms) {
    if (m.type === "characterData" ? inside(m.target) : [...m.addedNodes, ...m.removedNodes].some(inside) || !!m.target.closest?.(live)) window.liveHits++;
  } }).observe(document.getElementById("app"), { subtree: true, childList: true, characterData: true });
});

test("no live region is inserted or changed by a status render", async () => {
  for (const q of ["?page=sources", "?page=sources&state=launching", "?page=apps&state=launch-failed", "?page=settings"]) {
    const { page, errors } = await open(q);
    await settled(page);
    assert.ok(await page.evaluate(() => document.querySelectorAll("main [role=alert], main [role=status]").length) >= 1, q);
    await watchLive(page);
    for (let i = 0; i < 3; i++) {
      await page.evaluate(() => { const l = window.pvMock.state.status.launch; if (l) l.elapsed_s++; });
      await refreshes(page, 1);
    }
    assert.equal(await page.evaluate(() => window.liveHits), 0, q);
    assert.deepEqual(errors, [], q);
  }
});

test("a refused code's line isn't said again by a refresh or another action", async () => {
  const { page, errors } = await open("?page=tvs&state=idle", { ready: 'main [aria-label="Code"]' });
  await settled(page);
  await page.fill('main [aria-label="Code"]', "9999");
  await page.keyboard.press("Enter");
  await page.waitForSelector('[data-key="note"]');
  await page.waitForTimeout(300); // the poll that follows it
  await watchLive(page);
  await page.selectOption('[data-key="dev:tv-1"] select', "match");
  await refreshes(page, 2);
  assert.equal(await page.locator('[data-key="note"]').count(), 1);
  assert.equal(await page.evaluate(() => window.liveHits), 0);
  assert.deepEqual(errors, []);
});

test("refreshes without news change nothing on the page", async () => {
  for (const [p, ready] of Object.entries(PAGES)) {
    const { page, errors } = await open(`?page=${p}&state=idle`, { ready });
    await page.waitForTimeout(3000); // the thumbnails and app icons have come
    await page.evaluate(() => {
      window.changes = [];
      new MutationObserver((ms) => { for (const m of ms) window.changes.push(`${m.type} ${(m.target.outerHTML ?? m.target.data).slice(0, 90)}`); })
        .observe(document.getElementById("app"), { subtree: true, childList: true, characterData: true });
    });
    await refreshes(page, 3);
    assert.deepEqual(await page.evaluate(() => window.changes), [], p);
    assert.deepEqual(errors, [], p);
  }
});

test("Save sends the typed port after refreshes", async () => {
  const { page } = await open("?page=settings");
  await page.fill('input[name="port"]', "48000");
  await page.evaluate(() => document.activeElement.blur());
  await refreshes(page, 2);
  assert.equal(await page.inputValue('input[name="port"]'), "48000");
  await page.click('form.settings button[type="submit"]');
  await page.waitForFunction(() => window.pvMock.state.settings.link_port === 48000);
});

test("a saved name shows as the Host stored it, a refused one stays typed after refreshes", async () => {
  const { page, errors } = await open("?page=settings&state=idle");
  await settled(page);
  // The Host trims the name (save_settings in host.rs)
  await page.evaluate(() => {
    let name = "gaming-pc";
    Object.defineProperty(window.pvMock.state.settings, "host_name", { enumerable: true, get: () => name, set: (v) => { name = v.trim(); } });
    window.pvMock.failNext("save_settings", "The disk is full.");
  });
  await page.fill('input[name="name"]', "  den-pc ");
  await page.click('form.settings button[type="submit"]');
  await page.waitForSelector("#toast.error.show");
  await refreshes(page, 1);
  assert.equal(await page.inputValue('input[name="name"]'), "  den-pc ");
  await page.click('form.settings button[type="submit"]');
  await page.waitForFunction(() => document.querySelector('input[name="name"]').value === "den-pc");
  assert.deepEqual(errors, []);
});

test("what is typed while Save runs stays, and the saved port never shows its old value", async () => {
  const { page, errors } = await open("?page=settings");
  await settled(page);
  await page.fill('input[name="port"]', "48000");
  const r = await page.evaluate(async () => {
    const m = window.pvMock, ports = new Set();
    const port = document.querySelector('input[name="port"]'), name = document.querySelector('input[name="name"]');
    document.querySelector("form.settings").requestSubmit();
    name.focus();
    name.select();
    document.execCommand("insertText", false, "Living room PC");
    // Status ticks with the settings of before the save, over the save and the refresh after it
    for (let i = 0; i < 60; i++) {
      m.emit({ type: "status", status: structuredClone(m.state.status) });
      ports.add(port.value);
      await new Promise((done) => setTimeout(done, 5));
    }
    return { saved: m.state.settings, ports: [...ports], name: name.value, focused: document.activeElement === name };
  });
  assert.equal(r.saved.link_port, 48000);
  assert.equal(r.saved.host_name, "gaming-pc");
  assert.deepEqual([r.ports, r.name, r.focused], [["48000"], "Living room PC", true]);
  // Still the user's in later refreshes, and the next save takes it
  await refreshes(page, 1);
  assert.equal(await page.inputValue('input[name="name"]'), "Living room PC");
  await page.click('form.settings button[type="submit"]');
  await page.waitForFunction(() => window.pvMock.state.settings.host_name === "Living room PC");
  // Saved, so a name changed elsewhere shows
  await refreshes(page, 1);
  await page.evaluate(() => { window.pvMock.state.settings.host_name = "attic-pc"; });
  await refreshes(page, 1);
  assert.equal(await page.inputValue('input[name="name"]'), "attic-pc");
  assert.deepEqual(errors, []);
});

test("Find packages reads the typed folder after refreshes", async () => {
  const { page } = await open("?page=settings");
  await page.fill('input[name="update-path"]', "/home/jo/Releases");
  await page.evaluate(() => document.activeElement.blur());
  await refreshes(page, 2);
  await page.getByRole("button", { name: "Find packages" }).click();
  await page.waitForFunction(() => window.pvMock.state.update_folder === "/home/jo/Releases");
});

test("typed text, its selection and the caret survive refreshes", async () => {
  const { page, errors } = await open("?page=settings");
  await settled(page);
  const field = 'input[name="name"]';
  await page.fill(field, "den-pc-upstairs");
  const at = () => page.evaluate((f) => { const el = document.querySelector(f); return [document.activeElement === el, el.value, el.selectionStart, el.selectionEnd, el.selectionDirection]; }, field);
  for (const [from, to, dir] of [[4, 6, "backward"], [3, 3, "forward"]]) {
    await page.evaluate(([f, a, b, d]) => document.querySelector(f).setSelectionRange(a, b, d), [field, from, to, dir]);
    const before = await at();
    await refreshes(page, 2);
    assert.deepEqual(await at(), before);
  }
  await page.keyboard.type("X");
  assert.equal(await page.inputValue(field), "denX-pc-upstairs");
  assert.deepEqual(errors, []);
});

test("text selected on the page stays selected through refreshes", async () => {
  const { page, errors } = await open("?page=health", { ready: "main .list-item pre" });
  await settled(page);
  const text = await page.evaluate(() => { getSelection().selectAllChildren(document.querySelector("main .list-item pre")); return getSelection().toString(); });
  await refreshes(page, 2);
  assert.ok(text);
  assert.equal(await page.evaluate(() => getSelection().toString()), text);
  assert.deepEqual(errors, []);
});

test("a select is left alone by refreshes, and shows the saved choice when saving fails", async () => {
  // A native menu closes when its select or an option is replaced or changed
  const { page, errors } = await open("?page=settings");
  await settled(page);
  const sel = '[data-key="streaming"] select';
  await page.focus(sel);
  const node = await page.evaluateHandle((s) => document.querySelector(s), sel);
  await node.evaluate((el) => {
    window.changes = 0;
    new MutationObserver((ms) => { window.changes += ms.length; }).observe(el, { subtree: true, childList: true, characterData: true, attributes: true });
  });
  await refreshes(page, 3);
  assert.equal(await node.evaluate((el) => el.isConnected && document.activeElement === el), true);
  assert.equal(await page.evaluate(() => window.changes), 0);
  await page.evaluate(() => window.pvMock.failNext("set_screen", "The engine isn't answering."));
  await page.selectOption(sel, "fixed");
  await page.waitForSelector("#toast.error.show");
  await page.waitForFunction((s) => document.querySelector(s).value === "match", sel);
  assert.deepEqual(errors, []);
});

test("the page keeps its scroll through refreshes", async () => {
  const { page, errors } = await open("?page=settings", { height: 400 });
  // the document scrolls (style.css sets no overflow on main or #app)
  const top = await page.evaluate(() => { window.scrollTo(0, 300); return window.scrollY; });
  assert.ok(top > 0);
  await refreshes(page, 3);
  assert.equal(await page.evaluate(() => window.scrollY), top);
  assert.deepEqual(errors, []);
});

test("Rename on a patched row still opens and closes the field", async () => {
  const { page } = await open("?page=tvs&state=idle");
  await refreshes(page, 2);
  const rename = '[data-key="dev:tv-1"] [data-act="rename"]';
  await page.click(rename);
  await page.waitForSelector('[data-key="dev:tv-1"] .pv-input');
  await refreshes(page, 2);
  assert.equal(await page.evaluate(() => document.activeElement.matches('[data-key="dev:tv-1"] .pv-input')), true);
  await page.click(rename);
  await page.waitForFunction(() => !document.querySelector('[data-key="dev:tv-1"] .pv-input'));
});

test("a rename saves what was typed over refreshes, and nothing else", async () => {
  const { page, errors } = await open("?page=sources&state=idle");
  await settled(page);
  const tile = `[data-key$="G32QC:20380B006315"]`, rename = `${tile} [data-act="rename"]`, field = `${tile} .pv-input`;
  const name = () => page.evaluate(() => window.pvMock.state.sources.displays[0].name);
  // Escape drops it. The field goes while it has focus, and that blur must not save
  await page.click(rename);
  await page.fill(field, "Typo");
  await page.keyboard.press("Escape");
  await page.waitForSelector(field, { state: "detached" });
  await refreshes(page, 1);
  assert.equal(await called(page, "rename_display"), 0);
  assert.equal(await focusedIs(page, rename), true);
  // Renamed elsewhere while the field is open: leaving it untouched keeps the new name
  await page.click(rename);
  await page.evaluate(() => { window.pvMock.state.sources.displays[0].name = "Desk"; });
  await refreshes(page, 1);
  await page.keyboard.press("Enter");
  await refreshes(page, 1);
  assert.equal(await called(page, "rename_display"), 0);
  await page.click(rename);
  await page.fill(field, "Left one");
  await refreshes(page, 2);
  assert.equal(await page.inputValue(field), "Left one");
  await page.keyboard.press("Enter");
  await refreshes(page, 1);
  assert.equal(await called(page, "rename_display"), 1);
  assert.equal(await name(), "Left one");
  assert.deepEqual(errors, []);
});

test("a display or device that goes away during its rename comes back without the field", async () => {
  for (const [q, row, list] of [["?page=sources&state=idle", '[data-key$="G32QC:20380B006315"]', "sources.displays"], ["?page=tvs&state=idle", '[data-key="dev:tv-1"]', "devices"]]) {
    const { page, errors } = await open(q);
    await settled(page);
    await page.click(`${row} [data-act="rename"]`);
    await page.fill(`${row} .pv-input`, "Alpha");
    await page.evaluate((l) => { window.rows = l.split(".").reduce((o, k) => o[k], window.pvMock.state); window.gone = window.rows.shift(); }, list);
    await refreshes(page, 1);
    assert.equal(await page.locator(row).count(), 0, q);
    assert.equal(await focusedIs(page, "main h1"), true, q);
    await page.evaluate(() => { window.rows.unshift(window.gone); });
    await refreshes(page, 1);
    assert.equal(await page.locator(row).count(), 1, q);
    assert.equal(await page.locator(`${row} .pv-input`).count(), 0, q);
    assert.deepEqual(errors, [], q);
  }
});

test("an open Advanced fold is the same open node after refreshes", async () => {
  const { page } = await open("?page=settings");
  await page.click("main details summary");
  const fold = await page.evaluateHandle(() => document.querySelector("main details"));
  await refreshes(page, 3);
  assert.equal(await fold.evaluate((el) => el.isConnected && el.open), true);
  // Closed again, and open on the way back to the page when it was left open
  await page.click("main details summary");
  await refreshes(page, 1);
  assert.equal(await fold.evaluate((el) => el.open), false);
  await page.click('nav [data-key="nav:health"]');
  await page.click('nav [data-key="nav:settings"]');
  assert.equal(await page.evaluate(() => document.querySelector("main details").open), false);
  await page.click("main details summary");
  await page.click('nav [data-key="nav:health"]');
  await page.click('nav [data-key="nav:settings"]');
  assert.equal(await page.evaluate(() => document.querySelector("main details").open), true);
});

test("a bigger dialog and what is typed in it survive refreshes", async () => {
  const { page, errors } = await open("?page=apps&modal=new", { ready: "#modal-root .modal" });
  await settled(page);
  const field = "#modal-root .editor-fields .pv-field";
  await page.fill(field, "Half a na");
  const node = await page.evaluateHandle((f) => document.querySelector(f), field);
  await refreshes(page, 3);
  assert.deepEqual(await node.evaluate((el) => [el.isConnected, document.activeElement === el, el.value]), [true, true, "Half a na"]);
  assert.deepEqual(errors, []);
});

test("Copy selects the command where the clipboard is refused", async () => {
  const { page } = await open("?page=settings", { ready: "main .cmd-block",
    init: () => { navigator.clipboard.writeText = () => Promise.reject(new Error("refused")); } });
  await refreshes(page, 2);
  await page.click("main .cmd-block .pv-btn");
  assert.equal(await page.evaluate(() => getSelection().toString()), await page.textContent("main .cmd-block pre"));
});

test("a patched tree equals the newly built one, and what stays is the same node", async () => {
  const { page, errors } = await open("?page=health&state=idle");
  const wrong = await page.evaluate(async () => {
    const { patchChildren, kept } = await import("/src/patch.ts");
    const { h } = await import("/src/dom.ts");
    let seed = 7;
    const rnd = (n) => (seed = (seed * 48271) % 2147483647) % n;
    const box = document.body.appendChild(h("div"));
    const own = h("section", { id: "own" }, h("input"));
    let clicks = [];
    // A page: rows by key in any order, parts that come and go, text, the kept node somewhere
    const build = (turn) => {
      const keys = [...Array(8).keys()].filter(() => rnd(3)).sort(() => rnd(3) - 1);
      const rows = keys.map((k) => h("div", { class: `row s${rnd(2)}`, "data-key": `k${k}`, title: rnd(2) ? "t" : null },
        rnd(2) ? h("span", null, `v${rnd(3)}`) : null, `n${rnd(3)}`,
        h("button", { class: `b${rnd(2)}`, disabled: rnd(4) === 0, onclick: () => clicks.push(`${turn}:${k}`) }, "Go"),
        rnd(2) ? h("button", { onclick: () => clicks.push("other") }, "Other") : null));
      const all = [rnd(2) ? "text" : null, ...rows, rnd(2) ? h("p", { class: "x" }, `p${rnd(3)}`) : null, h("p", { class: "y" }, "y")].filter((x) => x !== null);
      return { all: all.map((x) => (typeof x === "string" ? document.createTextNode(x) : x)), keys, at: rnd(all.length + 1) };
    };
    const out = [];
    for (let turn = 0; turn < 400; turn++) {
      const { all, keys, at } = build(turn);
      const want = h("div", null, ...all.map((n) => n.cloneNode(true)));
      want.insertBefore(own.cloneNode(true), want.childNodes[at] ?? null);
      const before = new Map([...box.querySelectorAll("[data-key]")].map((el) => [el.dataset.key, el]));
      const stay = keys.map((k) => `k${k}`).filter((k) => before.has(k));
      const focus = rnd(4) === 0 ? own.querySelector("input") : stay.length ? before.get(stay[rnd(stay.length)]).querySelector("button") : null;
      // With both in the page, only the one that has focus is promised to keep it
      const focusable = focus && !focus.disabled && focus.isConnected;
      if (focusable) focus.focus();
      all.splice(at, 0, kept("own", own));
      patchChildren(box, all);
      if (!box.isEqualNode(want)) out.push(`${turn}: ${box.innerHTML}\n  wanted ${want.innerHTML}`);
      for (const k of stay) if (box.querySelector(`[data-key="${k}"]`) !== before.get(k)) out.push(`${turn}: ${k} is another node`);
      if (focusable && !focus.disabled && document.activeElement !== focus) out.push(`${turn}: focus lost`);
      const row = box.querySelector('[data-key] button[class^="b"]:not([disabled])');
      clicks = [];
      row?.click();
      if (row && clicks.join() !== `${turn}:${row.closest("[data-key]").dataset.key.slice(1)}`) out.push(`${turn}: clicked ${clicks}`);
    }
    return out.slice(0, 5);
  });
  assert.deepEqual(wrong, []);
  assert.deepEqual(errors, []);
});
