import { test, after } from "node:test";
import assert from "node:assert/strict";
import { open, close } from "./harness.mjs";

after(close);

test("Sources opens on the mock with the house font and no page errors", async () => {
  const { page, errors } = await open("?page=sources");
  assert.equal(await page.textContent("main h1"), "Sources");
  assert.match(await page.evaluate(() => getComputedStyle(document.body).fontFamily), /^"Outfit Variable"/);
  assert.ok(await page.evaluate(() => document.fonts.check('16px "Outfit Variable"')));
  assert.deepEqual(errors, []);
});

test("a button that only dismisses is plain", async () => {
  const { page } = await open("?page=sources"); // streaming: the notice, a code request and a failing check
  const notice = page.locator("main .card.pad", { has: page.locator("h3", { hasText: "Displays match each device" }) });
  assert.equal(await notice.getByRole("button", { name: "OK" }).getAttribute("class"), "pv-btn small");
  for (const name of ["Enter code", "Open Health"])
    assert.match(await page.getByRole("button", { name }).getAttribute("class"), /\bprimary\b/, name);
  const s = (await open("?page=settings&scan=~/Downloads", { ready: 'main button:text-is("Install")' })).page;
  for (const name of ["Save", "Download", "Install"])
    assert.match(await s.getByRole("button", { name, exact: true }).first().getAttribute("class"), /\bprimary\b/, name);
});
