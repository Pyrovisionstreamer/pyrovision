import { test, after } from "node:test";
import assert from "node:assert/strict";
import { open, close } from "./harness.mjs";

after(close);

test("a new code request leaves focus in the dialog", async () => {
  const { page, errors } = await open("?page=tvs&dialog=unpair", { ready: ".dl-card" });
  await page.waitForSelector('main [aria-label="Code"]');
  await page.evaluate(() => window.pvMock.addMoonlight({ id: "f".repeat(32), name: "Steam Deck",
    address: "192.0.2.61", asked_by: null, asked_by_why: null }));
  await page.waitForFunction(() => document.querySelectorAll('main [aria-label="Code"]').length === 2, null, { timeout: 6000 });
  const inCard = () => page.evaluate(() => !!document.activeElement?.closest(".dl-card"));
  assert.equal(await inCard(), true);
  for (let i = 0; i < 3; i++) await page.keyboard.press("Tab");
  assert.equal(await inCard(), true);
  assert.equal(await page.evaluate(() => document.getElementById("app").inert), true);
  await page.keyboard.press("Escape");
  assert.equal(await page.evaluate(() => document.getElementById("dialog-root").childElementCount), 0);
  assert.equal(await page.evaluate(() => document.getElementById("app").inert), false);
  assert.deepEqual(errors, []);
});

test("focus goes back to the button that opened the dialog, also inside a bigger dialog", async () => {
  const { page, errors } = await open("?page=tvs&state=idle");
  await page.waitForTimeout(800); // a click on Unpair counts from here (src/press.ts)
  await page.click("main .pv-btn.danger");
  await page.waitForSelector(".dl-card");
  await page.keyboard.press("Escape");
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "Unpair");
  assert.deepEqual(errors, []);
  const remove = await open("?page=settings&platform=linux&modal=remove", { ready: "#modal-root .modal-foot .danger:not([disabled])" });
  await remove.page.click("#modal-root .modal-foot .danger");
  await remove.page.waitForSelector(".dl-card");
  assert.equal(await remove.page.evaluate(() => document.getElementById("modal-root").inert), true);
  await remove.page.keyboard.press("Escape");
  assert.equal(await remove.page.evaluate(() => document.activeElement.matches("#modal-root .modal-foot .danger")), true);
  assert.deepEqual(remove.errors, []);
});

test("closing a bigger dialog gives focus back to its opener, or to the title", async () => {
  const { page, errors } = await open("?page=apps&state=idle");
  await page.waitForTimeout(500); // the start-up health run has ended
  const opener = await page.evaluateHandle(() => [...document.querySelectorAll("main button")].find((b) => b.textContent === "Add an app"));
  await opener.focus();
  await page.keyboard.press("Enter");
  await page.waitForSelector("#modal-root [data-autofocus]");
  await page.keyboard.press("Escape");
  assert.equal(await opener.evaluate((el) => document.activeElement === el), true);
  assert.deepEqual(errors, []);
  const direct = await open("?page=apps&state=idle&modal=new", { ready: "#modal-root .modal" });
  await direct.page.waitForTimeout(500);
  await direct.page.focus("#modal-root .editor-fields .pv-field");
  await direct.page.keyboard.press("Escape");
  assert.equal(await direct.page.evaluate(() => document.activeElement === document.querySelector("main h1")), true);
  assert.deepEqual(direct.errors, []);
});
