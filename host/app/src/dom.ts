// A tiny DOM builder: h("div", { class: "x", onclick: f }, child, "text").

type Child = Node | string | number | null | undefined | false | Child[];
type Attrs = Record<string, unknown>;

export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  attrs: Attrs | null = null,
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  const on: Record<string, EventListener> = {};
  for (const [k, v] of Object.entries(attrs ?? {})) {
    if (v === undefined || v === null || v === false) continue;
    if (k.startsWith("on") && typeof v === "function") {
      on[k.slice(2)] = v as EventListener;
    } else if (k === "value" && "value" in el) {
      (el as HTMLInputElement).value = String(v);
    } else if (k === "checked" && "checked" in el) {
      (el as HTMLInputElement).checked = Boolean(v);
    } else if (k === "html") {
      el.innerHTML = String(v);
    } else {
      el.setAttribute(k, v === true ? "" : String(v));
    }
  }
  bind(el, on);
  append(el, children);
  return el;
}

/** Each element's `on*` handlers by event type. A render gives an element that stays the new
 *  ones, which know the new data (patch.ts). */
export const handlers = new WeakMap<Element, Record<string, EventListener>>();

let quiet = false;

/** Runs `f` without calling a handler: removing a focused field blurs it, but the user didn't. */
export function quietly(f: () => void) {
  const before = quiet;
  quiet = true;
  try { f(); } finally { quiet = before; }
}

function dispatch(e: Event) {
  const el = e.currentTarget as Element;
  if (!quiet) handlers.get(el)?.[e.type]?.call(el, e);
}

/** Replace all of `el`'s handlers. `dispatch` is one function, so the browser attaches it once
 *  per type. It sits on the element itself because `blur` and `toggle` don't bubble. */
export function bind(el: Element, on: Record<string, EventListener>): void {
  handlers.set(el, on);
  for (const type of Object.keys(on)) el.addEventListener(type, dispatch);
}

function append(el: Element, children: Child[]) {
  for (const c of children) {
    if (c === null || c === undefined || c === false) continue;
    if (Array.isArray(c)) append(el, c);
    else el.append(c instanceof Node ? c : String(c));
  }
}

const SVG_NS = "http://www.w3.org/2000/svg";

/** An inline SVG icon from path markup (static strings only). */
export function icon(markup: string, size = 20): SVGSVGElement {
  const svg = document.createElementNS(SVG_NS, "svg");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "2");
  svg.setAttribute("aria-hidden", "true");
  svg.innerHTML = markup;
  return svg;
}

export const ICONS = {
  sources: '<rect x="3" y="4" width="18" height="12" rx="2"></rect><path d="M8 20h8M12 16v4"></path>',
  profiles: '<path d="M4 7h10M4 17h6M18 7h2M14 17h6"></path><circle cx="16" cy="7" r="2"></circle><circle cx="12" cy="17" r="2"></circle>',
  tvs: '<rect x="2" y="5" width="20" height="13" rx="2"></rect><path d="M7 21h10"></path>',
  health: '<path d="M12 21s-7-4.5-9-9.5C1.5 7 4.5 4 8 4c2 0 3.2 1 4 2.2C12.8 5 14 4 16 4c3.5 0 6.5 3 5 7.5-2 5-9 9.5-9 9.5z"></path>',
  settings: '<circle cx="12" cy="12" r="3"></circle><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3h0a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8v0a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"></path>',
  pencil: '<path d="M4 20h4l10.5-10.5a2.1 2.1 0 0 0-4-4L4 16v4z"></path>',
  apps: '<rect x="3" y="4" width="18" height="16" rx="3"></rect><path d="M10 9l5 3-5 3z"></path>',
  left: '<path d="M15 6l-6 6 6 6"></path>',
  right: '<path d="M9 6l6 6-6 6"></path>',
  trash: '<path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13"></path>',
  close: '<path d="M6 6l12 12M18 6L6 18"></path>',
};

export const MARK =
  '<svg width="34" height="34" viewBox="0 0 34 34" aria-hidden="true"><path d="M17 3c2 5 8 8 8 15a8 8 0 0 1-16 0c0-4 2-6 3-8 1 3 2 4 3 4 0-4-1-7 2-11z" fill="none" stroke="#FF8FC7" stroke-width="2.2" stroke-linejoin="round"></path><ellipse cx="17" cy="19.5" rx="4.2" ry="3.4" fill="none" stroke="#FFB38A" stroke-width="2"></ellipse></svg>';
