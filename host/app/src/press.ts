// A press on a button that lets a device in or takes one away counts only for the device whose
// button has been there for a moment. Rows move by themselves (a request is answered, expires or
// arrives), so another device's button can come under the pointer just before a press or between
// two clicks.
//
// `data-press` marks such a button and names its action and device ("approve:<request id>").
// A pointer's click on it counts when
// - no click of the same sequence counted before: the second click of a double click never
//   reaches the next row, and a click after a dropped one gets its own chance;
// - this same button was at that point for SETTLE_MS before the press. The press is as old as its
//   event says, and a move counts from when it was painted: a busy page handles presses late.
//   The frames must run on for that long: a gap in them before it is over starts it again;
// - or, for a touch beside the button that the browser gave to it, the button didn't move at all.
// A key or a screen reader presses the button it is on, wherever that has moved to.
//
// So a click never reaches a button that came under the pointer less than SETTLE_MS of painted
// page ago. That says nothing about the user: a page can be painted without anyone seeing it.
// Approve therefore takes a second press, in a dialog that names the device and its code
// (approvePairing in main.ts). The dialog's Approve is marked and waits like the others.

export const SETTLE_MS = 600;
/** How old a press's own time may be. A time outside that is wrong (WebKitGTK before 2.50 gives 0
 *  after 50 days of uptime), and the press is judged by when it is handled. */
const KEEP_MS = 10_000;
/** Frames further apart than this: the window may not have been in view between them. */
const GAP_MS = 250;

/** Where the marked buttons are, from `at` (Infinity: not known to be painted) until the next
 *  layout. `noted`: when they got there. */
interface Layout { noted: number; at: number; places: Map<string, DOMRect> }
const app = document.getElementById("app")!;
let layouts: Layout[] = [{ noted: performance.now(), at: performance.now(), places: new Map() }];
/** Frames are being followed until they have run for SETTLE_MS on the last layout. */
let watching = false;
let lastFrame = 0;
let pressed: { name: string; settled: boolean } | null = null;
/** A click of the current sequence did something, here or on an unmarked button. */
let counted = false;

const marked = (e: Event) => (e.target instanceof Element ? e.target.closest<HTMLElement>("[data-press]") : null);

function watch() {
  watching = true;
  requestAnimationFrame(() => {
    const now = performance.now();
    const last = layouts[layouts.length - 1];
    if (now - lastFrame > GAP_MS) forget();
    if (last.at === Infinity) last.at = now;
    lastFrame = now;
    if (now - last.at < SETTLE_MS) watch();
    else watching = false;
  });
}

/** The frames stopped: nobody may have seen the layouts that hadn't had their time by then. */
function forget() {
  layouts.forEach((l, i) => { if (i > 0 && lastFrame - l.at < SETTLE_MS) l.at = Infinity; });
}
function forgetUnseen() {
  if (watching && performance.now() - lastFrame > GAP_MS) forget();
}

function noteLayout() {
  const places = new Map<string, DOMRect>();
  // A dialog covers the page's: they come back when it closes
  const within = document.body.classList.contains("dialog-open") ? "#dialog-root" : "#app";
  for (const el of document.querySelectorAll<HTMLElement>(`${within} [data-press]`)) places.set(el.dataset.press!, el.getBoundingClientRect());
  const last = layouts[layouts.length - 1];
  if (!places.size && !last.places.size) return;
  // One that was never painted was never seen: this one takes its place. A covered window may
  // paint nothing for hours
  if (last.at === Infinity) { last.places = places; return; }
  forgetUnseen();
  layouts.push({ noted: performance.now(), at: Infinity, places });
  const old = performance.now() - KEEP_MS - SETTLE_MS;
  layouts = since(old).filter((l, i, all) => l.at !== Infinity || i === all.length - 1 || all[i + 1].noted > old);
  if (!watching) watch();
}

/** The layout in force at `time` and all after it. */
function since(time: number): Layout[] {
  let i = layouts.length - 1;
  while (i > 0 && layouts[i].at > time) i--;
  return layouts.slice(i);
}

function wasThere(el: HTMLElement, e: PointerEvent): boolean {
  noteLayout();
  forgetUnseen();
  const age = performance.now() - e.timeStamp;
  const from = performance.now() - (age > 0 && age < KEEP_MS ? age : 0) - SETTLE_MS;
  const now = el.getBoundingClientRect();
  const { clientX: x, clientY: y } = e;
  const on = (r: DOMRect) => x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
  const unmoved = (r: DOMRect) => r.left === now.left && r.right === now.right && r.top === now.top && r.bottom === now.bottom;
  const same = on(now) ? on : unmoved;
  return layouts[0].at <= from && since(from).every(({ places }) => {
    const r = places.get(el.dataset.press!);
    return r !== undefined && same(r);
  });
}

const changes = new MutationObserver(noteLayout);
changes.observe(app, { subtree: true, childList: true, attributes: true, characterData: true });
changes.observe(document.body, { attributeFilter: ["class"] });
window.addEventListener("scroll", noteLayout, { capture: true, passive: true });
window.addEventListener("resize", noteLayout);
// A dialog's buttons grow into their places
window.addEventListener("animationend", noteLayout);

document.addEventListener("pointerdown", (e) => {
  const el = marked(e);
  pressed = el && { name: el.dataset.press!, settled: wasThere(el, e) };
}, true);

document.addEventListener("click", (e) => {
  // detail 0: a key or a screen reader
  if (e.detail === 0) return;
  if (e.detail === 1) counted = false;
  const name = marked(e)?.dataset.press;
  if (name === undefined || (!counted && pressed?.name === name && pressed.settled)) {
    counted = true;
    return;
  }
  e.preventDefault();
  e.stopImmediatePropagation();
}, true);

// Holding Enter clicks a button again and again
document.addEventListener("keydown", (e) => {
  if (e.repeat && e.key === "Enter" && marked(e)) e.preventDefault();
}, true);
