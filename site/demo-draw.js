// Draws what demo-view.js says there is. An element stays where it is as long as what it shows is there, and only what is
// different is touched: focus, scroll position and a turning spinner live on. New rows and boxes grow in 150 ms, and the
// side panes come and go as the app's do: with what stands beside them, whose lines are wrapped once.
"use strict";
(() => {
  const EASE = "cubic-bezier(0.22, 0.8, 0.3, 1)";
  const PANE = { duration: 200, easing: "cubic-bezier(0.5, 1, 0.89, 1)" };
  const calm = matchMedia("(prefers-reduced-motion: reduce)");
  const scrolls = new Map();
  let quiet = true; // the first drawing moves nothing
  let inside = 0; // in something new: that moves, and its parts with it

  // ---------- elements ----------
  const h = (sel, props, ...kids) => {
    const [tag, ...cls] = sel.split(".");
    if (props === null || typeof props !== "object" || Array.isArray(props) || props.tag) (kids = [props, ...kids]), (props = {});
    return { tag: tag || "div", cls: cls.join(" "), props, kids: kids.flat(3) };
  };
  const icon = (name, cls = "") => ({ tag: "svg", cls: `i ${cls}`, props: { name }, kids: [] });
  // Everything that can be pressed is a button, and nothing else has the pointer.
  const press = (cls, label, does, ...kids) => h(`button.${cls}`, { does, "aria-label": label }, ...kids);
  // The buttons of a list that the arrow keys go to: one that is off or not to be seen is none. A comment's box has its own
  // stops for Tab.
  Demo.stops = (list) => [...list.querySelectorAll("button:not(:disabled, .dots, .pl, .tab:not(.on) .x, .note.write button)")];
  const named = (key, node, more) => ((node.props = { ...node.props, key, ...more }), node);

  const SVG = "http://www.w3.org/2000/svg";
  const make = (v) => {
    if (typeof v !== "object") return document.createTextNode(v);
    if (v.tag !== "svg") {
      const el = document.createElement(v.tag);
      if (v.tag === "button") el.type = "button";
      return el;
    }
    const el = document.createElementNS(SVG, "svg");
    el.setAttribute("aria-hidden", "true");
    el.append(document.createElementNS(SVG, "use"));
    return el;
  };
  const update = (el, v) => {
    if (typeof v !== "object") {
      if (el.data !== String(v)) el.data = v;
      return;
    }
    const was = el._props || {};
    if (el._cls !== v.cls) el.setAttribute("class", (el._cls = v.cls));
    for (const name of new Set([...Object.keys(was), ...Object.keys(v.props)])) {
      const value = v.props[name];
      if (was[name] === value || ["key", "grow", "keep"].includes(name)) continue;
      if (name === "does") el.onclick = value || null;
      else if (name === "name") el.firstChild.setAttribute("href", `#i-${value}`);
      else if (name.startsWith("on")) el[name] = value;
      else if (name === "disabled") el.disabled = !!value;
      else if (value === undefined || value === null || value === false) el.removeAttribute(name);
      else el.setAttribute(name, value);
    }
    el._props = v.props;
    if (v.tag !== "svg") patch(el, v.kids);
  };
  const move = (el, how, out) => {
    if (quiet || inside || calm.matches) return null;
    const small = { h: { height: 0, opacity: 0 }, f: { opacity: 0, transform: "translateY(-6px)" }, t: { opacity: 0, transform: "translateX(24px)" }, l: { width: 0, paddingLeft: 0, paddingRight: 0 } }[how];
    const size = how === "h" ? { height: `${el.offsetHeight}px` } : how === "l" ? { width: `${el.offsetWidth}px` } : { transform: "none" };
    if (how === "h") Object.assign(small, { paddingTop: 0, paddingBottom: 0, minHeight: 0 });
    const frames = [{ ...small, overflow: "hidden" }, { ...size, opacity: 1, overflow: "hidden" }];
    // What stands in the strip where a pane is not goes and comes with it.
    if (how === "l") return el.animate(out ? frames.reverse() : frames, PANE);
    return el.animate(out ? frames.reverse() : frames, { duration: out ? 120 : 150, easing: EASE });
  };
  // A pane on its way, `out` or in. What is beside it is as wide as without it until it stands.
  const slide = (el, out) => {
    if (quiet || inside || calm.matches) return null;
    const frame = el.closest(".frame");
    const wide = frame.querySelector(".body").offsetWidth + el.offsetWidth;
    if (!frame.classList.contains("moving")) frame.style.setProperty("--beside", `${wide}px`);
    const width = `${el.offsetWidth}px`;
    const way = el.animate(out ? [{ width }, { width: 0 }] : [{ width: 0 }, { width }], PANE);
    el._way = way;
    frame.classList.add("moving");
    const stands = () => [...frame.querySelectorAll(".panel, .side")].some((p) => p._way?.playState === "running") || frame.classList.remove("moving");
    way.onfinish = () => (el._gone && el.remove(), stands());
    way.oncancel = stands;
    return way;
  };
  const leave = (el) => {
    const { grow, keep } = el._props || {};
    if (keep) scrolls.set(keep, el.scrollTop);
    if (grow === "w") {
      if (el._way?.playState === "running") el._way.reverse();
      else if (!slide(el, true)) return el.remove();
      el._gone = el.inert = true;
      return;
    }
    const goes = grow && move(el, grow, true);
    if (!goes) return el.remove();
    el._gone = true;
    el.inert = true;
    goes.onfinish = goes.oncancel = () => el.remove();
  };
  const patch = (parent, kids) => {
    const old = new Map();
    for (const c of [...parent.childNodes]) {
      // Opened again on its way out it turns where it is.
      if (c._gone && c._props?.grow === "w" && kids.some((v) => v?.props?.key === c._key)) {
        c._gone = c.inert = false;
        c._way.reverse();
      }
      if (!c._gone) old.set(c._key, c);
    }
    const next = [];
    kids.forEach((v, i) => {
      if (v === null || v === undefined || v === false || v === "") return;
      const key = v.props?.key ?? `${v.tag || "#"}${i}`;
      next.push([v, key, old.get(key)]);
      old.delete(key);
    });
    for (const c of old.values()) leave(c);
    let at = parent.firstChild;
    for (const [v, key, known] of next) {
      const el = known || make(v);
      el._key = key;
      while (at?._gone) at = at.nextSibling;
      if (el === at) at = at.nextSibling;
      else parent.insertBefore(el, at);
      if (!known) inside++;
      update(el, v);
      if (known) continue;
      inside--;
      if (v.props?.grow === "w") slide(el, false);
      else if (v.props?.grow) move(el, v.props.grow);
      if (v.props?.keep) {
        el.scrollTop = scrolls.get(v.props.keep) ?? (v.props.end ? el.scrollHeight : 0);
      }
    }
  };

  // ---------- small parts ----------
  const STATUS = { working: "Working", blocked: "Waits for you", done: "Done", idle: "Idle", error: "Error", resuming: "Resuming" };
  const status = (s) =>
    s &&
    named(`st-${s}`, h(`span.st.${s}`, { title: STATUS[s] }, s === "blocked" ? "!" : icon({ working: "loading", done: "check", idle: "circle", error: "error", resuming: "refresh" }[s], s === "working" ? "spin" : "")));
  // What git counts: green what is more, red what is less.
  const sum = ([more, less]) => [more || !less ? h("span.more", `+${more}`) : null, less ? h("span.less", `−${less}`) : null];
  const ahead = (marks) => marks.split(" ").filter(Boolean).map((m) => h(m[0] === "↑" ? "span.more" : "span.less", m));
  const kindIcon = (kind) => ({ shell: "shell" })[kind] || kind;
  // The icon and the colour the user gave it, else its own.
  const own = (it, otherwise, cls = "") => icon(it.icon || otherwise, `${cls} ${it.color || ""}`);
  const base = (path) => path.split("/").at(-1);
  const dir = (path) => path.split("/").slice(0, -1).join("/");

  const WORDS = /(\/\/.*|\/\*.*?\*\/|<!--.*?-->|^#.*)|('[^']*'|"[^"]*")|\b(const|export|async|function|await|if|else|return|import|from|pub|fn|use|let|mut|for|in|new|mod|package|scripts)\b|\b(\d[\d.]*)\b|([A-Za-z_]\w*)(?=!?\()/g;
  const coded = (text) => {
    const out = [];
    let at = 0;
    for (const m of text.matchAll(WORDS)) {
      if (m.index > at) out.push(text.slice(at, m.index));
      out.push(h(`span.${["cm", "str", "k", "n", "fn"][m.slice(1).findIndex(Boolean)]}`, m[0]));
      at = m.index + m[0].length;
    }
    return [...out, text.slice(at) || (out.length ? null : " ")];
  };
  // A line of a terminal: what its first characters say gives the colour.
  const said = (text) => {
    if (/^[●✓] /.test(text)) return [h("span.ok", text[0]), text.slice(1)];
    if (/^✻|^>_|^█▀/.test(text)) return h("span.strong", text);
    if (/^~\//.test(text)) return [h("span.ok", text.split(" ")[0]), h("span.dim", ` ${text.split(" ").slice(1).join(" ")}`)];
    if (/^ {2}|^VITE/.test(text)) return h("span.dim", text);
    if (text.endsWith("█")) return [text.slice(0, -1), h("span.cursor", " ")];
    return text || " ";
  };

  // A row that has a menu: what is pressed, and on hovering the button that opens the menu. A right click opens it too.
  const withMenu = (of, id, row, ...more) => {
    const { key, grow, ...props } = row.props;
    row.props = props;
    return h(".rw", { key, grow, "data-menu": `${of}:${id}` }, row, h("span.acts", more, named("dots", press("dots", "More", (e) => Demo.menuUnder(e.currentTarget, of, id), icon("more")), { "aria-haspopup": "menu" })));
  };

  Demo.draw = { h, icon, press, named, patch, status, sum, ahead, STATUS, kindIcon, own, base, dir, coded, said, withMenu, calm, moves: () => (quiet = false) };

  // Where a menu opens: under its button, or up from it.
  Demo.under = (el) => {
    const [r, f] = [el.getBoundingClientRect(), document.querySelector(".frame").getBoundingClientRect()];
    return { x: r.left - f.left, y: r.bottom - f.top, up: r.top - f.top, wide: r.width, under: true };
  };
  Demo.menuUnder = (el, of, id) => Demo.state && Demo.act.menu(of, id, Demo.under(el));
})();
