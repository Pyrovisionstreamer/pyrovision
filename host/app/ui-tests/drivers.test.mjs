import { test, after } from "node:test";
import assert from "node:assert/strict";
import { open, close, refreshes } from "./harness.mjs";

after(close);

const BUTTON = "#driver-display-button";
const word = (page, text) => page.waitForFunction((t) => document.querySelector("#driver-display .state")?.textContent === t, text);
const focusedId = (page) => page.evaluate(() => document.activeElement.id);

test("a driver's button keeps the focus while the change runs", async () => {
  for (const key of ["Enter", "Space"]) {
    const { page, errors } = await open("?page=settings&state=idle&drivers=off", { ready: BUTTON });
    const button = await page.evaluateHandle((s) => document.querySelector(s), BUTTON);
    await button.focus();
    await page.keyboard.press(key);
    for (const [state, label] of [["Turning on…", "Turn on"], ["On", "Turn off"]]) {
      await word(page, state);
      await refreshes(page, 2);
      assert.equal(await button.evaluate((el) => el.isConnected && document.activeElement === el), true, `${key}: ${state}`);
      assert.equal(await button.textContent(), label);
    }
    assert.deepEqual(errors, []);
  }
});

test("a driver's row takes the focus when its button goes away", async () => {
  const { page, errors } = await open("?page=settings&state=idle&drivers=off&driverend=restart", { ready: BUTTON });
  await page.focus(BUTTON);
  await page.keyboard.press("Enter");
  await word(page, "Restart needed");
  await refreshes(page, 2);
  assert.equal(await page.locator(BUTTON).count(), 0);
  assert.equal(await focusedId(page), "driver-display");
  assert.deepEqual(errors, []);
});

test("Sources shows the driver rows only until a device is paired", async () => {
  for (const [q, n] of [["&devices=none", 1], ["", 0]]) {
    const { page } = await open(`?page=sources&drivers=off${q}`);
    assert.equal(await page.locator('main [data-key="drivers"]').count(), n, q);
  }
});
