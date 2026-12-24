import { test, after } from "node:test";
import assert from "node:assert/strict";
import { open, close, refreshes } from "./harness.mjs";

after(close);

test("the mock records calls and fails once on request", async () => {
  const { page, errors } = await open("?page=tvs&state=idle");
  assert.ok(await page.evaluate(() => window.pvMock.calls.includes("get_state")));
  await page.evaluate(() => window.pvMock.failNext("unpair_device", "The engine isn't answering."));
  await page.waitForTimeout(800); // a click on Unpair counts from here (src/press.ts)
  await page.click("main section:last-of-type .pv-btn.danger");
  await page.click(".dl-btns .pv-btn.danger");
  assert.equal(await (await page.waitForSelector("main section:last-of-type .list-item > .grow > [role=alert]")).textContent(), "The engine isn't answering.");
  assert.deepEqual(errors, []);
});

test("installing from a scanned folder reaches start_update", async () => {
  const { page, errors } = await open("?page=settings&scan=~/Downloads&install=1");
  await page.waitForFunction(() => window.pvMock.calls.includes("start_update"), null, { timeout: 5000 });
  assert.doesNotMatch((await page.textContent("#toast")) ?? "", /Cannot read properties/);
  assert.deepEqual(errors, []);
});

test("refreshes renders the page through both paths", async () => {
  const { page, errors } = await open("?page=sources");
  await page.waitForTimeout(500); // the start-up health run has ended
  const before = await page.textContent(".lat-total .n");
  await page.evaluate(() => {
    const m = window.pvMock;
    m.state.status.latency_ms.host_avg += 50;
    m.state.sources.displays[0].name = "Den screen";
    // The status event draws before the sources event asks for the rest
    m.calls.push = function (cmd) {
      if (cmd === "get_state") window.atAsk ??= [document.querySelector(".lat-total .n").textContent, document.querySelector("main").textContent.includes("Den screen")];
      return Array.prototype.push.call(this, cmd);
    };
  });
  await refreshes(page, 1);
  const after = await page.textContent(".lat-total .n");
  assert.notEqual(after, before);
  assert.deepEqual(await page.evaluate(() => window.atAsk), [after, false], "the status event draws the status, and only it");
  assert.match(await page.textContent("main"), /Den screen/, "the sources event brings the rest");
  assert.deepEqual(errors, []);
});
