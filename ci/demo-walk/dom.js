// What of a browser the website's demo uses, for ci/demo-walk/walk.js: elements, selectors, events and a clock that the walk
// turns on. Nothing has a size. What is not here and is used throws, so that the walk says what is missing.
"use strict";
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

// ---------- selectors: compounds with `:not`, `:is`, `:has`, and the blank between them ----------
const parsed = new Map();
const parse = (text) => {
  if (parsed.has(text)) return parsed.get(text);
  let at = 0;
  const fail = () => {
    throw new Error(`ci/demo-walk/dom.js cannot read the selector ${text} at ${at}`);
  };
  const eat = (pattern) => {
    pattern.lastIndex = at;
    const m = pattern.exec(text);
    if (m) at = pattern.lastIndex;
    return m;
  };
  const list = () => {
    const all = [];
    do {
      eat(/\s*/y);
      const steps = [];
      do steps.push(compound());
      while (eat(/\s+(?![,)]|$)/y));
      all.push(steps);
      eat(/\s*/y);
    } while (eat(/,/y));
    return all;
  };
  const compound = () => {
    const tests = [];
    for (;;) {
      let m;
      if ((m = eat(/\*/y))) tests.push(() => true);
      else if ((m = eat(/([a-z][\w-]*)/iy))) tests.push(((tag) => (el) => el.tag === tag)(m[1]));
      else if ((m = eat(/#([\w-]+)/y))) tests.push(((id) => (el) => el.getAttribute("id") === id)(m[1]));
      else if ((m = eat(/\.([\w-]+)/y))) tests.push(((name) => (el) => el.classList.contains(name))(m[1]));
      else if ((m = eat(/\[([\w-]+)(?:=(?:"((?:[^"\\]|\\.)*)"|'([^']*)'|([\w-]+)))?\]/y))) {
        const value = m[2]?.replace(/\\(.)/g, "$1") ?? m[3] ?? m[4];
        tests.push(((name) => (el) => (value === undefined ? el.hasAttribute(name) : el.getAttribute(name) === value))(m[1]));
      } else if ((m = eat(/:(not|is|has)\(/y))) {
        const inner = list();
        if (!eat(/\)/y)) fail();
        const { 1: how } = m;
        tests.push(how === "has" ? (el) => el.all().some((x) => matches(x, inner)) : (el) => matches(el, inner) === (how === "is"));
      } else if (eat(/:hover/y)) tests.push(() => false);
      else if (eat(/:focus/y)) tests.push((el) => el.doc.activeElement === el);
      else if (eat(/:disabled/y)) tests.push((el) => el.disabled);
      else break;
    }
    if (!tests.length) fail();
    return (el) => tests.every((test) => test(el));
  };
  const all = list();
  if (at !== text.length) fail();
  parsed.set(text, all);
  return all;
};
const fits = (el, steps, last = steps.length - 1) => {
  if (!steps[last](el)) return false;
  if (!last) return true;
  for (let up = el.parentElement; up; up = up.parentElement) if (fits(up, steps, last - 1)) return true;
  return false;
};
const matches = (el, all) => all.some((steps) => fits(el, steps));

// ---------- nodes ----------
class Node {
  constructor(doc) {
    this.doc = doc;
    this.parentNode = null;
    this.childNodes = [];
  }
  get firstChild() { return this.childNodes[0] || null; }
  get nextSibling() { return this.parentNode?.childNodes[this.parentNode.childNodes.indexOf(this) + 1] || null; }
  get parentElement() { return this.parentNode instanceof Element ? this.parentNode : null; }
  get isConnected() { return this.doc.contains(this); }
  contains(other) {
    for (let up = other; up; up = up.parentNode) if (up === this) return true;
    return false;
  }
  insertBefore(node, before) {
    if (!(node instanceof Node)) throw new TypeError("insertBefore needs a node");
    // Moving an element takes the focus from it, as in a browser.
    node.remove();
    const at = before ? this.childNodes.indexOf(before) : this.childNodes.length;
    if (at < 0) throw new Error("insertBefore: the other one is elsewhere");
    this.childNodes.splice(at, 0, node);
    node.parentNode = this;
    return node;
  }
  append(...nodes) { for (const x of nodes) this.insertBefore(this.doc.node(x), null); }
  prepend(...nodes) { for (const x of nodes.reverse()) this.insertBefore(this.doc.node(x), this.firstChild); }
  replaceChildren(...nodes) {
    for (const x of [...this.childNodes]) x.remove();
    this.append(...nodes);
  }
  remove() {
    const all = this.parentNode?.childNodes;
    if (!all) return;
    if (this.contains(this.doc.activeElement)) this.doc.activeElement = this.doc.body;
    all.splice(all.indexOf(this), 1);
    this.parentNode = null;
  }
  get textContent() { return this.childNodes.map((x) => x.textContent).join(""); }
  set textContent(text) { this.replaceChildren(String(text)); }
  // The elements below, in their order.
  all(into = []) {
    for (const x of this.childNodes) if (x.tag) into.push(x), x.all(into);
    return into;
  }
  find(wanted) {
    for (const x of this.childNodes) {
      const found = x.tag && (matches(x, wanted) ? x : x.find(wanted));
      if (found) return found;
    }
    return null;
  }
  querySelectorAll(text) {
    const wanted = parse(text);
    return this.all().filter((el) => matches(el, wanted));
  }
  querySelector(text) {
    return this.find(parse(text));
  }
  // ---------- events ----------
  addEventListener(type, does, how) {
    const capture = how === true || !!how?.capture;
    (this.heard ??= []).push({ type, does, capture, once: !!how?.once });
  }
  removeEventListener(type, does, how) {
    const capture = how === true || !!how?.capture;
    this.heard = this.heard?.filter((x) => x.type !== type || x.does !== does || x.capture !== capture);
  }
  dispatchEvent(event) {
    event.target ??= this;
    const way = [];
    for (let up = this; up; up = up.parentNode) way.push(up);
    const at = (el, capture) => {
      if (event.stopped) return;
      event.currentTarget = el;
      const does = !capture && el[`on${event.type}`];
      if (does && does.call(el, event) === false) event.preventDefault();
      for (const x of [...(el.heard || [])]) {
        if (x.type !== event.type || x.capture !== capture || event.cut) continue;
        if (x.once) el.heard.splice(el.heard.indexOf(x), 1);
        x.does.call(el, event);
      }
    };
    for (const el of way.toReversed()) at(el, true);
    for (const el of event.bubbles === false ? [this] : way) at(el, false);
    return !event.defaultPrevented;
  }
}
class Text extends Node {
  constructor(doc, data) {
    super(doc);
    this.data = String(data);
  }
  get textContent() { return this.data; }
}

const RECT = { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0, x: 0, y: 0 };
// Properties that are the attribute of the same name.
const TEXTS = { id: "id", title: "title", type: "type", ariaLabel: "aria-label", className: "class", src: "src" };
const FLAGS = ["disabled", "hidden", "inert"];
class Element extends Node {
  constructor(doc, tag) {
    super(doc);
    this.tag = tag;
    this.tagName = tag.toUpperCase();
    this.attributes = new Map();
    Object.assign(this, { value: "", scrollTop: 0, scrollLeft: 0 });
    for (const size of ["scrollHeight", "scrollWidth", "clientHeight", "clientWidth", "offsetHeight", "offsetWidth", "offsetTop", "offsetLeft"]) this[size] = 0;
    this.style = { setProperty: () => {}, removeProperty: () => {} };
    const attr = (key) => `data-${key.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)}`;
    this.dataset = new Proxy({}, {
      get: (_, key) => this.attributes.get(attr(key)),
      set: (_, key, value) => (this.setAttribute(attr(key), value), true),
      deleteProperty: (_, key) => (this.removeAttribute(attr(key)), true),
      has: (_, key) => this.attributes.has(attr(key)),
    });
    // The names are read once for each value of the attribute.
    let [of, known] = [null, []];
    const names = () => {
      const now = this.getAttribute("class") || "";
      if (now !== of) [of, known] = [now, now.split(/\s+/).filter(Boolean)];
      return known;
    };
    this.classList = {
      contains: (name) => names().includes(name),
      add: (...all) => this.setAttribute("class", [...new Set([...names(), ...all])].join(" ")),
      remove: (...all) => this.setAttribute("class", names().filter((x) => !all.includes(x)).join(" ")),
      toggle: (name, on = !names().includes(name)) => (this.classList[on ? "add" : "remove"](name), on),
    };
  }
  getAttribute(name) { return this.attributes.get(name) ?? null; }
  setAttribute(name, value) { this.attributes.set(name, String(value)); }
  removeAttribute(name) { this.attributes.delete(name); }
  hasAttribute(name) { return this.attributes.has(name); }
  toggleAttribute(name, on = !this.hasAttribute(name)) {
    if (on) this.setAttribute(name, "");
    else this.removeAttribute(name);
    return on;
  }
  get tabIndex() { return Number(this.getAttribute("tabindex") ?? 0); }
  set tabIndex(at) { this.setAttribute("tabindex", at); }
  get children() { return this.childNodes.filter((x) => x instanceof Element); }
  get firstElementChild() { return this.children[0] || null; }
  get lastElementChild() { return this.children.at(-1) || null; }
  get previousElementSibling() {
    const all = this.parentNode?.children || [];
    return all[all.indexOf(this) - 1] || null;
  }
  get offsetParent() { return this.parentElement; }
  matches(text) { return matches(this, parse(text)); }
  closest(text) {
    const wanted = parse(text);
    for (let up = this; up; up = up.parentElement) if (matches(up, wanted)) return up;
    return null;
  }
  cloneNode() {
    const el = this.doc.createElement(this.tag);
    for (const [name, value] of this.attributes) el.setAttribute(name, value);
    for (const x of this.childNodes) el.append(x.tag ? x.cloneNode(true) : x.data);
    return el;
  }
  getBoundingClientRect() { return { ...RECT }; }
  focus() {
    if (this.isConnected && !this.disabled && !this.closest("[inert]")) this.doc.activeElement = this;
  }
  blur() { if (this.doc.activeElement === this) this.doc.activeElement = this.doc.body; }
  select() {}
  setSelectionRange() {}
  scrollIntoView() {}
  scrollBy() {}
  click() { this.doc.press(this); }
  insertAdjacentHTML(where, html) {
    if (where !== "beforeend") throw new Error(`insertAdjacentHTML ${where}`);
    fill(this, html);
  }
  animate(_, how) {
    const way = { playState: "running", reverse: () => {}, cancel: () => {} };
    this.doc.clock.set(() => {
      way.playState = "finished";
      way.onfinish?.();
    }, how.duration);
    return way;
  }
}
for (const [name, attr] of Object.entries(TEXTS)) Object.defineProperty(Element.prototype, name, {
  get() { return this.getAttribute(attr) ?? (name === "ariaLabel" ? null : ""); },
  set(value) { this.setAttribute(attr, value); },
});
for (const name of FLAGS) Object.defineProperty(Element.prototype, name, {
  get() { return this.hasAttribute(name); },
  set(on) { this.toggleAttribute(name, !!on); },
});

// ---------- a page ----------
const VOID = new Set(["area", "br", "hr", "img", "input", "link", "meta", "source", "path", "circle", "use", "rect", "line"]);
const ENTITY = { amp: "&", lt: "<", gt: ">", quot: '"', nbsp: "\u{a0}", "#39": "'" };
const plain = (text) => text.replace(/&(\w+|#\d+);/g, (all, name) => ENTITY[name] ?? all);
const fill = (root, html) => {
  let at = root;
  for (const m of html.matchAll(/<!--[\s\S]*?-->|<!doctype[^>]*>|<\/([\w-]+)\s*>|<([\w-]+)((?:\s+[\w:-]+(?:=(?:"[^"]*"|'[^']*'|[^\s>]+))?)*)\s*(\/?)>|([^<]+)/gi)) {
    const [, end, tag, attrs, closed, text] = m;
    if (text) at.append(plain(text));
    else if (end) {
      let up = at;
      while (up !== root && up.tag !== end) up = up.parentNode;
      if (up !== root) at = up.parentNode;
    } else if (tag) {
      const el = root.doc.createElement(tag);
      for (const [, name, a, b, c] of attrs.matchAll(/([\w:-]+)(?:=(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/g)) el.setAttribute(name, plain(a ?? b ?? c ?? ""));
      at.append(el);
      if (!closed && !VOID.has(tag)) at = el;
    }
  }
};

class Clock {
  constructor() {
    Object.assign(this, { now: 0, next: 1, all: new Map() });
  }
  set(does, ms = 0) {
    this.all.set(this.next, { does, at: this.now + Math.max(0, ms || 0) });
    return this.next++;
  }
  clear(id) { this.all.delete(id); }
  // What is due within the next `ms`, one after the other.
  go(ms) {
    const end = this.now + ms;
    for (;;) {
      const due = [...this.all].filter(([, x]) => x.at <= end).sort(([a, x], [b, y]) => x.at - y.at || a - b)[0];
      if (!due) break;
      this.all.delete(due[0]);
      this.now = Math.max(this.now, due[1].at);
      due[1].does();
    }
    this.now = end;
  }
}

class Document extends Node {
  constructor(clock) {
    super(null);
    Object.assign(this, { doc: this, clock, hidden: false, activeElement: null });
  }
  node(x) { return x instanceof Node ? x : new Text(this, x); }
  createElement(tag) { return new Element(this, tag); }
  createElementNS(_, tag) { return new Element(this, tag); }
  getElementById(id) { return this.all().find((el) => el.getAttribute("id") === id) || null; }
  createTextNode(text) { return new Text(this, text); }
  get documentElement() { return this.querySelector("html"); }
  get head() { return this.querySelector("head"); }
  get body() { return this.querySelector("body"); }
  event(type, more) {
    const event = { type, button: 0, buttons: 0, clientX: 0, clientY: 0, bubbles: true, defaultPrevented: false, ...more };
    event.preventDefault = () => (event.defaultPrevented = true);
    event.stopPropagation = () => (event.stopped = true);
    event.stopImmediatePropagation = () => (event.stopped = event.cut = true);
    return event;
  }
  // The left button on `el`, as a mouse does it.
  press(el) {
    if (el.disabled || el.closest("[inert]")) throw new Error("it cannot be pressed");
    el.dispatchEvent(this.event("pointerdown", { pointerType: "mouse" }));
    (el.closest("button, input, textarea, [tabindex]") || this.body).focus();
    el.dispatchEvent(this.event("pointerup", { pointerType: "mouse" }));
    if (el.isConnected) el.dispatchEvent(this.event("click"));
  }
}

const scripts = new Map();
const compiled = (file) => {
  if (!scripts.has(file)) scripts.set(file, new vm.Script(fs.readFileSync(file, "utf8"), { filename: file }));
  return scripts.get(file);
};

// The page `site`/index.html with its scripts run, in a window that `has(query)` answers media queries for.
exports.open = (site, has) => {
  const clock = new Clock();
  const document = new Document(clock);
  fill(document, fs.readFileSync(path.join(site, "index.html"), "utf8"));
  document.activeElement = document.body;
  const window = {
    document, console,
    setTimeout: (does, ms) => clock.set(does, ms),
    clearTimeout: (id) => clock.clear(id),
    requestAnimationFrame: (does) => clock.set(does, 16),
    matchMedia: (query) => ({ matches: has(query), addEventListener: () => {} }),
    addEventListener: () => {},
    getSelection: () => "",
    location: { hash: "" },
    history: { replaceState: () => {} },
    navigator: { userAgent: "Windows", clipboard: { writeText: async () => {} } },
    CSS: { escape: (text) => String(text).replace(/["\\]/g, "\\$&") },
    IntersectionObserver: class {
      constructor(does) { this.does = does; }
      observe() { this.does([{ isIntersecting: true }]); }
    },
  };
  window.window = window;
  const context = vm.createContext(window);
  const run = (src) => compiled(path.join(site, src)).runInContext(context);
  const { head } = document;
  const append = head.append.bind(head);
  head.append = (...nodes) => {
    append(...nodes);
    for (const x of nodes) if (x.tag === "script" && x.src) clock.set(() => (run(x.src), x.onload?.()));
  };
  for (const script of document.querySelectorAll("script[src]")) run(script.src);
  return { document, clock };
};
