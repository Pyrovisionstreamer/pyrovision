import { test, after } from "node:test";
import assert from "node:assert/strict";
import { open, close, refreshes } from "./harness.mjs";

after(close);

test("the last update shows a local time", async () => {
  const { page, errors } = await open("?page=settings&scan=~/Downloads", { ready: "main summary.small" });
  const want = await page.evaluate(() => new Date("2026-10-22T16:24:05Z").toLocaleString());
  assert.equal(await page.textContent("main summary.small"), `Last update installed (${want})`);
  assert.deepEqual(errors, []);
});

test("the encryption key's fold is not inside the port and name card", async () => {
  const { page } = await open("?page=settings");
  assert.equal(await page.locator("main .card.pad:has(form) details").count(), 0);
  assert.equal(await page.locator('main .card.pad > details [aria-label="Reset the encryption key"]').count(), 1);
  // Right after that card, so "Advanced" still reads as the connection's
  assert.equal(await page.locator('main .card.pad:has(form) + .card.pad > details [aria-label="Reset the encryption key"]').count(), 1);
});

test("every Settings card but the key's fold has a title of its own", async () => {
  for (const [q, more] of [["", []], ["&drivers=off", ["Displays and controllers"]],
    ["&platform=windows&drivers=off", ["Displays and controllers"]], ["&platform=linux", []],
    ["&platform=linux-gnome", []], ["&platform=linux-kde", []]]) {
    const { page } = await open(`?page=settings&state=idle${q}`);
    assert.equal(await page.textContent("main .card.pad:has(> form) > h3"), "Connection");
    assert.equal(await page.textContent("main .card.pad:has(> label.check) > h3"), "Startup");
    const titles = await page.$$eval("main .card.pad", (cards) => cards
      .filter((c) => !c.parentElement.closest(".card") && c.dataset.key !== "link-key").map((c) => c.querySelector("h2, h3")?.firstChild.textContent.trim() ?? `none: ${c.textContent.slice(0, 40)}`));
    assert.deepEqual(titles.filter((t) => t.startsWith("none")), [], q);
    assert.equal(new Set(titles).size, titles.length, `${q}: ${titles}`);
    assert.deepEqual(titles.slice(0, 3 + more.length), ["Streaming", "Connection", "Pyrovision Engine", ...more], q);
  }
});

const RESET = '[aria-label="Reset the encryption key"]';

/** Settings with `n` encrypted devices beside one that isn't, and the reset's question open. */
async function asked(n) {
  const { page, errors } = await open("?page=settings&state=idle", { ready: "main details" });
  await page.waitForTimeout(500); // the start-up health run has ended
  await page.evaluate((count) => {
    const s = window.pvMock.state;
    const [one, plain] = s.devices;
    s.devices = [...Array.from({ length: count }, (_, i) => ({ ...one, device_id: `tv-${i + 1}` })), plain];
  }, n);
  await refreshes(page, 1);
  await page.evaluate((b) => { document.querySelector(b).closest("details").open = true; }, RESET);
  await page.click(RESET);
  await page.waitForSelector(".dl-card");
  return { page, errors };
}
const toastIs = (page, text) => page.waitForFunction((t) => { const el = document.getElementById("toast"); return el.classList.contains("show") && el.textContent === t; }, text, { timeout: 5000 });

test("the key reset counts the devices that must pair again", async () => {
  for (const [n, body, after] of [
    [1, "1 encrypted device has to be paired again before it can connect. Devices that aren't encrypted keep working.", "Key reset: 1 device has to pair again."],
    [3, "3 encrypted devices have to be paired again before they can connect. Devices that aren't encrypted keep working.", "Key reset: 3 devices have to pair again."],
  ]) {
    const { page, errors } = await asked(n);
    assert.equal(await page.textContent(".dl-body"), body);
    await page.click(".dl-btns .pv-btn.danger");
    await toastIs(page, after);
    await page.click("#toast.link");
    await page.waitForFunction(() => document.querySelector("main h1")?.textContent === "Devices");
    assert.deepEqual(errors, []);
  }
});

test("the key reset without an encrypted device sends nobody to Devices", async () => {
  const { page, errors } = await asked(0);
  assert.equal(await page.textContent(".dl-body"), "No paired device is encrypted, so all of them keep working.");
  await page.click(".dl-btns .pv-btn.danger");
  await toastIs(page, "Encryption key reset");
  assert.equal(await page.locator("#toast.link").count(), 0);
  assert.deepEqual(errors, []);
});

test("a key reset that failed says only why", async () => {
  const { page, errors } = await asked(1);
  await page.evaluate(() => window.pvMock.failNext("reset_link_identity", "The engine isn't answering."));
  await page.click(".dl-btns .pv-btn.danger");
  await page.waitForSelector("#toast.error.show");
  await refreshes(page, 1);
  assert.equal(await page.textContent("#toast"), "The engine isn't answering.");
  assert.deepEqual(errors, []);
});

test("a disabled Restart says why, while a stream runs", async () => {
  // 480 px: the window at 200 % zoom, where the buttons stand under the text
  for (const [q, id, width] of [["profiles", "restart-why-profiles", 1280], ["settings", "restart-why-engine", 1280], ["settings", "restart-why-engine", 480]]) {
    const { page } = await open(`?page=${q}`, { width });
    const button = page.locator(`main button[aria-describedby="${id}"]`);
    assert.equal(await page.textContent(`#${id}`), "End the stream to restart the engine.");
    assert.equal(await button.getAttribute("disabled"), "");
    // The stream ends while the page is open. No button moves sideways: a click may be on its way
    const lefts = () => page.evaluate(() => [...document.querySelectorAll("main .pv-btn")].filter((b) => /^(Stop|Restart)/.test(b.textContent)).map((b) => b.getBoundingClientRect().left));
    const before = await lefts();
    await page.evaluate(() => { Object.assign(window.pvMock.state.status, { streaming: false, session: null, sessions: [] }); window.pvMock.emit("sources"); });
    await page.waitForSelector(`#${id}`, { state: "detached" });
    assert.equal(await button.count(), 0);
    assert.ok(before.length);
    assert.deepEqual(await lefts(), before);
    const idle = (await open(`?page=${q}&state=idle`)).page;
    assert.equal(await idle.locator(`#${id}`).count(), 0);
    assert.equal(await idle.locator('main button:enabled', { hasText: /^Restart( engine)?$/ }).count(), 1);
  }
});
