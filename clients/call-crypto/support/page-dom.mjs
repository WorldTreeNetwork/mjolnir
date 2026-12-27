// SPDX-License-Identifier: AGPL-3.0-or-later
// A document small enough to read, for page/app.test.mjs: the members page/app.ts uses and no
// others, so a page that starts to use another one fails its test by name instead of passing on a
// guess. Selectors: `#id`, `tag`, `.class`, `[name="value"]`, a tag with one such attribute, and a
// comma-separated list of those.
const camel = (s) => s.replace(/-([a-z])/g, (_, c) => c.toUpperCase());
const kebab = (s) => s.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`);

class El {
  constructor(tag) {
    this.tag = tag;
    this.parent = undefined;
    this.nodes = [];
    this.attrs = new Map();
    this.listeners = new Map();
    this.value = "";
    this.dataset = new Proxy({}, {
      get: (_, k) => this.attrs.get(`data-${kebab(String(k))}`),
      set: (_, k, v) => (this.attrs.set(`data-${kebab(String(k))}`, String(v)), true),
      has: (_, k) => this.attrs.has(`data-${kebab(String(k))}`),
      deleteProperty: (_, k) => (this.attrs.delete(`data-${kebab(String(k))}`), true),
    });
  }
  setAttribute(k, v) { this.attrs.set(k, String(v)); }
  getAttribute(k) { return this.attrs.get(k) ?? null; }
  hasAttribute(k) { return this.attrs.has(k); }
  removeAttribute(k) { this.attrs.delete(k); }
  get disabled() { return this.attrs.has("disabled"); }
  set disabled(on) { on ? this.attrs.set("disabled", "") : this.attrs.delete("disabled"); }
  get hidden() { return this.attrs.has("hidden"); }
  set hidden(on) { on ? this.attrs.set("hidden", "") : this.attrs.delete("hidden"); }
  get textContent() { return this.nodes.map((n) => (typeof n === "string" ? n : n.textContent)).join(""); }
  set textContent(s) { this.#drop(this.nodes); this.nodes = s === "" ? [] : [String(s)]; }
  #drop(nodes) { for (const n of nodes) if (typeof n !== "string") n.parent = undefined; }
  append(...kids) {
    for (const k of kids) {
      if (typeof k !== "string") { k.remove(); k.parent = this; }
      this.nodes.push(k);
    }
  }
  replaceChildren(...kids) { this.#drop(this.nodes); this.nodes = []; this.append(...kids); }
  replaceWith(other) {
    const p = this.parent;
    if (!p) return;
    other.remove();
    p.nodes[p.nodes.indexOf(this)] = other;
    other.parent = p;
    this.parent = undefined;
  }
  remove() {
    const p = this.parent;
    if (!p) return;
    p.nodes.splice(p.nodes.indexOf(this), 1);
    this.parent = undefined;
  }
  addEventListener(type, fn) { this.listeners.set(type, [...(this.listeners.get(type) ?? []), fn]); }
  /** A person's press: nothing happens on a disabled or hidden control, as in a browser. */
  click() {
    if (this.disabled || this.hidden) return;
    for (const fn of this.listeners.get("click") ?? []) fn({});
  }
  #matches(sel) {
    const m = /^([a-z]+)?(?:#([\w-]+)|\.([\w-]+)|\[([\w-]+)="([^"]*)"\])?$/.exec(sel);
    if (!m || sel === "") throw new Error(`page-dom: selector ${sel}`);
    const [, tag, id, cls, attr, value] = m;
    if (tag !== undefined && this.tag !== tag) return false;
    if (id !== undefined) return this.attrs.get("id") === id;
    if (cls !== undefined) return (this.attrs.get("class") ?? "").split(" ").includes(cls);
    return attr === undefined || this.attrs.get(attr) === value;
  }
  querySelectorAll(list) {
    const sels = list.split(",").map((s) => s.trim());
    const out = [];
    const walk = (e) => {
      for (const n of e.nodes) {
        if (typeof n === "string") continue;
        if (sels.some((s) => n.#matches(s))) out.push(n);
        walk(n);
      }
    };
    walk(this);
    return out;
  }
  querySelector(list) { return this.querySelectorAll(list)[0] ?? null; }
}

/** Defines `document`, `window`, `location` and `CSS` on the global object. */
export function installDom(meta) {
  const relays = new El("meta");
  for (const [k, v] of Object.entries(meta)) relays.setAttribute(k, v);
  globalThis.document = {
    createElement: (tag) => new El(tag),
    querySelector: (sel) => (sel === `meta[name="${meta.name}"]` ? relays : null),
  };
  globalThis.window = globalThis;
  globalThis.location = { origin: "https://call.example" };
  globalThis.CSS = { escape: (s) => s };
}
