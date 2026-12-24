import { test, after } from "node:test";
import assert from "node:assert/strict";
import { open, close, styleOf } from "./harness.mjs";

after(close);

const SAVE = ".modal-foot .pv-btn.primary";

test("the editor shows a save error at the field", async () => {
  const { page, errors } = await open("?page=apps&modal=new", { ready: ".modal" });
  await page.click(SAVE);
  await page.waitForSelector("#editor-error");
  assert.equal(await page.textContent("#editor-error"), "The name must be 1 to 60 characters");
  const bad = '.modal input[aria-invalid="true"]';
  assert.equal(await page.getAttribute(bad, "aria-describedby"), "editor-error");
  assert.equal((await styleOf(page, bad, ["border-top-color"]))["border-top-color"], "rgb(255, 107, 122)");
  assert.equal(await page.locator("#toast.error.show").count(), 0);
  await page.fill(bad, "Kodi");
  await page.click(SAVE);
  await page.waitForFunction(() => document.querySelector("#editor-error")?.textContent === "The command is empty");
  assert.equal(await page.evaluate(() => document.activeElement.matches('.modal input[aria-invalid="true"]')), true);
  assert.deepEqual(errors, []);
});

test("a save error of no one field is in view, with the open fold and Save as they were", async () => {
  const { page, errors } = await open("?page=apps&modal=new", { height: 560, ready: ".modal" });
  await page.fill(".editor-fields label:nth-child(1) input", "Kodi");
  await page.fill(".editor-fields label:nth-child(2) input", "kodi");
  await page.click(".modal summary");
  await page.evaluate(() => window.pvMock.failNext("add_app", "The start timeout must be 5 to 300 seconds"));
  await page.focus(SAVE);
  await page.keyboard.press("Enter");
  await page.waitForSelector("#editor-error");
  assert.equal(await page.locator('.modal [aria-invalid="true"]').count(), 0);
  assert.equal(await page.evaluate(() => document.querySelector(".modal details").open), true);
  assert.equal(await page.evaluate((s) => document.activeElement === document.querySelector(s), SAVE), true);
  assert.equal(await page.evaluate(() => {
    const e = document.querySelector("#editor-error").getBoundingClientRect(), b = document.querySelector(".modal-body").getBoundingClientRect();
    return e.top >= b.top && e.bottom <= b.bottom + 1;
  }), true);
  await page.keyboard.press("Enter");
  await page.waitForSelector(".modal", { state: "detached" });
  assert.deepEqual(errors, []);
});

test("a save that fails after the editor closed is said in the toast", async () => {
  const { page, errors } = await open("?page=apps&modal=new", { ready: ".modal" });
  await page.evaluate((s) => {
    document.querySelector(s).click();
    document.querySelector('.modal [aria-label="Close"]').click();
  }, SAVE);
  await page.waitForSelector("#toast.error.show");
  assert.equal(await page.textContent("#toast"), "The name must be 1 to 60 characters");
  assert.equal(await page.locator(".modal").count(), 0);
  assert.deepEqual(errors, []);
});

const appNames = (page) => page.evaluate(() => window.pvMock.state.sources.apps.map((a) => a.name));
// Its text too: a waiting device has a toast of its own
const toastSays = (page, text) => page.waitForFunction((t) => document.querySelector("#toast.show")?.textContent === t, text);
const callsOf = (page, re) => page.evaluate((r) => window.pvMock.calls.filter((c) => new RegExp(r).test(c)), re);
const fillKodi = async (page) => {
  await page.fill(".editor-fields label:nth-child(1) input", "Kodi");
  await page.fill(".editor-fields label:nth-child(2) input", "kodi");
};

test("an app whose icon failed is added once", async () => {
  const { page, errors } = await open("?page=apps&modal=picker", { ready: ".picker-item" });
  await page.click(".picker-item");
  await page.waitForSelector(SAVE);
  const before = (await appNames(page)).length;
  await page.evaluate(() => window.pvMock.failNext("set_app_icon_file", "The icon must be a PNG or a JPEG"));
  await page.click(SAVE);
  await page.waitForSelector("#editor-error");
  assert.equal(await page.textContent(SAVE), "Save");
  await page.click(SAVE);
  await page.waitForSelector(".modal", { state: "detached" });
  assert.equal((await appNames(page)).length, before + 1);
  assert.deepEqual(await callsOf(page, "^(add|update)_app$"), ["add_app", "update_app"]);
  assert.deepEqual(errors, []);
});

test("a double click on Add app adds it once", async () => {
  const { page, errors } = await open("?page=apps&modal=new", { ready: ".modal" });
  await fillKodi(page);
  await page.evaluate((s) => { const b = document.querySelector(s); b.click(); b.click(); }, SAVE);
  await page.waitForSelector(".modal", { state: "detached" });
  await page.waitForTimeout(200);
  assert.deepEqual(await callsOf(page, "^add_app$"), ["add_app"]);
  assert.equal((await appNames(page)).filter((n) => n === "Kodi").length, 1);
  assert.deepEqual(errors, []);
});

for (const fails of [false, true]) {
  test(`a save that ${fails ? "fails" : "ends"} after its editor closed leaves another app's editor alone`, async () => {
    const { page, errors } = await open("?page=apps&modal=new", { ready: ".modal" });
    await fillKodi(page);
    if (fails) await page.evaluate(() => window.pvMock.failNext("add_app", "The command is empty"));
    await page.evaluate((s) => {
      document.querySelector(s).click();
      document.querySelector('.modal [aria-label="Close"]').click();
      [...document.querySelectorAll("main button")].find((b) => /edit/i.test(b.getAttribute("aria-label") ?? b.title)).click();
      const name = document.querySelector(".editor-fields input");
      name.value = "Typed";
      name.dispatchEvent(new Event("input"));
    }, SAVE);
    await toastSays(page, fails ? "The command is empty" : "Kodi added to the TV's Apps");
    await page.waitForTimeout(200);
    assert.equal(await page.inputValue(".editor-fields label:nth-child(1) input"), "Typed");
    assert.equal(await page.isEnabled(SAVE), true);
    await page.click(SAVE);
    await page.waitForSelector(".modal", { state: "detached" });
    assert.equal((await appNames(page)).includes("Typed"), true);
    assert.deepEqual(errors, []);
  });
}

test("an editor set aside during a save that works doesn't come back", async () => {
  const { page, errors } = await open("?page=apps&modal=new", { ready: ".modal" });
  await fillKodi(page);
  await page.evaluate((s) => {
    document.querySelector(s).click();
    window.pvMock.emit({ type: "open_page", page: "settings" });
  }, SAVE);
  await toastSays(page, "Kodi added to the TV's Apps");
  await page.evaluate(() => window.pvMock.emit({ type: "open_page", page: "apps" }));
  await page.waitForTimeout(200);
  assert.equal(await page.locator(".modal").count(), 0);
  assert.equal((await appNames(page)).filter((n) => n === "Kodi").length, 1);
  assert.deepEqual(errors, []);
});

test("the picker sets prose in Outfit and commands in mono", async () => {
  const lines = (page) => page.evaluate(() => // in one step: a redraw in between leaves elements without a style
    [...document.querySelectorAll(".picker-item .small.muted")].map((e) => [e.textContent, getComputedStyle(e).fontFamily]));
  const { page, errors } = await open("?page=apps&modal=steam", { ready: ".picker-item" });
  const steam = await lines(page);
  assert.match(steam.find(([t]) => t.startsWith("Steam's TV mode"))[1], /^"Outfit Variable"/);
  assert.match(steam.find(([t]) => t.startsWith("Steam game"))[1], /^ui-monospace/);
  const installed = await lines((await open("?page=apps&modal=picker", { ready: ".picker-item" })).page);
  assert.match(installed[0][1], /^ui-monospace/);
  assert.deepEqual(errors, []);
});

const editApp = (page) => page.getByRole("button", { name: "Edit app" });

test("Edit app opens the app that didn't start", async () => {
  for (const from of ["sources", "apps"]) {
    const { page, errors } = await open(`?page=${from}&state=launch-failed`);
    await editApp(page).focus();
    await page.keyboard.press("Enter");
    await page.waitForSelector(".modal h2");
    assert.equal(await page.textContent(".modal h2"), "Edit RetroArch");
    assert.equal(await page.textContent("main h1"), "Apps");
    await page.keyboard.press("Escape");
    await page.waitForSelector(".modal", { state: "detached" });
    // From Sources its button is gone with the page, so the title takes the focus
    assert.equal(await page.evaluate(() => document.activeElement.textContent), from === "apps" ? "Edit app" : "Apps");
    assert.deepEqual(errors, []);
  }
});

test("Edit app brings back an edit that was set aside", async () => {
  const { page, errors } = await open("?page=apps&state=launch-failed");
  await page.locator('main [data-act="edit"]').first().click();
  await page.waitForSelector(".modal h2");
  const title = await page.textContent(".modal h2");
  assert.notEqual(title, "Edit RetroArch");
  // As the pairing toast and the tray do
  await page.evaluate(() => window.pvMock.emit({ type: "open_page", page: "sources" }));
  await page.waitForSelector(".modal", { state: "detached" });
  await editApp(page).click();
  await page.waitForSelector(".modal h2");
  assert.equal(await page.textContent(".modal h2"), title);
  assert.deepEqual(errors, []);
});

test("Edit app is only there for a failed launch of an app that still exists", async () => {
  const { page: starting } = await open("?page=sources&state=launching", { ready: '[data-key="launch"]' });
  assert.equal(await editApp(starting).count(), 0);
  const { page, errors } = await open("?page=sources&state=launch-failed");
  assert.equal(await editApp(page).count(), 1);
  await page.evaluate(() => {
    const { sources, status } = window.pvMock.state;
    sources.apps = sources.apps.filter((a) => a.id !== status.launch.app_id);
    window.pvMock.emit("sources");
  });
  await editApp(page).waitFor({ state: "detached" });
  assert.equal(await page.locator('[data-key="launch"]').count(), 1);
  assert.deepEqual(errors, []);
});
