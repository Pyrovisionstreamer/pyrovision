// A press on a button that lets a device in or takes one away counts only for the device the
// user saw there. Rows move by themselves (a request is answered, expires or arrives), so another
// device's button can come under the pointer just before a press or between two clicks.
//
// `data-press` marks such a button and names its action and device ("approve:<request id>").
// A pointer's click on it counts when
// - it is the first of its click sequence: the second click of a double click never does;
// - this same button was at that point for SETTLE_MS before the press.
// A key or a screen reader presses the button it is on, wherever that has moved to.

const SETTLE_MS = 600;

/** Where the marked buttons are, from `at` until the next layout. */
interface Layout { at: number; places: Map<string, DOMRect> }
const app = document.getElementById("app")!;
let layouts: Layout[] = [{ at: performance.now(), places: new Map() }];
let pressed: { name: string; settled: boolean } | null = null;

const marked = (e: Event) => (e.target instanceof Element ? e.target.closest<HTMLElement>("[data-press]") : null);

function noteLayout() {
  const places = new Map<string, DOMRect>();
  // A dialog covers them: they come back when it closes
  if (!document.body.classList.contains("dialog-open")) for (const el of app.querySelectorAll<HTMLElement>("[data-press]")) places.set(el.dataset.press!, el.getBoundingClientRect());
  if (!places.size && !layouts[layouts.length - 1].places.size) return;
  layouts.push({ at: performance.now(), places });
  // The one in force SETTLE_MS ago stays
  const since = performance.now() - SETTLE_MS;
  layouts = layouts.filter((_, i) => i === layouts.length - 1 || layouts[i + 1].at > since);
}

function wasThere(name: string, x: number, y: number): boolean {
  noteLayout();
  return layouts.every(({ places }) => {
    const r = places.get(name);
    return r !== undefined && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
  });
}

const changes = new MutationObserver(noteLayout);
changes.observe(app, { subtree: true, childList: true, attributes: true, characterData: true });
changes.observe(document.body, { attributeFilter: ["class"] });
window.addEventListener("scroll", noteLayout, { capture: true, passive: true });
window.addEventListener("resize", noteLayout);

document.addEventListener("pointerdown", (e) => {
  const name = marked(e)?.dataset.press;
  pressed = name === undefined ? null : { name, settled: wasThere(name, e.clientX, e.clientY) };
}, true);

document.addEventListener("click", (e) => {
  const name = marked(e)?.dataset.press;
  // detail 0: a key or a screen reader
  if (name === undefined || e.detail === 0) return;
  if (e.detail === 1 && pressed?.name === name && pressed.settled) return;
  e.preventDefault();
  e.stopImmediatePropagation();
}, true);

// Holding Enter clicks a button again and again
document.addEventListener("keydown", (e) => {
  if (e.repeat && e.key === "Enter" && marked(e)) e.preventDefault();
}, true);
