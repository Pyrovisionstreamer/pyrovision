// Which device a press on Devices reaches when the list moves (src/press.ts)
import { test, after } from "node:test";
import assert from "node:assert/strict";
import { open, close } from "./harness.mjs";

after(close);

const request = (id) => ({ request_id: id, device_id: `tv-${id}`, device_name: `Device ${id}`, code: String(1000 + Number(id.slice(1))), expires_in: 280 });
const setPending = (page, ids) => page.evaluate((p) => { window.pvMock.state.pending = p; window.pvMock.emit("pairing"); }, ids.map(request));
/** Devices with these requests, all in place long enough to be pressed. */
async function requests(...ids) {
  const { page } = await open("?page=tvs&state=idle");
  await setPending(page, ids);
  if (ids.length) await page.waitForSelector(`[data-key="pending:${ids.at(-1)}"]`);
  await page.waitForTimeout(900);
  return page;
}
const button = (page, id, label) => page.locator(`[data-key="pending:${id}"] button:text-is("${label}")`);
async function over(page, target) {
  const b = await target.boundingBox();
  await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
}
/** At the pointer. `detail` 2: the browser counts it as the second of a double click. */
async function click(page, detail = 1) {
  await page.mouse.down({ clickCount: detail });
  await page.mouse.up({ clickCount: detail });
}
/** Resolves `ms` after the list has `n` requests. */
const left = (page, n, ms) => page.evaluate(([n, ms]) => new Promise((done, fail) => {
  const look = () => {
    if (document.querySelectorAll('[data-key^="pending:"]').length !== n) return;
    seen.disconnect();
    clearTimeout(late);
    setTimeout(done, ms);
  };
  const seen = new MutationObserver(look);
  const late = setTimeout(() => { seen.disconnect(); fail(new Error(`the list never had ${n} requests`)); }, 10_000);
  seen.observe(document.getElementById("app"), { subtree: true, childList: true });
  look();
}), [n, ms]);
/** Each device that got an answer, in order: the Host's own record of it. */
const answers = (page) => page.evaluate(() => window.pvMock.answers);

/** What the open dialog says and has the focus on; null without one. */
const asked = (page) => page.evaluate(() => {
  const card = document.querySelector(".dl-card");
  return card && {
    title: card.querySelector(".dl-title").textContent, body: card.querySelector(".dl-body").textContent,
    buttons: [...card.querySelectorAll("button")].map((b) => b.textContent), focus: document.activeElement.textContent,
  };
});
const asks = (id) => ({
  title: `Approve Device ${id}?`, body: `Check that the device shows the code ${request(id).code}.`,
  buttons: ["Cancel", "Approve"], focus: "Cancel",
});
const inDialog = (page, label) => page.locator(`.dl-btns button:text-is("${label}")`);
/** The press in the dialog, once it has been there long enough. */
async function confirm(page) {
  await over(page, inDialog(page, "Approve"));
  await page.waitForTimeout(800);
  await click(page);
}
/** Moves the list so that this request's Approve is where the dialog's will be. */
async function underDialog(page, id) {
  await button(page, id, "Approve").evaluate((b) => b.click());
  await page.waitForTimeout(250); // its opening animation
  const to = await inDialog(page, "Approve").boundingBox();
  await page.keyboard.press("Escape");
  const from = await button(page, id, "Approve").boundingBox();
  const [x, y] = [to.x + to.width / 2 - from.x - from.width / 2, to.y + to.height / 2 - from.y - from.height / 2];
  await page.addStyleTag({ content: `main section:has([data-key^="pending:"]) { transform: translate(${x}px, ${y}px); z-index: 1; }` });
  await page.evaluate(() => { window.dispatchEvent(new Event("resize")); }); // press.ts doesn't see a new style
  await page.waitForTimeout(900);
}

test("a second click on Approve never answers its dialog or reaches the next device", async () => {
  for (const gap of [40, 90, 130, 200, 300, 500]) for (const detail of [1, 2]) {
    const what = `gap ${gap}, click ${detail}`;
    const page = await requests("r1", "r2");
    await underDialog(page, "r1");
    await over(page, button(page, "r1", "Approve"));
    await click(page);
    await page.waitForTimeout(gap);
    await click(page, detail);
    await page.waitForTimeout(100);
    assert.deepEqual(await answers(page), [], what);
    assert.deepEqual(await asked(page), asks("r1"), what);
    // The same in the dialog: r2 comes under the pointer
    await confirm(page);
    await page.waitForTimeout(gap);
    await click(page, detail);
    await page.waitForTimeout(300);
    assert.deepEqual(await answers(page), ["approve r1"], what);
    assert.equal(await asked(page), null, what);
    await page.close();
  }
});

test("a second click on Deny never reaches the next device", async () => {
  for (const gap of [40, 90, 130, 200, 300, 500]) for (const detail of [1, 2]) {
    const page = await requests("r1", "r2");
    await over(page, button(page, "r1", "Deny"));
    await click(page);
    await page.waitForTimeout(gap);
    await click(page, detail);
    await page.waitForTimeout(300);
    assert.deepEqual(await answers(page), ["deny r1"], `gap ${gap}, click ${detail}`);
    await page.close();
  }
});

for (const label of ["Approve", "Deny"]) {
  test(`nor when the engine takes its time over ${label}`, async () => {
    for (const leaves of [50, 120, 400, 1000]) for (const [ms, detail] of [[0, 1], [0, 2], [200, 1], [700, 2]]) {
      const what = `row gone after ${leaves} ms, click ${detail} ${ms} ms later`;
      const page = await requests("r1", "r2");
      if (label === "Approve") {
        await underDialog(page, "r1");
        await button(page, "r1", label).evaluate((b) => b.click());
        await over(page, inDialog(page, "Approve"));
        await page.waitForTimeout(800);
      } else await over(page, button(page, "r1", label));
      await page.evaluate((d) => { window.pvMock.delay = d; }, leaves / 2); // the answer, then the refresh
      await click(page);
      await left(page, 1, ms);
      await click(page, detail);
      await page.waitForTimeout(leaves + 100);
      assert.deepEqual(await answers(page), [`${label.toLowerCase()} r1`], what);
      assert.equal(await asked(page), null, what);
      await page.close();
    }
  });
}

test("a list that moves by itself just before a press", async () => {
  for (const now of [["r2"], ["r0", "r1", "r2"]]) {
    const page = await requests("r1", "r2");
    await over(page, button(page, "r1", "Approve"));
    await setPending(page, now);
    await page.waitForFunction((k) => document.querySelector('[data-key^="pending:"]').dataset.key === k, `pending:${now[0]}`);
    await click(page);
    await page.waitForTimeout(300);
    assert.deepEqual(await answers(page), [], now.join());
    assert.equal(await asked(page), null, now.join());
  }
});

test("a request that arrives above during a press", async () => {
  const page = await requests("r1", "r2");
  await over(page, button(page, "r1", "Approve"));
  await page.mouse.down();
  await setPending(page, ["r0", "r1", "r2"]);
  await page.waitForTimeout(400);
  await page.mouse.up();
  await page.waitForTimeout(60); // the put-off render has r0 under the pointer
  await click(page);
  await page.waitForTimeout(400);
  assert.deepEqual(await answers(page), []);
  assert.deepEqual(await asked(page), asks("r1"));
  await confirm(page);
  await page.waitForTimeout(200);
  assert.deepEqual(await answers(page), ["approve r1"]);
});

test("a held or repeated key never answers the dialog it opened", async () => {
  for (const key of ["Enter", " "]) {
    const page = await requests("r1", "r2");
    await button(page, "r1", "Approve").focus();
    for (let i = 0; i < 40; i++) { await page.keyboard.down(key); await page.waitForTimeout(30); }
    await page.keyboard.up(key);
    await page.waitForTimeout(300);
    assert.deepEqual(await asked(page), asks("r1"), JSON.stringify(key));
    for (let i = 0; i < 4; i++) {
      await page.keyboard.press(key);
      await page.waitForTimeout(80);
      // Cancel, then the row's Approve again
      assert.deepEqual(await asked(page), i % 2 ? asks("r1") : null, JSON.stringify(key));
    }
    assert.deepEqual(await answers(page), [], JSON.stringify(key));
    // Held and repeated on the dialog's Approve, it never reaches r2
    await page.keyboard.press("Tab");
    for (let i = 0; i < 20; i++) { await page.keyboard.down(key); await page.waitForTimeout(30); }
    await page.keyboard.up(key);
    await left(page, 1, 300);
    for (let i = 0; i < 4; i++) { await page.keyboard.press(key); await page.waitForTimeout(80); }
    assert.equal(await asked(page), null, JSON.stringify(key));
    assert.deepEqual(await answers(page), ["approve r1"], JSON.stringify(key));
    await page.close();
  }
});

test("a later click and a screen reader's press count", async () => {
  const page = await requests("r1", "r2", "r3");
  for (const [id, n] of [["r1", 2], ["r2", 1]]) {
    await over(page, button(page, id, "Approve"));
    await page.waitForTimeout(700);
    await click(page);
    assert.deepEqual(await asked(page), asks(id));
    await confirm(page);
    await left(page, n, 50);
  }
  await button(page, "r3", "Approve").evaluate((b) => b.click());
  await inDialog(page, "Approve").evaluate((b) => b.click());
  await left(page, 0, 0);
  assert.deepEqual(await answers(page), ["approve r1", "approve r2", "approve r3"]);
});

test("a button that was behind a dialog waits before it takes a click", async () => {
  const page = await requests("r1");
  await page.click('[data-key="dev:tv-1"] .pv-btn.danger');
  await page.click('.dl-btns button:text-is("Cancel")');
  await over(page, button(page, "r1", "Approve"));
  await click(page);
  await page.waitForTimeout(700);
  assert.deepEqual(await answers(page), []);
  assert.equal(await asked(page), null);
  await click(page);
  assert.deepEqual(await asked(page), asks("r1"));
  await confirm(page);
  await left(page, 0, 0);
  assert.deepEqual(await answers(page), ["approve r1"]);
});

test("Unpair and a code request's Cancel stay with their device", async () => {
  const page = await requests();
  await over(page, page.locator('[data-key="dev:tv-1"] .pv-btn.danger'));
  await page.evaluate(() => { window.pvMock.state.devices.shift(); window.pvMock.emit("pairing"); });
  await page.waitForSelector('[data-key="dev:tv-1"]', { state: "detached" });
  await click(page);
  assert.equal(await page.locator(".dl-card").count(), 0);
  await page.evaluate(() => window.pvMock.addMoonlight({ id: "f".repeat(32), name: "Other", address: "192.0.2.61", asked_by: null, asked_by_why: null }));
  const card = (address) => page.locator(".list-item", { hasText: address });
  await card("192.0.2.61").waitFor({ timeout: 6000 });
  await page.waitForTimeout(700);
  await over(page, card("192.0.2.60").locator('button:text-is("Cancel")'));
  await click(page);
  await card("192.0.2.60").waitFor({ state: "detached" });
  await click(page);
  await page.waitForTimeout(200);
  assert.equal(await page.evaluate(() => window.pvMock.calls.filter((c) => c === "cancel_moonlight").length), 1);
});

test("a second click on Disconnect never reaches the next device", async () => {
  for (const [ms, detail] of [[0, 1], [0, 2], [200, 1], [700, 2]]) {
    const { page } = await open("?page=sources&state=two");
    // Three devices, so the list stays one when the first has gone
    await page.evaluate(() => {
      const { status } = window.pvMock.state;
      status.sessions = ["a", "b", "c"].map((id) => ({ ...status.sessions[0], client_uuid: id, client_name: `Device ${id}` }));
      window.pvMock.emit("pairing");
    });
    const rows = '[data-key^="session:"]';
    await page.waitForFunction((s) => document.querySelectorAll(s).length === 3, rows);
    await page.waitForTimeout(900);
    await over(page, page.locator(rows).first().locator("button"));
    await click(page);
    await page.waitForFunction((s) => document.querySelectorAll(s).length === 2, rows);
    await page.waitForTimeout(ms);
    await click(page, detail);
    await page.waitForTimeout(300);
    assert.deepEqual(await page.evaluate(() => window.pvMock.state.status.sessions.map((x) => x.client_uuid)), ["b", "c"], `click ${detail}, ${ms} ms later`);
    await page.waitForTimeout(700);
    await click(page);
    await page.waitForFunction(() => window.pvMock.state.status.sessions.length === 1);
    await page.close();
  }
});

/** Sources with one stream per client id, all in place long enough to be pressed. */
async function streams(...ids) {
  const { page } = await open("?page=sources&state=two");
  await page.evaluate((ids) => {
    const { status } = window.pvMock.state;
    status.sessions = ids.map((id) => ({ ...status.sessions[0], client_uuid: id, client_name: `Device ${id}` }));
    window.pvMock.emit("pairing");
  }, ids);
  await page.waitForFunction((n) => document.querySelectorAll('[data-key^="session:"]').length === n, ids.length);
  await page.waitForTimeout(900);
  return page;
}
const disconnects = (page) => page.evaluate(() => window.pvMock.calls.filter((c) => c === "disconnect_session").length);

test("Disconnect works on both rows of a device with two streams", async () => {
  for (const row of [0, 1]) {
    const page = await streams("a", "a", "b");
    await over(page, page.locator('[data-key^="session:"] button').nth(row));
    await click(page);
    await page.waitForTimeout(300);
    assert.equal(await disconnects(page), 1, `row ${row + 1}`);
    await page.close();
  }
});

test("a click on a stream that just ended doesn't count for the same device's other stream", async () => {
  const page = await streams("a", "a", "b");
  await over(page, page.locator('[data-key^="session:"] button').first());
  await page.evaluate(() => { window.pvMock.state.status.sessions.shift(); window.pvMock.emit("pairing"); });
  await page.waitForFunction(() => document.querySelectorAll('[data-key^="session:"]').length === 2);
  await click(page);
  await page.waitForTimeout(200);
  assert.equal(await disconnects(page), 0);
  await page.waitForTimeout(700);
  await click(page);
  await page.waitForTimeout(200);
  assert.equal(await disconnects(page), 1);
});
test("a click after a dropped one counts once the button has been there", async () => {
  const page = await requests("r1");
  await over(page, button(page, "r1", "Approve"));
  await setPending(page, ["r2"]);
  await left(page, 1, 0);
  await button(page, "r2", "Approve").waitFor();
  await click(page, 1);
  await page.waitForTimeout(250);
  await click(page, 2);
  await page.waitForTimeout(100);
  assert.equal(await asked(page), null);
  await page.waitForTimeout(400);
  await click(page, 3);
  await page.waitForTimeout(200);
  assert.deepEqual(await asked(page), asks("r2"));
  assert.deepEqual(await answers(page), []);
  await confirm(page);
  await page.waitForTimeout(200);
  assert.deepEqual(await answers(page), ["approve r2"]);
});

test("once a click counted, the rest of its sequence never answers a dialog or reaches another device", async () => {
  const page = await requests("r1", "r2", "r3");
  await underDialog(page, "r1");
  await over(page, button(page, "r1", "Approve"));
  for (let i = 1; i <= 8; i++) {
    await click(page, i);
    await page.waitForTimeout(250);
  }
  assert.deepEqual(await answers(page), []);
  assert.deepEqual(await asked(page), asks("r1"));
  for (let i = 1; i <= 8; i++) {
    await click(page, i);
    await page.waitForTimeout(250);
  }
  assert.deepEqual(await answers(page), ["approve r1"]);
  assert.equal(await asked(page), null);
  await click(page, 1);
  await page.waitForTimeout(200);
  assert.deepEqual(await asked(page), asks("r2"));
  assert.deepEqual(await answers(page), ["approve r1"]);
});

// The page handles the press after the hang, when the new row has been there for long
for (const [what, ms, again] of [["early", 350, false], ["early, and the list moves again after it", 350, true], ["late, the new list not painted yet", 900, false]]) {
  test(`a press while the page hangs on a new list: ${what}`, async () => {
    const page = await requests("r1", "r2");
    await over(page, button(page, "r1", "Approve"));
    await page.evaluate((again) => {
      addEventListener("pointerdown", (e) => { window.late = performance.now() - e.timeStamp; }, true);
      new MutationObserver((_, seen) => {
        const rows = document.querySelectorAll('[data-key^="pending:"]');
        if (rows.length !== 1) return;
        seen.disconnect();
        for (const t = performance.now(); performance.now() - t < 1200;);
        if (again) rows[0].closest("section").style.marginBottom = "40px";
      }).observe(document.getElementById("app"), { subtree: true, childList: true });
    }, again);
    void setPending(page, ["r2"]);
    await page.waitForTimeout(ms);
    await click(page);
    await page.waitForTimeout(200);
    const late = await page.evaluate(() => window.late);
    assert.ok(late > 1100 - ms, `handled ${late} ms late`);
    assert.equal(await asked(page), null);
    assert.deepEqual(await answers(page), []);
  });
}

for (const moved of ["no", "a row", "10 px up", "10 px down"]) {
  test(`a tap beside the button that the browser gives to it, moved: ${moved}`, async () => {
    const page = await requests("r1", "r2");
    await page.evaluate(() => addEventListener("pointerdown", (e) => {
      window.tapped = [e.target.textContent, e.clientY < e.target.getBoundingClientRect().top];
    }, true));
    if (moved === "a row") {
      await setPending(page, ["r2"]);
      await left(page, 1, 0);
    } else if (moved !== "no") {
      await page.evaluate((y) => { document.querySelector('[data-key="pending:r1"]').closest("section").style.cssText = `position: relative; top: ${y}px`; }, moved === "10 px up" ? -10 : 10);
    }
    const b = await button(page, moved === "a row" ? "r2" : "r1", "Approve").boundingBox();
    const c = await page.context().newCDPSession(page);
    await c.send("Emulation.setTouchEmulationEnabled", { enabled: true });
    await c.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: b.x + b.width / 2, y: b.y - 5, radiusX: 14, radiusY: 14 }] });
    await page.waitForTimeout(50);
    await c.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    await page.waitForTimeout(200);
    assert.deepEqual(await page.evaluate(() => window.tapped), ["Approve", true]);
    assert.deepEqual(await asked(page), moved === "no" ? asks("r1") : null);
    assert.deepEqual(await answers(page), []);
  });
}

test("a covered window that paints nothing keeps no old lists", async () => {
  const page = await requests("r1", "r2");
  const c = await page.context().newCDPSession(page);
  const maps = async () => {
    const { result } = await c.send("Runtime.evaluate", { expression: "Map.prototype", objectGroup: "maps" });
    const { objects } = await c.send("Runtime.queryObjects", { prototypeObjectId: result.objectId, objectGroup: "maps" });
    const n = await c.send("Runtime.callFunctionOn", { objectId: objects.objectId, functionDeclaration: "function () { return this.length; }", returnByValue: true });
    await c.send("Runtime.releaseObjectGroup", { objectGroup: "maps" });
    return n.result.value;
  };
  // Frames wait, as in a covered window: the browser keeps what was asked for until it paints
  await page.evaluate(() => {
    window.realFrame = window.requestAnimationFrame;
    window.waiting = [];
    window.requestAnimationFrame = (f) => window.waiting.push(f);
  });
  const before = await maps();
  await page.evaluate(async () => {
    const section = document.querySelector('[data-key="pending:r1"]').closest("section");
    for (let i = 0; i < 3000; i++) { section.dataset.tick = i; await null; }
  });
  const grown = (await maps()) - before;
  assert.ok(grown < 20, `${grown} more after 3000 changes`);
  // Back on screen
  await page.evaluate(() => {
    window.requestAnimationFrame = window.realFrame;
    for (const f of window.waiting.splice(0)) requestAnimationFrame(f);
    document.querySelector('[data-key="pending:r1"]').closest("section").dataset.tick = "shown";
  });
  await page.waitForTimeout(900);
  await over(page, button(page, "r1", "Approve"));
  await click(page);
  await page.waitForTimeout(200);
  assert.deepEqual(await asked(page), asks("r1"));
});

/** The window is covered: no frame until window.uncover(), but `n` after the list has one request
 *  only. `then` ms after that, something else on the page changes. */
const cover = (page, n = 0, then = undefined) => page.evaluate(([n, then]) => {
  const real = window.requestAnimationFrame.bind(window);
  const waiting = [];
  let run = 0;
  const go = () => { while (run > 0 && waiting.length) { run--; real(waiting.shift()); } };
  window.requestAnimationFrame = (f) => { waiting.push(f); go(); };
  window.uncover = () => { window.requestAnimationFrame = real; for (const f of waiting.splice(0)) real(f); };
  const rows = () => document.querySelectorAll('[data-key^="pending:"]');
  const gone = new MutationObserver(() => {
    if (rows().length !== 1) return;
    gone.disconnect();
    run = n;
    go();
    if (then) setTimeout(() => { rows()[0].closest("section").dataset.tick = "1"; }, then);
  });
  gone.observe(document.getElementById("app"), { subtree: true, childList: true });
}, [n, then]);

// A covered window may get a few frames after a change, then none until it is in view.
// `then`: when something else on the page changes after the row, in ms
for (const [frames, then] of [[0], [1], [3], [3, 60], [3, 150], [3, 1000]]) {
  test(`a request that came while the window was covered waits once it is in view: ${frames} frames${then ? `, another change after ${then} ms` : ""}`, async () => {
    // -1: before the first frame
    for (const ms of [-1, 0, 100, 300, 500]) {
      const page = await requests("r1", "r2");
      await over(page, button(page, "r1", "Approve"));
      await page.waitForTimeout(900);
      await cover(page, frames, then);
      await setPending(page, ["r2"]);
      await left(page, 1, 0);
      await page.waitForTimeout(1000 + (then ?? 0));
      if (ms >= 0) {
        await page.evaluate(() => window.uncover());
        await page.waitForTimeout(ms);
      }
      await click(page);
      await page.waitForTimeout(100);
      assert.equal(await asked(page), null, ms < 0 ? "before the first frame" : `${ms} ms in view`);
      if (ms < 0) await page.evaluate(() => window.uncover());
      await page.waitForTimeout(800);
      await click(page);
      await page.waitForTimeout(200);
      assert.deepEqual(await asked(page), asks("r2"), `and later, after ${ms} ms`);
      assert.deepEqual(await answers(page), []);
      await page.close();
    }
  });
}

test("the same request takes the first click of a window back in view", async () => {
  const page = await requests("r1", "r2");
  await over(page, button(page, "r1", "Approve"));
  await page.waitForTimeout(900);
  await cover(page);
  await page.evaluate(() => { document.querySelector('[data-key="pending:r1"]').closest("section").dataset.tick = "1"; });
  await page.waitForTimeout(1000);
  await page.evaluate(() => window.uncover());
  await click(page);
  await page.waitForTimeout(200);
  assert.deepEqual(await asked(page), asks("r1"));
});

for (const [what, stamp] of [["far in the past", -4e9], ["in the future", 4e9]]) {
  test(`a press whose own time is wrong, ${what}, is judged by when it is handled`, async () => {
    const page = await requests("r1", "r2");
    // Ahead of press.ts: a capture listener on window
    await page.evaluate((t) => addEventListener("pointerdown", (e) => Object.defineProperty(e, "timeStamp", { value: t }), true), stamp);
    await over(page, button(page, "r1", "Approve"));
    await setPending(page, ["r2"]);
    await left(page, 1, 0);
    await click(page);
    await page.waitForTimeout(100);
    assert.equal(await asked(page), null, "too early");
    await page.waitForTimeout(900);
    await click(page);
    await page.waitForTimeout(200);
    assert.deepEqual(await asked(page), asks("r2"));
    // The dialog's Approve is held to the same
    await over(page, inDialog(page, "Approve"));
    await click(page);
    await page.waitForTimeout(100);
    assert.deepEqual(await answers(page), [], "too early in the dialog");
    await confirm(page);
    await page.waitForTimeout(200);
    assert.deepEqual(await answers(page), ["approve r2"]);
  });
}

// ---- The dialog that Approve opens

test("Approve asks for the request in its row, by name and code", async () => {
  for (const wait of [0, 700, 2000]) {
    const page = await requests("r1");
    await over(page, button(page, "r1", "Approve"));
    await cover(page, 1e9);
    await setPending(page, ["r9"]);
    await button(page, "r9", "Approve").waitFor();
    await page.waitForTimeout(wait);
    await click(page);
    await page.waitForTimeout(100);
    assert.deepEqual(await asked(page), wait ? asks("r9") : null, `${wait} ms`);
    await page.waitForTimeout(900);
    assert.deepEqual(await answers(page), [], `${wait} ms`);
    await page.close();
  }
});

test("Cancel, Esc and a click beside the dialog approve nothing and give Approve the focus back", async () => {
  const page = await requests("r1", "r2");
  // As in a browser that gives a clicked button no focus
  await page.evaluate(() => document.getElementById("app").addEventListener("mousedown", (e) => e.preventDefault()));
  for (const how of ["Cancel", "Escape", "beside"]) {
    await page.evaluate(() => document.activeElement.blur());
    await over(page, button(page, "r2", "Approve"));
    await page.waitForTimeout(700);
    await click(page);
    assert.deepEqual(await asked(page), asks("r2"), how);
    await page.waitForTimeout(700);
    if (how === "Cancel") await inDialog(page, "Cancel").click();
    else if (how === "Escape") await page.keyboard.press("Escape");
    else await page.mouse.click(20, 400);
    assert.equal(await asked(page), null, how);
    assert.equal(await page.evaluate(() => document.activeElement.dataset.press), "approve:r2", how);
  }
  await page.waitForTimeout(200);
  assert.deepEqual(await answers(page), []);
});

test("Cancel and a click beside the dialog work by the clock, however slowly the page is painted", async () => {
  for (const how of ["Cancel", "beside"]) {
    const page = await requests("r1");
    // A frame every 300 ms
    await page.evaluate(() => {
      const real = window.requestAnimationFrame.bind(window);
      window.requestAnimationFrame = (f) => setTimeout(() => real(f), 300);
    });
    await button(page, "r1", "Approve").evaluate((b) => b.click());
    if (how === "Cancel") await over(page, inDialog(page, "Cancel"));
    else await page.mouse.move(20, 400);
    await page.waitForTimeout(150);
    await click(page);
    assert.deepEqual(await asked(page), asks("r1"), `${how}, too early`);
    await page.waitForTimeout(700);
    await click(page);
    assert.equal(await asked(page), null, how);
    assert.deepEqual(await answers(page), []);
    await page.close();
  }
});

test("the dialog keeps its request, its text and its focus while the list changes", async () => {
  for (const focus of ["Cancel", "Approve"]) {
    const page = await requests("r1", "r2");
    await button(page, "r1", "Approve").evaluate((b) => b.click());
    await inDialog(page, focus).focus();
    await page.evaluate(() => { window.card = document.querySelector(".dl-card"); });
    await over(page, inDialog(page, "Approve"));
    // A refresh every 200 ms neither hurries nor holds up the press
    for (const ids of [["r0", "r1", "r2"], ["r1"], ["r2", "r1", "r3"], ["r1", "r2"], ["r0", "r1"]]) {
      await setPending(page, ids);
      await page.waitForTimeout(200);
    }
    await page.evaluate(() => {
      Object.assign(window.pvMock.state.pending.find((r) => r.request_id === "r1"), { device_name: "Other", code: "9999" });
      window.pvMock.emit("pairing");
    });
    await page.waitForFunction(() => document.querySelector('[data-key="pending:r1"] h3').textContent === "Other");
    assert.deepEqual(await asked(page), { ...asks("r1"), focus });
    assert.equal(await page.evaluate(() => document.querySelector(".dl-card") === window.card), true);
    await click(page);
    await left(page, 1, 100);
    assert.deepEqual(await answers(page), ["approve r1"]);
    await page.close();
  }
});

for (const [what, now] of [["and another device waits", ["r2"]], ["and nothing waits", []], ["for a newer one of the same device", ["r9"]]]) {
  test(`the dialog closes when its request goes away ${what}`, async () => {
    for (const held of [false, true]) {
      const page = await requests("r1");
      await underDialog(page, "r1");
      await over(page, button(page, "r1", "Approve"));
      await click(page);
      await page.waitForTimeout(800);
      if (held) await page.mouse.down();
      await page.evaluate((rs) => { window.pvMock.state.pending = rs; window.pvMock.emit("pairing"); }, now.map((id) => ({ ...request(id), ...(id === "r9" && { device_id: "tv-r1", device_name: "Device r1" }) })));
      await page.waitForSelector(".dl-card", { state: "detached" });
      const focus = () => page.evaluate(() => document.activeElement.outerHTML.slice(0, 60));
      if (!held) assert.match(await focus(), /^<h1/, "before the click");
      if (held) await page.mouse.up(); else await click(page);
      await page.waitForTimeout(200);
      assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll('[data-key^="pending:"]')].map((r) => r.dataset.key)), now.map((id) => `pending:${id}`));
      if (held) assert.match(await focus(), /^<h1/, "after the release");
      assert.equal(await asked(page), null);
      await page.keyboard.press("Enter");
      await page.waitForTimeout(100);
      assert.deepEqual(await answers(page), []);
      await page.close();
    }
  });
}

test("the dialog closes when its request expires and nothing says so", async () => {
  const { page } = await open("?page=tvs&state=idle");
  await page.evaluate((r) => { window.pvMock.state.pending = [r]; window.pvMock.emit("pairing"); }, { ...request("r1"), expires_in: 1 });
  await button(page, "r1", "Approve").waitFor();
  await button(page, "r1", "Approve").evaluate((b) => b.click());
  await page.evaluate(() => { window.pvMock.state.pending = []; });
  assert.deepEqual(await asked(page), asks("r1"));
  await page.waitForSelector(".dl-card", { state: "detached", timeout: 4000 });
  assert.deepEqual(await answers(page), []);
});

test("the dialog shows a long name in full", async () => {
  const page = await requests("r1");
  const name = "W".repeat(64);
  await page.evaluate((n) => { window.pvMock.state.pending[0].device_name = n; window.pvMock.emit("pairing"); }, name);
  await page.waitForFunction((n) => document.querySelector('[data-key="pending:r1"] h3').textContent === n, name);
  await button(page, "r1", "Approve").evaluate((b) => b.click());
  assert.equal((await asked(page)).title, `Approve ${name}?`);
  const [text, card] = await page.evaluate(() => {
    const r = document.createRange();
    r.selectNodeContents(document.querySelector(".dl-title"));
    return [r.getBoundingClientRect().right, document.querySelector(".dl-card").getBoundingClientRect().right];
  });
  assert.ok(text < card, `text to ${text}, dialog to ${card}`);
});

test("a press on a request that went away meanwhile opens nothing", async () => {
  const page = await requests("r1");
  await over(page, button(page, "r1", "Approve"));
  await page.mouse.down();
  await setPending(page, []);
  await page.waitForTimeout(400);
  assert.equal(await button(page, "r1", "Approve").count(), 1); // the page waits for the release
  await page.mouse.up();
  await left(page, 0, 100);
  assert.equal(await asked(page), null);
  assert.deepEqual(await answers(page), []);
});

test("the dialog's Approve takes a click up to its edges, but not where it just moved to", async () => {
  for (const edge of ["left", "right"]) {
    const page = await requests("r1");
    await button(page, "r1", "Approve").evaluate((b) => b.click());
    await page.waitForTimeout(1000);
    const b = await inDialog(page, "Approve").boundingBox();
    await page.mouse.move(edge === "left" ? b.x + 1 : b.x + b.width - 1, b.y + b.height / 2);
    await click(page);
    await page.waitForTimeout(200);
    assert.deepEqual(await answers(page), ["approve r1"], edge);
    await page.close();
  }
  const page = await requests("r1");
  await button(page, "r1", "Approve").evaluate((b) => b.click());
  await page.waitForTimeout(1000);
  const [c, a] = [await inDialog(page, "Cancel").boundingBox(), await inDialog(page, "Approve").boundingBox()];
  await over(page, inDialog(page, "Cancel"));
  // The window gets narrower: the dialog stays in its middle, Approve comes where Cancel was
  await page.setViewportSize({ width: Math.round(1280 - 2 * (a.x + a.width / 2 - c.x - c.width / 2)), height: 800 });
  await page.waitForTimeout(100);
  assert.equal(await page.evaluate(([x, y]) => document.elementFromPoint(x, y).textContent, [c.x + c.width / 2, c.y + c.height / 2]), "Approve");
  await click(page);
  await page.waitForTimeout(200);
  assert.deepEqual(await answers(page), []);
  assert.deepEqual(await asked(page), asks("r1"));
});

test("a tap or a double tap on Approve never answers its dialog", async () => {
  for (const gap of [null, 60, 150, 300, 500]) {
    const page = await requests("r1", "r2");
    await underDialog(page, "r1");
    const b = await button(page, "r1", "Approve").boundingBox();
    const c = await page.context().newCDPSession(page);
    await c.send("Emulation.setTouchEmulationEnabled", { enabled: true });
    const tap = async () => {
      await c.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: b.x + b.width / 2, y: b.y + b.height / 2, radiusX: 14, radiusY: 14 }] });
      await page.waitForTimeout(50);
      await c.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    };
    await tap();
    if (gap !== null) { await page.waitForTimeout(gap); await tap(); }
    await page.waitForTimeout(300);
    assert.deepEqual(await answers(page), [], `second tap after ${gap} ms`);
    assert.deepEqual(await asked(page), asks("r1"), `second tap after ${gap} ms`);
    await page.close();
  }
});
