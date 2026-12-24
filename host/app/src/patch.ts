// Brings the live page up to date with a newly built one without replacing it, so focus, typed
// text, selections, open folds and menus, a held key and the scroll position survive a render.
//
// What an element is known by, among its siblings (sameElement):
// - data-key: a row, a card or anything else that comes and goes. An element with a key is only
//   ever matched with that key, so a row never turns into another device's row.
// - a control without one: its data-act, or its label. A button that changes its text and stays
//   the same button needs a data-key or a data-act.
// - anything else: its tag and class, in order.

import { bind, h, handlers, quietly } from "./dom";

const keptNodes = new Map<string, HTMLElement>();
const isKept = new WeakSet<Node>();

/** Stands for `node`, a node that outlives renders and that its owner updates. The node itself
 *  can't go into a newly built page: that would take it out of the live one, focus and all. */
export function kept(key: string, node: HTMLElement): HTMLElement {
  keptNodes.set(key, node);
  isKept.add(node);
  return h("template", { "data-kept": key });
}

const keptFor = (n: Node) => (n instanceof HTMLTemplateElement && n.dataset.kept !== undefined ? keptNodes.get(n.dataset.kept) : undefined);

/** Fields whose text the user changed: theirs until the page's value is the same. */
const typed = new WeakSet<Element>();
document.addEventListener("input", (e) => typed.add(e.target as Element), true);

/** Notes what `form` holds as it is sent. Call the result once the page has the stored values:
 *  the fields show them from the next render on, except one the user has changed since. */
export function formSent(form: HTMLFormElement): () => void {
  const sent = ([...form.elements] as HTMLInputElement[]).map((el) => [el, el.value] as const);
  return () => { for (const [el, value] of sent) if (el.value === value) typed.delete(el); };
}

const attr = (el: Element, name: string) => el.getAttribute(name);

function controlName(el: Element): string | null {
  switch (el.localName) {
    case "button": return attr(el, "data-act") ?? attr(el, "aria-label") ?? el.textContent;
    case "input": return [attr(el, "type"), attr(el, "name"), attr(el, "aria-label")].join("|");
    case "label": return [...el.childNodes].filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => n.nodeValue).join("|");
    default: return null;
  }
}

function sameElement(live: Element, next: Element): boolean {
  if (live.tagName !== next.tagName) return false;
  const key = attr(next, "data-key");
  if (key !== null || attr(live, "data-key") !== null) return key === attr(live, "data-key");
  // A button's class says how it looks now, not which one it is
  if (live.localName !== "button" && attr(live, "class") !== attr(next, "class")) return false;
  return controlName(live) === controlName(next);
}

function same(live: Node, next: Node): boolean {
  if (isKept.has(live)) return false;
  return live instanceof Element && next instanceof Element ? sameElement(live, next) : live.nodeType === next.nodeType;
}

/** `parent`'s children become `next`: the ones that stay are the same nodes, updated in place. */
export function patchChildren(parent: Element, next: Node[]): void {
  quietly(() => {
    const free = new Set<Node>(parent.childNodes);
    const found = next.map((n) => {
      const live = keptFor(n) ?? [...free].find((l) => same(l, n));
      if (live) free.delete(live);
      return live;
    });
    for (const gone of free) parent.removeChild(gone);
    let at = parent.firstChild;
    next.forEach((n, i) => {
      const node = found[i] ?? n;
      if (node === at) {
        at = at.nextSibling;
      } else if (node.parentNode === parent && node.contains(document.activeElement)) {
        // A moved node loses focus, so the ones before it go behind it
        const behind = node.nextSibling;
        while (at !== node) {
          const move: Node = at!;
          at = move.nextSibling;
          parent.insertBefore(move, behind);
        }
        at = node.nextSibling;
      } else {
        if (node === n && n instanceof Element) placeKept(n);
        parent.insertBefore(node, at);
      }
      if (node !== n && !isKept.has(node)) update(node, n);
    });
  });
}

/** A part drawn for the first time still holds the stand-ins of its kept nodes. */
function placeKept(el: Element) {
  for (const t of el.querySelectorAll("template[data-kept]")) t.replaceWith(keptFor(t)!);
}

function update(live: Node, next: Node) {
  if (live instanceof Element) patch(live, next as Element);
  // An equal assignment still counts as a change, which a live region would say again
  else if (live.nodeValue !== next.nodeValue) live.nodeValue = next.nodeValue;
}

/** `live` becomes what `next` is: attributes, handlers, children and field values. */
export function patch(live: Element, next: Element): void {
  // Open or closed, a fold is the user's: its toggle event may come after this render
  const users = (name: string) => name === "open" && live.localName === "details";
  for (const { name, value } of next.attributes) if (attr(live, name) !== value && !users(name)) live.setAttribute(name, value);
  for (const name of live.getAttributeNames()) if (!next.hasAttribute(name) && !users(name)) live.removeAttribute(name);
  bind(live, handlers.get(next) ?? {});
  // Read before `next` gives its options away
  const value = next instanceof HTMLSelectElement ? next.value : "";
  patchChildren(live, [...next.childNodes]);
  if (live instanceof HTMLSelectElement) {
    if (live.value !== value) live.value = value;
  } else if (live instanceof HTMLInputElement) {
    const n = next as HTMLInputElement;
    if (live.checked !== n.checked) live.checked = n.checked;
    if (live.value === n.value) typed.delete(live);
    else if (!typed.has(live)) live.value = n.value;
  }
}
