import { test, after } from "node:test";
import assert from "node:assert/strict";
import { open, close, refreshes, styleOf } from "./harness.mjs";

after(close);

const called = (page, cmd) => page.evaluate((c) => window.pvMock.calls.filter((x) => x === c).length, cmd);
const toastSays = (page) => page.evaluate(() => { const t = document.getElementById("toast"); return [t.getAttribute("role"), t.getAttribute("aria-live")]; });
const settled = (page) => page.waitForTimeout(800); // the start-up health run has ended, and a click counts (src/press.ts)
const NO_ANSWER = "The engine isn't answering.";

const paired = (page) => page.evaluateHandle(() => [...document.querySelectorAll("main section")].find((s) => s.querySelector("h2")?.textContent === "Paired"));

test("a code device is listed under Paired", async () => {
  const { page, errors } = await open("?page=tvs&state=empty");
  await page.waitForSelector('[data-key="code:c0de"] h3');
  const s = await paired(page);
  assert.equal(await s.evaluate((el) => el.querySelector('[data-key="code:c0de"] h3')?.textContent), "Surface laptop");
  assert.equal(await s.evaluate((el) => el.querySelector(".empty")), null);
  assert.deepEqual(errors, []);
});

test("unpairing the last code device shows the empty Paired text", async () => {
  const { page, errors } = await open("?page=tvs&state=empty");
  await page.waitForSelector('[data-key="code:c0de"]');
  await settled(page);
  await page.click('[data-key="code:c0de"] .pv-btn.danger');
  await page.click(".dl-btns .pv-btn.danger");
  await page.waitForFunction(() => [...document.querySelectorAll("main section")].find((s) => s.querySelector("h2")?.textContent === "Paired")
    ?.querySelector(".empty")?.textContent === "No devices paired yet. Open Pyrovision on the TV and choose Pair a PC.");
  assert.deepEqual(errors, []);
});

test("Pair and Cancel by keyboard leave focus on the title, a refused one where it was", async () => {
  const code = 'main [aria-label="Code"]';
  const focused = (page) => page.evaluate(() => document.activeElement.getAttribute("aria-label") ?? document.activeElement.textContent);
  for (const [cmd, start] of [["pair_moonlight", code], ["cancel_moonlight", 'main button:text-is("Cancel")']]) {
    const { page, errors } = await open("?page=tvs&state=idle", { ready: code });
    await page.waitForTimeout(500); // the start-up health run has ended
    await page.fill(code, "1234");
    await page.focus(start);
    const before = await focused(page);
    await page.evaluate((c) => window.pvMock.failNext(c, "The engine isn't answering."), cmd);
    await page.keyboard.press("Enter");
    await page.waitForSelector('main [data-key="note"]');
    assert.equal(await focused(page), before, `${cmd} refused`);
    await page.fill(code, "1234");
    await page.focus(start);
    await page.keyboard.press("Enter");
    await page.waitForSelector(code, { state: "detached" });
    assert.equal(await focused(page), "Devices", cmd);
    assert.deepEqual(errors, [], cmd);
  }
});

test("a wrong code shows a readable error and no empty box", async () => {
  const { page, errors } = await open("?page=tvs&state=idle", { ready: 'main [aria-label="Code"]' });
  await settled(page);
  await page.fill('main [aria-label="Code"]', "9999");
  await page.click("main .pair-btns .pv-btn.primary");
  await page.waitForSelector("main .pair-error");
  assert.equal((await styleOf(page, "main .pair-error", ["border-top-color"]))["border-top-color"], "rgb(255, 107, 122)");
  assert.equal((await styleOf(page, "main .pair-error span", ["color"])).color, "rgb(255, 247, 251)");
  await page.waitForSelector('main [aria-label="Code"]', { state: "detached" }); // its request ended with the try
  assert.equal(await page.locator('main section:has(h2:text-is("Pair with a code")) .empty').count(), 0);
  assert.deepEqual(errors, []);
});

test("a failing Health row keeps its dark red edge", async () => {
  const { page } = await open("?page=health", { ready: "main .list-item.fail" });
  assert.equal((await styleOf(page, "main .list-item.fail", ["border-top-color"]))["border-top-color"], "rgb(99, 48, 58)");
});

test("without window focus the empty box offers Check now", async () => {
  const { page } = await open("?page=tvs&state=idle", { init: () => { document.hasFocus = () => false; } });
  const btn = await page.waitForSelector("main .empty .pv-btn.small");
  assert.equal(await btn.textContent(), "Check now");
  await btn.click();
  await page.waitForSelector('main [aria-label="Code"]');
});

test("Pair and Cancel stay together at 720 px", async () => {
  const { page } = await open("?page=tvs&state=idle", { width: 720, height: 560, ready: 'main [aria-label="Code"]' });
  const [p, c] = await page.evaluate(() => [...document.querySelectorAll("main .pair-btns .pv-btn")].map((b) => b.getBoundingClientRect().toJSON()));
  assert.ok(Math.abs(p.top - c.top) <= 1);
  assert.ok(c.left > p.left);
});

test("a double click on Approve opens its dialog, one in the dialog sends one approval", async () => {
  const { page, errors } = await open("?page=tvs");
  await settled(page);
  await page.dblclick('[data-key="pending:r1"] .pv-btn.primary');
  await page.waitForTimeout(800);
  assert.equal(await called(page, "approve_pairing"), 0);
  await page.dblclick(".dl-btns .primary");
  await page.waitForTimeout(400);
  assert.equal(await called(page, "approve_pairing"), 1);
  assert.deepEqual(errors, []);
});

test("a row is busy until its answer is on the page", async () => {
  for (const [q, row] of [["?page=tvs&state=idle", "dev:tv-1"], ["?page=tvs&state=empty", "code:c0de"]]) {
    const { page, errors } = await open(q);
    await settled(page);
    await page.waitForSelector(`[data-key="${row}"]`);
    // Every state the row is in, from the first press to the last
    await page.evaluate((key) => {
      window.seen = [];
      const look = () => {
        const el = document.querySelector(`[data-key="${key}"]`);
        const now = el ? `${el.getAttribute("aria-busy")} ${[...el.querySelectorAll("button")].map((b) => b.disabled)}` : "gone";
        if (window.seen.at(-1) !== now) window.seen.push(now);
      };
      look();
      new MutationObserver(look).observe(document.getElementById("app"), { subtree: true, childList: true, attributes: true });
    }, row);
    await page.click(`[data-key="${row}"] .pv-btn.danger`);
    await page.click(".dl-btns .pv-btn.danger");
    await page.waitForSelector(`[data-key="${row}"]`, { state: "detached" });
    await settled(page);
    assert.deepEqual(await page.evaluate(() => window.seen), ["false false,false", "true true,true", "gone"], row);
    assert.deepEqual(errors, [], row);
  }
});

test("a failed unpair keeps its reason on the row", async () => {
  for (const [q, row, cmd] of [["?page=tvs&state=idle", "dev:tv-1", "unpair_device"], ["?page=tvs&state=empty", "code:c0de", "unpair_code_device"]]) {
    const { page, errors } = await open(q);
    await settled(page);
    const unpair = `[data-key="${row}"] .pv-btn.danger`;
    await page.evaluate(([c, m]) => window.pvMock.failNext(c, m), [cmd, NO_ANSWER]);
    await page.click(unpair);
    await page.click(".dl-btns .pv-btn.danger");
    const alert = await page.waitForSelector(`[data-key="${row}"] [role=alert]`);
    assert.equal(await alert.textContent(), NO_ANSWER);
    await page.waitForSelector(`${unpair}:not([disabled])`);
    await refreshes(page, 2);
    assert.equal(await alert.evaluate((el) => el.isConnected), true);
    assert.equal(await page.locator("#toast.error.show").count(), 0);
    assert.equal(await page.evaluate((s) => document.activeElement === document.querySelector(s), unpair), true);
    // Another page and back: the reason belonged to that try
    await page.click('[data-key="nav:health"]');
    await page.click('[data-key="nav:tvs"]');
    await page.waitForSelector(unpair);
    assert.equal(await page.locator(`[data-key="${row}"] [role=alert]`).count(), 0);
    assert.deepEqual(errors, [], row);
  }
});

test("a reason whose row is out of sight goes to the toast", async () => {
  for (const [q, row, cmd] of [["?page=tvs", "pending:r1", "deny_pairing"], ["?page=tvs&state=empty", "code:c0de", "unpair_code_device"]]) {
    const { page, errors } = await open(q);
    await settled(page);
    await page.evaluate(([c, m]) => window.pvMock.failNext(c, m), [cmd, NO_ANSWER]);
    await page.click(`[data-key="${row}"] .pv-btn:last-of-type`);
    // Left before the answer
    await page.evaluate(() => { document.querySelector(".dl-btns .pv-btn.danger")?.click(); document.querySelector('[data-key="nav:health"]').click(); });
    await page.waitForSelector("#toast.error.show");
    assert.equal(await page.textContent("#toast"), NO_ANSWER);
    await page.click('[data-key="nav:tvs"]');
    await page.waitForSelector(`[data-key="${row}"]`);
    assert.equal(await page.locator(`[data-key="${row}"] [role=alert]`).count(), 0);
    assert.equal(await page.locator(`[data-key="${row}"][aria-busy=false]`).count(), 1);
    assert.deepEqual(errors, [], row);
  }
});

test("a code device's open rename keeps its text and takes no focus when Unpair fails", async () => {
  const { page, errors } = await open("?page=tvs&state=empty");
  await settled(page);
  const row = '[data-key="code:c0de"]';
  await page.click(`${row} .pv-btn:text-is("Rename")`);
  await page.fill(`${row} .pv-input`, "Den laptop");
  await page.evaluate((m) => window.pvMock.failNext("unpair_code_device", m), NO_ANSWER);
  await page.click(`${row} .pv-btn.danger`);
  await page.click(".dl-btns .pv-btn.danger");
  await page.waitForSelector(`${row} [role=alert]`);
  await page.waitForSelector(`${row} .pv-btn.danger:not([disabled])`);
  assert.equal(await page.inputValue(`${row} .pv-input`), "Den laptop");
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "Unpair");
  assert.deepEqual(errors, []);
});

test("toasts carry the role of what they say, under the dialog", async () => {
  const { page, errors } = await open("?page=profiles&state=idle");
  await page.click("main .list-item .pv-btn");
  // The mock's own request may have a toast up already
  await page.waitForSelector("#toast.show:text-is('Games saved to the engine config')");
  assert.deepEqual(await toastSays(page), ["status", "polite"]);
  await page.evaluate((m) => window.pvMock.failNext("apply_profile", m), NO_ANSWER);
  await page.click("main .list-item .pv-btn");
  await page.waitForSelector("#toast.error.show");
  assert.deepEqual(await toastSays(page), ["alert", "assertive"]);
  // One with an action is a button, also right after an error
  await page.evaluate(() => window.pvMock.addPending({ request_id: "r9", device_id: "tv-9", device_name: "Kitchen TV", code: "5150", expires_in: 280 }));
  await page.waitForSelector("#toast.show.link");
  assert.deepEqual(await toastSays(page), ["button", "polite"]);
  assert.equal((await styleOf(page, "#toast", ["z-index"]))["z-index"], "20");
  assert.deepEqual(errors, []);
});

test("no pairing toast on Devices", async () => {
  const { page, errors } = await open("?page=tvs&state=idle");
  await page.evaluate(() => window.pvMock.addPending({ request_id: "r9", device_id: "tv-9", device_name: "Kitchen TV", code: "5150", expires_in: 280 }));
  await page.waitForSelector('[data-key="pending:r9"]');
  await page.waitForTimeout(200);
  assert.equal(await page.locator("#toast.show").count(), 0);
  // Seen there, so not news on another page
  await page.click('[data-key="nav:health"]');
  await refreshes(page, 1);
  assert.equal(await page.locator("#toast.show").count(), 0);
  assert.deepEqual(errors, []);
});

test("Paired rename: Escape cancels, blur keeps, Enter saves", async () => {
  const { page, errors } = await open("?page=tvs&state=idle");
  await settled(page);
  const rename = '[data-key="dev:tv-1"] [data-act="rename"]', field = '[data-key="dev:tv-1"] .pv-input';
  const focused = (s) => page.evaluate((x) => document.activeElement === document.querySelector(x), s);
  await page.click(rename);
  await page.fill(field, "Den TV");
  await page.keyboard.press("Escape");
  await page.waitForSelector(field, { state: "detached" });
  assert.equal(await page.textContent('[data-key="dev:tv-1"] h3'), "Basement Fire TV");
  assert.equal(await focused(rename), true);
  await page.click(rename);
  await page.fill(field, "Den TV");
  await page.focus("main h1");
  await refreshes(page, 1);
  assert.equal(await page.inputValue(field), "Den TV");
  assert.equal(await called(page, "rename_device"), 0);
  // A second Enter before the answer sends nothing more
  await page.focus(field);
  await page.evaluate((s) => { for (let i = 0; i < 2; i++) document.querySelector(s).dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); }, field);
  await page.waitForFunction(() => document.querySelector('[data-key="dev:tv-1"] h3')?.textContent === "Den TV");
  assert.equal(await called(page, "rename_device"), 1);
  assert.equal(await focused(rename), true);
  // An empty or unchanged name closes the field and sends nothing
  for (const same of [" ", "Den TV"]) {
    await page.click(rename);
    await page.fill(field, same);
    await page.keyboard.press("Enter");
    await page.waitForSelector(field, { state: "detached" });
    assert.equal(await focused(rename), true);
  }
  assert.equal(await called(page, "rename_device"), 1);
  assert.deepEqual(errors, []);
});

test("a code device's rename gives focus back to its button on Escape and Enter", async () => {
  const { page, errors } = await open("?page=tvs&state=empty");
  await settled(page);
  const row = '[data-key="code:c0de"]', rename = `${row} .pv-btn:text-is("Rename")`, field = `${row} .pv-input`;
  const focused = () => page.evaluate(() => document.activeElement.closest('[data-key="code:c0de"]') && document.activeElement.textContent);
  for (const key of ["Escape", "Enter"]) {
    await page.click(rename);
    await page.fill(field, "Den laptop");
    await page.keyboard.press(key);
    await page.waitForSelector(field, { state: "detached" });
    assert.equal(await focused(), "Rename", key);
  }
  await page.waitForFunction(() => document.querySelector('[data-key="code:c0de"] h3')?.textContent === "Den laptop");
  assert.equal(await called(page, "rename_code_device"), 1);
  assert.equal(await focused(), "Rename");
  assert.deepEqual(errors, []);
});

test("a code device unpaired with its rename open doesn't stop the list", async () => {
  const { page, errors } = await open("?page=tvs&state=empty");
  await settled(page);
  const row = '[data-key="code:c0de"]';
  await page.click(`${row} .pv-btn:text-is("Rename")`);
  await page.click(`${row} .pv-btn.danger`);
  await page.click(".dl-btns .pv-btn.danger");
  await page.waitForSelector(row, { state: "detached" });
  // It pairs again: the list shows it, without the field
  await page.evaluate(() => window.pvMock.addCodeDevice({ uuid: "c0de", name: "Surface laptop" }));
  await page.fill('main [aria-label="Code"]', "1234");
  await page.keyboard.press("Enter");
  await page.waitForSelector(`${row} h3`, { timeout: 5000 });
  assert.equal(await page.locator(`${row} .pv-input`).count(), 0);
  assert.deepEqual(errors, []);
});

test("focus that moved on after Enter in a rename stays where it is", async () => {
  const { page } = await open("?page=tvs&state=idle", { ready: 'main [aria-label="Code"]' });
  await settled(page);
  const row = '[data-key="dev:tv-1"]', code = 'main [aria-label="Code"]';
  await page.click(`${row} [data-act="rename"]`);
  await page.fill(`${row} .pv-input`, "Den TV");
  await page.keyboard.press("Enter");
  await page.click(code);
  await page.keyboard.type("12");
  await page.waitForFunction(() => document.querySelector('[data-key="dev:tv-1"] h3')?.textContent === "Den TV");
  await page.keyboard.type("34");
  assert.equal(await page.inputValue(code), "1234");
});

test("a reason isn't lost when its row goes while the pointer is held", async () => {
  const { page } = await open("?page=tvs");
  await settled(page);
  await page.waitForTimeout(300);
  await page.evaluate(() => window.pvMock.failNext("approve_pairing", "Request expired"));
  await page.click('[data-key="pending:r1"] .primary');
  await page.waitForTimeout(700);
  await page.click(".dl-btns .primary");
  await page.evaluate(() => { window.pvMock.state.pending = []; });
  await page.mouse.move(700, 20);
  await page.mouse.down();
  await page.waitForTimeout(400);
  await page.mouse.up();
  await page.waitForSelector('[data-key="pending:r1"]', { state: "detached" });
  assert.equal(await page.textContent("#toast.error.show"), "Request expired");
});

test("a quick second Enter doesn't open a rename again", async () => {
  for (const [q, row] of [["?page=tvs&state=idle", "dev:tv-1"], ["?page=tvs&state=empty", "code:c0de"]]) {
    const { page } = await open(q);
    await settled(page);
    const rename = `[data-key="${row}"] [data-act="rename"]`, field = `[data-key="${row}"] .pv-input`;
    for (const gap of [0, 60, 200, 300]) {
      await page.click(rename);
      await page.fill(field, `Name ${gap}`);
      await page.keyboard.press("Enter");
      await page.waitForTimeout(gap);
      await page.keyboard.press("Enter");
      await page.waitForTimeout(300);
      assert.equal(await page.locator(field).count(), 0, `${row} ${gap}`);
      assert.equal(await page.textContent(`[data-key="${row}"] h3`), `Name ${gap}`);
    }
    await page.waitForTimeout(700);
    await page.keyboard.press("Enter");
    await page.waitForSelector(field);
  }
});

test("the screen choice's labels, uncut in a narrow window", async () => {
  // Room for each option's text: inside the select's padding, less its arrow
  const choices = (page, sel) => page.evaluate((s) => [...document.querySelectorAll(s)].map((el) => {
    const css = getComputedStyle(el), ctx = document.createElement("canvas").getContext("2d");
    ctx.font = css.font;
    const room = el.clientWidth - parseFloat(css.paddingLeft) - parseFloat(css.paddingRight) - 16;
    const label = el.closest("label"), box = el.getBoundingClientRect();
    return { label: label.firstChild.textContent, aria: el.getAttribute("aria-label"), options: [...el.options].slice(0, 2).map((o) => o.text),
      cut: [...el.options].map((o) => o.text).filter((t) => ctx.measureText(t).width > room),
      inside: box.right <= label.parentElement.getBoundingClientRect().right && label.scrollWidth <= label.clientWidth };
  }), sel);
  const small = { width: 720, height: 560 };
  const { page, errors } = await open("?page=tvs&state=idle", { ...small, ready: '[data-key="dev:tv-1"] select' });
  await page.evaluate(() => { window.pvMock.state.devices[0].display = { desktop: "monitors" }; window.pvMock.emit("pairing"); });
  await page.waitForSelector('[data-key="dev:tv-1"] select[aria-label^="Force"]');
  assert.deepEqual(await choices(page, '[data-key^="dev:"] select'), [
    { label: "Force Resolution", aria: "Force Resolution, Basement Fire TV", options: ["Follow Host setting", "Native device resolution (recommended)"], cut: [], inside: true },
    // A device that may stream its display as a desktop also picks a monitor here
    { label: "Display", aria: "Display for Android phone", options: ["Follow Host setting", "Native device resolution"], cut: [], inside: true },
  ]);
  // The device says what it is: an open page follows, and takes back an older app's silence
  for (const [kind, text] of [["tv", "TV"], ["phone", "phone"], ["tablet", "tablet"], [undefined, "device"]]) {
    await page.evaluate((k) => {
      for (const d of window.pvMock.state.devices) d.app = { versionCode: 7, versionName: "0.3.0", ...(k && { kind: k }) };
      window.pvMock.emit("pairing");
    }, kind);
    await page.waitForFunction((t) => document.querySelector('[data-key="dev:tv-1"] select').options[1].text === t, `Native ${text} resolution (recommended)`);
    const [tv, phone] = await choices(page, '[data-key^="dev:"] select');
    assert.equal(phone.options[1], `Native ${text} resolution`);
    assert.deepEqual([tv.cut, tv.inside, phone.cut, phone.inside], [[], true, [], true], text);
  }
  assert.deepEqual(errors, []);
  const s = await open("?page=settings&state=idle", { ...small, ready: '[data-key="streaming"] select' });
  const [what] = await choices(s.page, '[data-key="streaming"] select');
  assert.equal(what.options[0], "Each device's native resolution (recommended)");
  assert.deepEqual([what.cut, what.inside], [[], true]);
  assert.deepEqual(s.errors, []);
});

test("the network badge stays on one line at any width", async () => {
  const { page } = await open("?page=tvs&state=idle", { width: 720, height: 560, ready: '[data-key="dev:tv-1"] .net-test .state' });
  for (let width = 720; width <= 1000; width += 20) {
    await page.setViewportSize({ width, height: 560 });
    const [lines, over] = await page.evaluate(() => {
      const row = document.querySelector('[data-key="dev:tv-1"]'), b = row.querySelector(".net-test .state");
      const text = document.createRange();
      text.selectNodeContents(b);
      return [text.getClientRects().length, b.getBoundingClientRect().right > row.querySelector(".grow").getBoundingClientRect().right];
    });
    assert.deepEqual([lines, over], [1, false], `${width} px`);
  }
});
