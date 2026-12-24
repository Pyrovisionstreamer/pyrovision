// The one styled dialog: a card centred in the window over a
// scrim, in place of the browser's confirm() and alert(). The words come from the caller
// (main.ts, where the wording lint reads them).
//
// - Buttons right-aligned, Cancel first and the action last; at most three.
// - Focus starts where the caller says (Cancel for anything destructive or stream-ending).
//   Enter presses the focused button, Esc cancels, Tab stays inside, and focus goes back to
//   what had it before.
// - One at a time: a second request waits for the first to close.
// - It sits above the bigger dialogs (Add an app, Send a report, Remove Pyrovision), so they
//   can ask too.

import { h, icon } from "./dom";
import { SETTLE_MS } from "./press";

export interface DialogButton {
  id: string;
  label: string;
  /** primary: peach to bubblegum; danger: a red label on the panel. */
  kind?: "primary" | "danger";
  /** Windows asks for an administrator's approval after this button: the shield marks it. */
  shield?: boolean;
}

export interface DialogSpec {
  title: string;
  /** What happens if you go on; a device name goes in as a `<b>` (Text, semibold). */
  body: (Node | string)[] | string;
  /** Cancel first, the action last. */
  buttons: DialogButton[];
  /** The button focused first. */
  focus: string;
  /** What Esc and a click on the scrim answer (the first button by default). */
  cancel?: string;
  /** A pointer's click counts only once the dialog has been there for a while, so the click
   *  that opened it can't answer it as well. The action's button follows press.ts. */
  settle?: boolean;
  /** Closes the dialog with the cancel answer when what it asks about is gone. */
  until?: AbortSignal;
  /** What gets the focus back, looked up at the close; the page's title for null. Without it,
   *  what had the focus before. */
  opener?: () => HTMLElement | null;
}

const SHIELD = '<path d="M12 3l7 3v5c0 4.5-3 8-7 10-4-2-7-5.5-7-10V6z" stroke-linejoin="round"></path>';

interface Waiting { spec: DialogSpec; resolve: (id: string) => void }
const queue: Waiting[] = [];
let showing = false;
let seq = 0;

/** True while a dialog is up (the page's own Esc handling waits). */
export function dialogOpen(): boolean {
  return showing;
}

/** Show a dialog; resolves with the id of the button pressed (the cancel id for Esc). */
export function ask(spec: DialogSpec): Promise<string> {
  return new Promise((resolve) => {
    queue.push({ spec, resolve });
    if (!showing) next();
  });
}

function root(): HTMLElement {
  let r = document.getElementById("dialog-root");
  if (!r) {
    r = h("div", { id: "dialog-root" });
    document.body.append(r);
  }
  return r;
}

/** The page and the bigger dialogs take no focus, click or screen reader while a dialog is up. */
function setBehind(inert: boolean) {
  for (const id of ["app", "modal-root"]) {
    const el = document.getElementById(id);
    if (el) el.inert = inert;
  }
}

function next() {
  const w = queue.shift();
  if (!w) return;
  const { spec } = w;
  const cancel = spec.cancel ?? spec.buttons[0]?.id ?? "";
  if (spec.until?.aborted) { w.resolve(cancel); next(); return; }
  showing = true;
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const id = ++seq;
  // Cancel and the space beside the dialog wait by the clock alone: a page painted too slowly for
  // press.ts must still let the mouse close it
  const press = (part: string) => (spec.settle && part !== cancel ? `dialog:${id}:${part}` : null);
  const opened = performance.now();
  const early = (e: MouseEvent) => !!spec.settle && e.detail > 0 && performance.now() - opened < SETTLE_MS;
  const r = root();
  const gone = () => done(cancel);
  const done = (answer: string) => {
    spec.until?.removeEventListener("abort", gone);
    r.replaceChildren();
    document.body.classList.remove("dialog-open");
    showing = false;
    // Before the focus goes back: nothing inside an inert part can take it
    setBehind(false);
    const back = spec.opener ? spec.opener() : opener;
    if (back?.isConnected) back.focus();
    // Its row went away meanwhile
    else if (!document.body.classList.contains("modal-open")) document.querySelector<HTMLElement>("#app main h1")?.focus({ preventScroll: true });
    w.resolve(answer);
    next();
  };
  const buttons = spec.buttons.map((b) =>
    h("button", { class: "pv-btn" + (b.kind ? ` ${b.kind}` : ""), "data-id": b.id, "data-press": press(b.id), onclick: (e: MouseEvent) => { if (b.id !== cancel || !early(e)) done(b.id); } },
      b.shield ? icon(SHIELD, 16) : null, b.label));
  const card = h("div", {
    class: "dl-card", role: "alertdialog", "aria-modal": "true",
    "aria-labelledby": `dl-t-${id}`, "aria-describedby": `dl-b-${id}`,
    onkeydown: (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        done(cancel);
      } else if (e.key === "Tab") {
        // Focus stays inside: the buttons are the only stops
        e.preventDefault();
        const i = buttons.indexOf(document.activeElement as HTMLButtonElement);
        const n = buttons.length;
        buttons[(i + (e.shiftKey ? n - 1 : 1) + n) % n]?.focus();
      }
    },
  },
    h("h3", { class: "dl-title", id: `dl-t-${id}` }, spec.title),
    h("p", { class: "dl-body", id: `dl-b-${id}` }, ...(typeof spec.body === "string" ? [spec.body] : spec.body)),
    h("div", { class: "dl-btns" }, buttons));
  const scrim = h("div", {
    class: "dl-scrim",
    onclick: (e: MouseEvent) => { if (e.target === e.currentTarget && !early(e)) done(cancel); },
    // A press that doesn't count leaves the focus on Cancel, not on the action or outside
    onmousedown: spec.settle ? (e: MouseEvent) => e.preventDefault() : null,
  }, card);
  r.replaceChildren(scrim);
  spec.until?.addEventListener("abort", gone);
  setBehind(true);
  document.body.classList.add("dialog-open");
  (buttons[spec.buttons.findIndex((b) => b.id === spec.focus)] ?? buttons[0])?.focus();
}
