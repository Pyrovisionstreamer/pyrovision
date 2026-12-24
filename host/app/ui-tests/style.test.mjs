import { test, after } from "node:test";
import assert from "node:assert/strict";
import { open, close, styleOf, probe } from "./harness.mjs";

after(close);

const OFF = { "background-color": "rgb(42, 33, 48)", "background-image": "none", color: "rgb(154, 143, 158)",
  "border-top-color": "rgb(58, 47, 64)", opacity: "1", cursor: "default" };

/** `html` pinned over the page, outside the <main> a status render replaces */
const pin = (page, html) => page.evaluate((h) => {
  const box = document.createElement("div");
  box.style = "position:fixed;left:8px;top:8px;z-index:99";
  box.innerHTML = h;
  document.body.append(box);
}, html);

test("disabled plain, primary and danger buttons share one look", async () => {
  const { page } = await open("?page=profiles"); // streaming: Restart engine is disabled
  assert.deepEqual(await styleOf(page, "main .card.pad .pv-btn:disabled", Object.keys(OFF)), OFF);
  for (const off of ["disabled", 'aria-disabled="true"']) {
    for (const cls of ["pv-btn", "pv-btn primary", "pv-btn danger", "pv-btn small"])
      assert.deepEqual(await probe(page, `<button class="${cls}" data-probe ${off}>x</button>`, Object.keys(OFF)), OFF, `${cls} ${off}`);
  }
  assert.deepEqual(await styleOf(await driverOff(), "#driver-display-button", Object.keys(OFF)), OFF);
});

/** Settings while streaming: the drivers' buttons are off by aria-disabled */
const driverOff = async () => (await open("?page=settings&drivers=off", { ready: "#driver-display-button[aria-disabled]" })).page;

test("in forced colours a button off by aria-disabled looks as one off by disabled", async () => {
  const { page } = await open("?page=profiles");
  await page.emulateMedia({ forcedColors: "active" });
  const look = (attr) => probe(page, `<button class="pv-btn primary" data-probe ${attr}>x</button>`, ["color", "border-top-color"]);
  const [off, aria, on] = [await look("disabled"), await look('aria-disabled="true"'), await look("")];
  assert.deepEqual(aria, off);
  assert.notEqual(aria.color, on.color);
});

test("hover changes the edge of a plain button only while it is on", async () => {
  const { page, errors } = await open("?page=profiles&state=idle");
  for (const [html, edge] of [['<button class="pv-btn">x</button>', "rgb(90, 74, 99)"],
    ['<button class="pv-btn" disabled>x</button>', OFF["border-top-color"]],
    ['<button class="pv-btn primary" aria-disabled="true">x</button>', OFF["border-top-color"]],
    ['<button class="pv-btn primary" disabled>x</button>', OFF["border-top-color"]],
    ['<button class="pv-btn primary">x</button>', "rgba(0, 0, 0, 0)"]]) {
    await pin(page, html.replace("<button", '<button id="pinned"'));
    await page.hover("#pinned", { force: true });
    assert.equal(await page.evaluate(() => document.querySelector("#pinned").matches(":hover")), true, html);
    assert.equal((await styleOf(page, "#pinned", ["border-top-color"]))["border-top-color"], edge, html);
    await page.evaluate(() => document.querySelector("#pinned").parentElement.remove());
  }
  assert.deepEqual(errors, []);
});

test("buttons answer hover and press without moving", async () => {
  const { page, errors } = await open("?page=apps&state=idle");
  const HOVER = "brightness(1.06)", PRESS = "brightness(0.85)";
  // A disabled button answers neither. Nothing may move: a press that shifts a button moves its
  // edge from under the pointer, and a marked button takes no click until it has been still
  for (const [html, hover, press] of [['<button class="pv-btn primary">x</button>', HOVER, PRESS],
    ['<button class="pv-btn">x</button>', "none", PRESS], ['<button class="pv-btn danger small">x</button>', "none", PRESS],
    ['<button class="pv-seg">x</button>', "none", PRESS],
    ['<button class="pv-btn primary" disabled>x</button>', "none", "none"],
    ['<button class="pv-btn primary" aria-disabled="true">x</button>', "none", "none"]]) {
    await pin(page, html.replace("<button", '<button id="pinned"'));
    const at = () => page.evaluate(() => {
      const el = document.querySelector("#pinned"), cs = getComputedStyle(el), { x, y, width, height } = el.getBoundingClientRect();
      return { filter: cs.filter, transition: cs.transitionDuration, box: [x, y, width, height] };
    });
    const rest = await at();
    assert.equal(rest.filter, "none", html);
    await page.hover("#pinned", { force: true });
    assert.deepEqual(await at(), { ...rest, filter: hover }, `${html} under the pointer`);
    await page.mouse.down();
    assert.deepEqual(await at(), { ...rest, filter: press }, `${html} pressed`);
    await page.mouse.up();
    assert.equal((await at()).filter, hover, `${html} let go`);
    await page.evaluate(() => document.querySelector("#pinned").parentElement.remove());
  }
  // Space presses too, and the pointer is elsewhere
  await pin(page, '<button class="pv-btn" id="pinned" style="margin-top:200px">x</button>');
  await page.focus("#pinned");
  await page.keyboard.down("Space");
  assert.equal((await styleOf(page, "#pinned", ["filter"])).filter, PRESS);
  await page.keyboard.up("Space");
  assert.deepEqual(errors, []);
});

test("an icon button takes a click 4 px outside its box", async () => {
  const { page, errors } = await open("?page=apps&state=idle", { ready: 'main .pv-icon[aria-label^="Edit "]' });
  const box = await page.locator('main .pv-icon[aria-label^="Edit "]').first().boundingBox();
  await page.mouse.click(box.x + box.width + 3.5, box.y + box.height / 2);
  await page.waitForSelector(".modal");
  assert.deepEqual(errors, []);
});

test("no icon button's click area covers another control", async () => {
  for (const [q, width] of [["?page=apps&state=idle", 1280], ["?page=apps&state=idle", 720], ["?page=sources&state=idle", 1280], ["?page=sources&state=idle", 720]]) {
    const { page } = await open(q, { width, ready: "main .pv-icon" });
    const taken = await page.evaluate(() => [...document.querySelectorAll("main :is(button, input, a)")].flatMap((el) => {
      el.scrollIntoView({ block: "center" });
      const r = el.getBoundingClientRect(), mid = [r.left + r.width / 2, r.top + r.height / 2];
      return [[r.left + 1, mid[1]], [r.right - 1, mid[1]], [mid[0], r.top + 1], [mid[0], r.bottom - 1]]
        .filter(([x, y]) => !el.contains(document.elementFromPoint(x, y))).map(() => el.ariaLabel ?? el.textContent);
    }));
    assert.deepEqual(taken, [], `${q} ${width}`);
  }
});

test("small buttons are 32 px; the main button is as tall as the others", async () => {
  const { page } = await open("?page=tvs&state=idle");
  const height = async (cls) => (await probe(page, `<button class="${cls}" data-probe>Pair</button>`, ["height"])).height;
  assert.equal(await height("pv-btn small"), "32px");
  assert.equal(await height("pv-btn small primary"), "32px");
  assert.equal(await height("pv-btn primary"), await height("pv-btn"));
});

test("meta text is 13 px and rows and dialogs use the house corners", async () => {
  const { page } = await open("?page=sources");
  for (const html of ['<button class="pv-nav"><span class="badge" data-probe>3</span></button>',
    '<pre class="cmd" data-probe>ls</pre>', '<div class="app-cmd" data-probe>ls</div>', '<span class="overline" data-probe>Steam</span>'])
    assert.equal((await probe(page, html, ["font-size"]))["font-size"], "13px", html);
  for (const [html, r] of [['<div class="list-item" data-probe></div>', "12px"], ['<div class="empty" data-probe></div>', "12px"],
    ['<div class="modal" data-probe></div>', "20px"]])
    assert.equal((await probe(page, html, ["border-top-left-radius"]))["border-top-left-radius"], r, html);
});

test("no text on any page is under 13 px", async () => {
  for (const q of ["?page=sources", "?page=apps", "?page=profiles", "?page=tvs", "?page=health", "?page=settings&drivers=off",
    "?page=apps&modal=steam", "?page=apps&modal=editor&test=1", "?page=settings&platform=linux&modal=remove&step=done"]) {
    const { page } = await open(q);
    const small = await page.evaluate(() => [...document.querySelectorAll("body *")]
      .filter((el) => [...el.childNodes].some((n) => n.nodeType === 3 && n.data.trim()) && el.getClientRects().length)
      .filter((el) => parseFloat(getComputedStyle(el).fontSize) < 13).map((el) => `${el.className}: ${el.textContent}`));
    assert.deepEqual(small, [], q);
  }
});

const FOCUSED = { "outline-style": "solid", "outline-color": "rgb(185, 162, 255)", "outline-offset": "2px" };

test("a focused field shows a lilac line outside its edge", async () => {
  const { page } = await open("?page=settings&state=idle");
  for (const [html, edge] of [['<input class="pv-field" id="pinned">', "rgb(185, 162, 255)"], ['<input class="pv-input" id="pinned">', "rgb(185, 162, 255)"],
    ['<select class="pv-select" id="pinned"><option>x</option></select>', "rgb(185, 162, 255)"],
    ['<input class="pv-field" id="pinned" aria-invalid="true">', "rgb(255, 107, 122)"]]) {
    await pin(page, html);
    await page.focus("#pinned");
    const want = { ...FOCUSED, "border-top-color": edge };
    assert.deepEqual(await styleOf(page, "#pinned", Object.keys(want)), want, html);
    await page.evaluate(() => document.querySelector("#pinned").parentElement.remove());
  }
  await page.focus('input[name="port"]');
  assert.deepEqual(await styleOf(page, 'input[name="port"]', Object.keys(FOCUSED)), FOCUSED);
  // The computed width is snapped to whole pixels, so it is read from the rule. By cssText: a
  // shorthand with a var() in it reads as empty by its long names
  const rule = await page.evaluate(() => [...document.styleSheets].flatMap((s) => [...s.cssRules])
    .find((r) => r.selectorText?.includes(".pv-field:focus-visible"))?.style.cssText);
  assert.match(rule, /outline: 1\.5px solid/);
});

test("a dialog doesn't cut the line around its fields", async () => {
  const { page } = await open("?page=apps&modal=editor", { width: 720, height: 560, ready: ".modal-body .pv-field" });
  for (const field of await page.locator(".modal-body .editor-fields .pv-field").all()) {
    await field.focus();
    const room = await field.evaluate((el) => {
      const cs = getComputedStyle(el), f = el.getBoundingClientRect(), b = el.closest(".modal-body").getBoundingClientRect();
      return { style: cs.outlineStyle, right: b.right - f.right };
    });
    assert.equal(room.style, "solid");
    assert.ok(room.right >= 3.5, `${room.right} px beside the field, the line needs 3.5`);
  }
});

test("a field at the end of a scrolled dialog keeps the whole line around it", async () => {
  const { page } = await open("?page=apps&modal=editor", { width: 720, height: 560, ready: ".modal-body .pv-field" });
  await page.evaluate(() => { document.querySelector(".modal-body details").open = true; });
  await page.focus(".modal-body .pv-field");
  let scrolled = 0;
  for (let i = 0; i < 24; i++) {
    await page.keyboard.press("Tab");
    const at = await page.evaluate(() => {
      const f = document.activeElement, body = f.closest(".modal-body");
      if (!body || !f.matches(".pv-field, .pv-select")) return null;
      const a = f.getBoundingClientRect(), b = body.getBoundingClientRect();
      return { name: f.closest(".field")?.innerText.slice(0, 24), room: Math.min(a.top - b.top, b.bottom - a.bottom), scrolled: body.scrollTop };
    });
    if (!at) continue;
    scrolled = Math.max(scrolled, at.scrolled);
    assert.ok(at.room >= 3.5, `${at.name}: ${at.room} px, the line needs 3.5`);
  }
  assert.ok(scrolled > 0, "the dialog never scrolled");
});

test("field edges use the field edge token, at 3:1 on a card and in a dialog", async () => {
  const { page } = await open("?page=settings");
  const EDGE = "rgb(111, 100, 116)";
  assert.equal((await styleOf(page, 'input[name="name"]', ["border-top-color"]))["border-top-color"], EDGE);
  assert.equal((await probe(page, '<select class="pv-select" data-probe></select>', ["border-top-color"]))["border-top-color"], EDGE);
  // check_tokens.py rates only the tokens shared with the TV, so the ratio is computed here (WCAG 2.x)
  const lum = (rgb) => rgb.match(/\d+/g).map((c) => (c /= 255) <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)
    .reduce((sum, c, i) => sum + c * [0.2126, 0.7152, 0.0722][i], 0);
  for (const cls of ["pv-field", "card", "modal"]) {
    const ground = (await probe(page, `<div class="${cls}" data-probe></div>`, ["background-color"]))["background-color"];
    const ratio = (lum(EDGE) + 0.05) / (lum(ground) + 0.05);
    assert.ok(ratio >= 3, `${ratio.toFixed(2)} on .${cls} ${ground}`);
  }
});

test("the narrow menu is one row with every item in view", async () => {
  // 705: the smallest window with a 15 px scroll bar beside the page. 640 and 360: 1280 and 720 at
  // 200 % zoom, where the row may wrap but no item may leave the view
  for (const width of [720, 705, 640, 360]) {
    const { page } = await open("?page=settings", { width, height: 560 });
    // They come with the first status, the waiting devices and the health check
    await page.waitForFunction(() => document.querySelectorAll("nav.nav .badge").length === 3);
    // Two of them with two digits
    await page.evaluate(() => [...document.querySelectorAll("nav.nav .badge")].slice(0, 2).forEach((b) => { b.textContent = "12"; }));
    const m = await page.evaluate(() => {
      const nav = document.querySelector("nav.nav"), items = [...nav.querySelectorAll(".pv-nav")].map((b) => b.getBoundingClientRect());
      return { rows: new Set(items.map((r) => Math.round(r.top))).size,
        right: Math.max(...items.map((r) => r.right)), scroll: nav.scrollWidth, client: nav.clientWidth };
    });
    if (width >= 705) assert.equal(m.rows, 1, `${width} px`);
    assert.ok(m.scroll <= m.client && m.right <= width, `${width} px: ${JSON.stringify(m)}`);
  }
});

test("reduced motion stops the tile lift", async () => {
  for (const [reducedMotion, still] of [["reduce", true], ["no-preference", false]]) {
    const { page, errors } = await open("?page=sources&state=idle", { reducedMotion, ready: "main .pv-tile" });
    await page.hover("main .pv-tile");
    const at = await styleOf(page, "main .pv-tile:hover", ["transition-duration", "transform", "border-top-color"]);
    assert.equal(at["transition-duration"] === "0s", still, reducedMotion);
    if (still) assert.deepEqual([at.transform, at["border-top-color"]], ["none", "rgb(90, 74, 99)"]);
    else await page.waitForFunction(() => getComputedStyle(document.querySelector("main .pv-tile:hover")).transform === "matrix(1, 0, 0, 1, 0, -2)");
    assert.deepEqual(errors, []);
  }
});

test("the latency number is plain green", async () => {
  const { page } = await open("?page=sources", { ready: "main .lat-total .n" });
  assert.deepEqual(await styleOf(page, "main .lat-total .n", ["color", "background-image", "animation-name"]),
    { color: "rgb(124, 245, 168)", "background-image": "none", "animation-name": "none" });
});

// source-text: a token and the literal it replaces compute to the same colour, so only the
// declared value in the style sheet tells them apart
test("no colour or font literal outside :root", async () => {
  const { page } = await open("?page=sources");
  const { bad, read } = await page.evaluate(() => {
    const bad = [];
    let read = 0;
    const walk = (rules) => { for (const r of rules) {
      // cssText: a shorthand with a var() in it reads as empty by its long names
      if (r instanceof CSSStyleRule && r.selectorText !== ":root") for (const d of r.style.cssText.split(";").map((x) => x.trim()).filter(Boolean)) {
        read++;
        const [, name, value] = d.match(/^([\w-]+):\s*(.*)$/s);
        if (/#[0-9a-f]{3,8}\b|\b(rgb|hsl|hwb|lab|lch|oklab|oklch|color)a?\(/i.test(value)
          || (/^font(-family)?$/.test(name) && !/var\(|^inherit$/.test(value))) bad.push(`${r.selectorText} { ${d} }`);
      }
      if (r.cssRules) walk(r.cssRules);
    } };
    for (const s of document.styleSheets) walk(s.cssRules);
    return { bad, read };
  });
  assert.deepEqual(bad, []);
  assert.ok(read > 300, `${read} declarations read`);
});
