// Draws the window from the state. An element stays where it is as long as what it shows is there, and only what is
// different is touched: focus, scroll position and a turning spinner live on. New rows and boxes grow in 150 ms.
"use strict";
(() => {
  const EASE = "cubic-bezier(0.22, 0.8, 0.3, 1)";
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
    const small = { h: { height: 0, opacity: 0 }, w: { width: 0 }, f: { opacity: 0, transform: "translateY(-6px)" }, t: { opacity: 0, transform: "translateX(24px)" } }[how];
    const size = how === "h" ? { height: `${el.offsetHeight}px` } : how === "w" ? { width: `${el.offsetWidth}px` } : { transform: "none" };
    if (how === "h") Object.assign(small, { paddingTop: 0, paddingBottom: 0, minHeight: 0 });
    const frames = [{ ...small, overflow: "hidden" }, { ...size, opacity: 1, overflow: "hidden" }];
    return el.animate(out ? frames.reverse() : frames, { duration: out ? 120 : 150, easing: EASE });
  };
  const leave = (el) => {
    const { grow, keep } = el._props || {};
    if (keep) scrolls.set(keep, el.scrollTop);
    const goes = grow && move(el, grow, true);
    if (!goes) return el.remove();
    el._gone = true;
    el.inert = true;
    goes.onfinish = goes.oncancel = () => el.remove();
  };
  const patch = (parent, kids) => {
    const old = new Map();
    for (const c of [...parent.childNodes]) if (!c._gone) old.set(c._key, c);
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
      if (v.props?.grow) move(el, v.props.grow);
      if (v.props?.keep) {
        el.scrollTop = scrolls.get(v.props.keep) ?? (v.props.end ? el.scrollHeight : 0);
      }
    }
  };

  // ---------- small parts ----------
  const STATUS = { working: "working", blocked: "needs input", done: "done", idle: "idle" };
  const status = (s) =>
    s &&
    named(`st-${s}`, h(`span.st.${s}`, { title: STATUS[s] }, s === "blocked" ? "!" : icon({ working: "loading", done: "check", idle: "circle" }[s], s === "working" ? "spin" : "")));
  const sum = ([more, less], sign = "") => [more || !less ? h("span.more", `+${more}`) : null, less ? h("span.less", `−${less}`) : null, sign];
  const kindIcon = (kind) => ({ shell: "shell" })[kind] || kind;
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

  Demo.view = (M) => {
    const { S, A, W, NAMES } = M;
    const { ENVS, LIMITS } = W;

    const rail = () => {
      const env = (id) => {
        const of = M.agents().filter((t) => S.wt[t.wt].env === id);
        const asks = of.filter((t) => t.status === "blocked").length;
        return named(id, press(`rb${S.env === id ? ".on" : ""}`, `${ENVS[id].name}${asks ? `, ${asks} needs you` : ""}`, () => A.env(id),
          ENVS[id].icon ? icon(ENVS[id].icon) : h("span.srv", "BU"),
          asks ? h("b.badge", String(asks)) : of.some((t) => t.status === "done") && h("span.ddot", "")), { "data-g": `env-${id}`, title: ENVS[id].name, "aria-pressed": String(S.env === id) });
      };
      const meter = (id) => {
        const used = LIMITS[id][2][0][1];
        return named(id, press(`meter${used > 80 ? ".warn" : ""}${S.pop === id ? ".on" : ""}`, `${LIMITS[id][0]}, ${used} percent used`, () => A.pop(id), icon(id === "codex" ? "openai" : id), h("span", `${used}%`)), { "data-g": `pop-${id}`, "aria-expanded": String(S.pop === id) });
      };
      return [env("win"), env("wsl"), env("ssh"), h(".rb.off", icon("add")), h(".sp", ""), meter("claude"), meter("codex"), meter("copilot"), h(".rule", ""), h(".rb.off", icon("config"))];
    };

    const agentName = (t, away) => [icon(kindIcon(t.kind), "harness"), h("span.name", M.label(t)), away && h("span.env", ENVS[S.wt[t.wt].env].name)];
    const panel = () => {
      const waiting = M.attention();
      const env = ENVS[S.env];
      const rowOf = (wt) => {
        const tabs = wt.tabs.map((id) => S.tabs[id]).filter((t) => t.kind !== "shell");
        const st = ["blocked", "done", "working"].find((s) => tabs.some((t) => t.status === s));
        return named(`w-${wt.id}`, press(`row${M.here().id === wt.id ? ".sel" : ""}`, `${wt.name}${st ? `, ${STATUS[st]}` : ""}`, () => A.go(wt.id),
          h("span.lead", status(st)), h("span.name", wt.name), h("span.git", `${wt.files.length ? "* " : ""}${wt.marks}`)), { grow: "h", "data-g": `w-${wt.id}` });
      };
      return [
        h(".phead", env.name, named("hide", press("tool", "Hide the panel", A.panel, icon("panel-toggle")))),
        h(".filter.off", icon("search"), "Search everything"),
        h(".lists",
          waiting.length > 0 && h(".attn", { key: "attn", grow: "h" }, h(".sh", "Attention ", h("span", String(waiting.length))),
            waiting.map((t) => named(t.id, press(`att${M.shown(t) ? ".cur" : ""}`, `${M.label(t)}, ${STATUS[t.status]}: ${t.msg}`, () => A.reveal(t.id),
              status(t.status), h("span.who", agentName(t, S.wt[t.wt].env !== S.env)), h("span.t", t.ago), h("span.msg", t.msg)), { grow: "h", "data-g": `att-${t.id}` }))),
          h(".tree", { key: "tree" }, h(".sh", `Projects ${env.projects.length}`),
            env.projects.map(([name, ic, color]) => {
              const all = Object.values(S.wt).filter((w) => w.project === name);
              return [
                named(name, press("row.project", `${name}, ${S.folded[name] ? "show" : "hide"} its worktrees`, () => A.fold(name),
                  h("span.lead", icon(S.folded[name] ? "chevron-right" : "chevron-down")), icon(ic, `pico ${color}`), h("span.name", name)), { "data-g": `p-${name}`, "aria-expanded": String(!S.folded[name]) }),
                ...(S.folded[name] ? [] : all.map(rowOf)),
              ];
            }))),
        h(".agents", h(".sh", `Agents ${M.agents().length}`),
          M.agents().map((t) => named(t.id, press(`row${M.shown(t) ? ".cur" : ""}`, `${M.label(t)}, ${NAMES[t.kind]}, ${STATUS[t.status]}`, () => A.reveal(t.id),
            h("span.lead", status(t.status)), agentName(t, S.wt[t.wt].env !== S.env), h("span.t", t.ago)), { grow: "h" }))),
      ];
    };

    const caps = () => [h(".cap.off", icon("minimize")), h(".cap.off", icon("maximize")), named("close", press("cap.close", "Close the window", A.closeWindow, icon("window-close")), { "data-g": "close" })];
    const strip = () => {
      const wt = M.here();
      const one = (key, on, ic, title, st, pick) =>
        h(`.tab${on ? ".on" : ""}`, { key, "data-g": `tab-${key}` }, press("tb", `Tab ${title}${st ? `, ${STATUS[st]}` : ""}`, pick, icon(ic), h("span.title", title), st !== "idle" && status(st)),
          press("x", `Close the tab ${title}`, () => A.closeTab(key), icon("close")));
      return [
        !S.panel && named("show", press("tool.lone", "Show the panel", A.panel, icon("panel-toggle")), { "data-g": "panel" }),
        h(".tabsof", wt.tabs.map((id) => one(id, wt.tab === id, kindIcon(S.tabs[id].kind), S.tabs[id].title, S.tabs[id].status, () => A.tab(id))),
          wt.page && one("page", wt.tab === "page", wt.page.kind === "file" ? "file" : "diff", wt.page.kind === "file" ? base(wt.page.path) : "Changes", "", () => A.tab("page")),
          named("add", press("add", "New tab", A.plus, icon("add")), { "data-g": "add", "aria-expanded": String(S.menu?.kind === "new") })),
        h(".drag", ""),
        named("files", press(`diff${S.side ? ".open" : ""}`, `Files and changes, ${S.side ? "open" : "closed"}`, () => A.side(), icon("files"), wt.files.length > 0 && sum(M.count(wt.files))), { "data-g": "files", "aria-expanded": String(!!S.side) }),
        ...(S.side && !M.small() ? [] : caps()),
      ];
    };

    const terminal = (t) => [
      t.lines.map((l) => h("span.l", { key: l.id }, said(l.text))),
      t.ask && h(".ask", { key: "ask", grow: "f" },
        t.ask.box && h(".box", h("span.l", t.ask.title), h("span.l.dim", t.ask.box[0]), t.ask.box.slice(1).map((l) => h(`span.l.${l.includes(" - ") ? "del" : "plus"}`, l))),
        h("span.l", t.ask.question),
        t.ask.options.map((o, i) => named(i, press(`opt${i ? "" : ".first"}`, `${i + 1}. ${o}`, () => A.answer(t, i), `${i ? " " : "›"} ${i + 1}. ${o}`), { "data-g": `opt-${i}` }))),
    ];

    const noteOf = (wt, n) =>
      h(".note", { key: `n${n.id}`, grow: "h" }, h(".nh", h("b", "You"), h("span.mut", { draft: "Not sent", sent: "Sent", done: "Done" }[n.state]), h("span.push", ""),
        n.state === "draft" && press("ic", "Change the comment", () => A.editNote(n), icon("edit")), press("ic", "Remove the comment", () => A.dropNote(n), icon("close"))), h("p", n.text));
    const writing = () =>
      h(".note.write", { key: "write", grow: "h" }, h(".nh", h("span.mut", "Your comment"), h("span.push", ""),
        h("button.btn", { "data-g": "save", does: A.save, disabled: !S.writing.text.trim(), "aria-label": "Save the comment" }, "Save"), named("drop", press("ic", "Drop the comment", A.unwrite, icon("close")), { "data-g": "drop" })),
        h("textarea", { key: "text", rows: 2, "aria-label": "Your comment", maxlength: 300, oninput: (e) => A.typed(e.target.value) }));
    const fileOf = (wt, f) => {
      let [was, is] = [0, 0];
      return h(".fd", { key: f.path }, h(".file", { "data-path": f.path }, h(`span.${f.rows.every((r) => r.sign === "+") ? "A" : "M"}`, f.rows.every((r) => r.sign === "+") ? "A" : "M"), h("b", base(f.path)), h("span.mut", dir(f.path)), h("span.push", sum(M.count([f]))),
        press("ic", f.staged ? `Unstage ${base(f.path)}` : `Stage ${base(f.path)}`, () => A.stage(f), icon(f.staged ? "remove" : "add"))),
        f.rows.map((r) => {
          if (r.sign !== "+") was++;
          if (r.sign !== "-") is++;
          return [
            h(`.cl${r.sign === "+" ? ".ad" : r.sign === "-" ? ".rm" : ""}${S.writing?.row === r.id ? ".over" : ""}`, { key: r.id, grow: r.fresh ? "h" : null },
              h("span.no", String(r.sign === "-" ? was : is)), h("span.sg", r.sign || " "), h("code", coded(r.text)),
              named("pl", press("pl", `Comment on line ${r.sign === "-" ? was : is} of ${base(f.path)}`, () => A.write(f.path, r), icon("add")), { "data-g": `pl-${r.id}` })),
            ...wt.notes.filter((n) => n.row === r.id).map((n) => noteOf(wt, n)),
            S.writing?.row === r.id && writing(),
          ];
        }));
    };
    const pageOf = (wt) => {
      if (wt.page.kind === "file")
        return [h(".bar", h("b", base(wt.page.path)), h("span.mut", dir(wt.page.path))), h(".code", { key: `f-${wt.id}-${wt.page.path}`, keep: `f-${wt.id}-${wt.page.path}`, tabindex: 0, role: "region", "aria-label": wt.page.path }, M.text(wt, wt.page.path).map((l, i) => h(".cl", { key: i }, h("span.no", String(i + 1)), h("span.sg", " "), h("code", coded(l)))))];
      const drafts = M.drafts(wt);
      return [
        h(".bar", h("b", "Not committed"), h("span.mut.far", `${wt.files.length} ${wt.files.length === 1 ? "file" : "files"}`), h("span.far", sum(M.count(wt.files))), h("span.push", ""),
          drafts.length > 0 && named("send", press("btn", `Send ${drafts.length} ${drafts.length === 1 ? "comment" : "comments"}`, A.send, `Send ${drafts.length} ${drafts.length === 1 ? "comment" : "comments"}`), { "data-g": "send" })),
        h(".code", { key: `c-${wt.id}`, keep: `c-${wt.id}` }, wt.files.length ? [...wt.files].sort((a, b) => b.staged - a.staged).map((f) => fileOf(wt, f)) : h(".none", "No changes.")),
      ];
    };
    const body = () => {
      const wt = M.here();
      if (wt.tab === "page") return pageOf(wt);
      const t = S.tabs[wt.tab];
      return t ? h(".term", { key: t.id, keep: t.id, end: 1, tabindex: 0, role: "region", "aria-label": `Terminal ${t.title}` }, terminal(t)) : h(".none", { key: "none" }, "No tab is open here.");
    };

    const side = () => {
      const wt = M.here();
      const files = [...wt.files].sort((a, b) => b.staged - a.staged);
      const tree = (paths, pre) => {
        const dirs = [...new Set(paths.filter((p) => p.slice(pre.length).includes("/")).map((p) => p.slice(pre.length).split("/")[0]))].sort();
        const pad = `padding-left:${12 + 16 * (pre.split("/").length - 1)}px`;
        return [
          ...dirs.flatMap((d) => {
            const key = `${wt.id}:${pre}${d}`;
            const shut = S.folders[key];
            return [named(key, press("row.dir", `Folder ${d}`, () => A.folder(key), h("span.lead", icon(shut ? "chevron-right" : "chevron-down")), h("span.name", d)), { grow: "h", style: pad, "aria-expanded": String(!shut) }), ...(shut ? [] : tree(paths.filter((p) => p.startsWith(`${pre}${d}/`)), `${pre}${d}/`))];
          }),
          ...paths.filter((p) => !p.slice(pre.length).includes("/")).sort().map((p) => {
            const f = wt.files.find((x) => x.path === p);
            const mark = f && (f.rows.every((r) => r.sign === "+") ? "A" : "M");
            return named(p, press(`row${wt.tab === "page" && wt.page.kind === "file" && wt.page.path === p ? ".sel" : ""}`, `File ${p}`, () => A.file(p), h("span.lead", ""), h("span.name", base(p)), mark && h(`span.git.${mark}`, mark)), { grow: "h", style: pad });
          }),
        ];
      };
      const group = (title, list) =>
        list.length > 0 && h(".grp", { key: title, grow: "h" }, h(".sh", `${title} ${list.length}`), list.map((f) => {
          const talk = wt.notes.filter((n) => n.path === f.path).length;
          const mark = f.rows.every((r) => r.sign === "+") ? "A" : "M";
          return named(f.path, press(`row${wt.tab === "page" && wt.page.kind === "changes" && wt.page.path === f.path ? ".sel" : ""}`, `Changes of ${f.path}`, () => A.changes(f.path), h(`span.lead.${mark}`, mark), h("span.name", base(f.path)), h("span.mut.where", dir(f.path)), h("span.git", talk > 0 && icon("comment"), sum(M.count([f])))), { grow: "h", "data-g": `ch-${f.path}` });
        }));
      return h(".side", { key: "side", grow: M.small() ? null : "w" }, h(".in",
        h(".shead", press(`sd${S.side === "files" ? ".on" : ""}`, "Files", () => S.side !== "files" && A.side("files"), "Files"), named("sd2", press(`sd${S.side === "changes" ? ".on" : ""}`, "Changes", () => S.side !== "changes" && A.side("changes"), "Changes ", h("i", String(wt.files.length))), { "data-g": "sd-changes" }), h(".drag", ""),
          M.small() ? named("sx", press("cap", "Close the sidebar", () => A.side(), icon("close")), { "data-g": "side-x" }) : caps()),
        S.side === "files"
          ? h(".list", { key: `l-${wt.id}`, keep: `l-${wt.id}` }, tree(M.paths(wt), ""))
          : h(".list", { key: `g-${wt.id}`, keep: `g-${wt.id}` }, wt.files.length ? [group("Staged", files.filter((f) => f.staged)), group("Not staged", files.filter((f) => !f.staged))] : h(".none", "No changes."))));
    };

    const over = () => {
      const m = S.menu;
      const t = m?.tab && S.tabs[m.tab];
      const away = () => named("away", press("ic.push", "Close", A.dismiss, icon("close")), { "data-g": "dismiss" });
      const scrim = (...kids) => [h(".scrim", { key: "scrim", onclick: A.dismiss }, ""), ...kids];
      if (m?.kind === "confirm")
        return scrim(h(".dialog", { key: "confirm", grow: "f", role: "alertdialog", "aria-label": `Close a ${t.status} agent?` }, h("b", `Close a ${t.status} agent?`),
          h("p", t.status === "working" ? `${NAMES[t.kind]} is still working in ${M.label(t)}. Closing the tab stops it.` : `${NAMES[t.kind]} waits for your answer in ${M.label(t)}. Closing the tab stops it.`),
          h(".two", named("no", press("btn.line", "Cancel", A.dismiss, "Cancel"), { "data-g": "dismiss" }), press("btn.line.red", "Close tab", A.confirm, "Close tab"))));
      if (m?.kind === "new")
        return scrim(h(".picker", { key: "new", grow: "f", role: "group", "aria-label": "New tab" }, h(".q", "New tab", away()), Object.entries(NAMES).map(([kind, name]) => named(kind, press("row", name, () => A.newTab(kind), icon(kindIcon(kind), "harness"), h("span.name", name)), { "data-g": `new-${kind}` }))));
      if (m?.kind === "send") {
        const all = M.here().tabs.map((id) => S.tabs[id]).filter((x) => x.kind !== "shell");
        const row = (x, when, does) => named(`${x.id}${when}`, does ? press("row", `${x.title}, ${when}`, does, icon(x.kind, "harness"), h("span.name", x.title), h("span.git", when)) : h(".row.off", icon(x.kind, "harness"), h("span.name", x.title), h("span.git", when)), does && { "data-g": "to" });
        return scrim(h(".picker", { key: "send", grow: "f", role: "group", "aria-label": "Send comments to" }, h(".q", all.length ? "Send comments to" : "No agent runs in this worktree", away()),
          all.flatMap((x) => (x.status === "blocked" ? [row(x, "Waits for your answer")] : x.status === "working" ? [row(x, "Working · when it is done", () => A.sendTo(x)), row(x, "Working · now", () => A.sendTo(x, true))] : [row(x, "Now", () => A.sendTo(x, true))]))));
      }
      if (!S.pop) return [];
      const [name, account, windows] = LIMITS[S.pop];
      return [h(`.pop.${S.pop}`, { key: S.pop, grow: "f", role: "group", "aria-label": `${name}: ${windows.map(([l, u, r]) => `${l} ${u} percent, ${r}`).join("; ")}` }, h(".ph", icon(S.pop), h("b", name), h("span.push.mut", "3m ago")), h(".acc", account),
        windows.map(([l, used, reset]) => h(".win", h("span", l), h("b", `${used}%`), h("span.mut", reset), h("i", { style: `--u:${used / 100}` }, ""))))];
    };

    const desk = () => {
      const all = M.agents();
      const n = (s) => all.filter((t) => t.status === s).length;
      const told = [["blocked", "blocked"], ["working", "working"], ["done", "done"]].filter(([s]) => n(s)).map(([s, w]) => `${n(s)} ${w}`).join(" · ");
      return [h("p.told", "Your agents are still running."), h("p.mut", told), h(".taskbar", named("tray", press("tray", "The zookeepr icon beside the clock: open the window", A.openWindow, h("img", { src: "assets/zookeepr-tray.svg", alt: "" }), n("blocked") > 0 && h("span.dot", "")), { "data-g": "tray" }), h("span", "14:32"))];
    };
    const toast = () =>
      S.toast && [h(".toast", { key: S.toast.id, grow: "t", "data-g": `toast-${S.toast.tab}` }, press("tm", `Notification: ${S.toast.title}. ${S.toast.body}`, () => A.reveal(S.toast.tab), h("span.hd", h("img", { src: "assets/zookeepr-tray.svg", alt: "" }), "zookeepr"), h("b", S.toast.title), h("span", S.toast.body), h("span.by", S.toast.by)), press("x", "Close the notification", A.untoast, icon("close")))];

    // Lists have one stop for Tab; the arrow keys go through them.
    const rove = (frame) => {
      for (const list of frame.querySelectorAll(".rail, .panel, .strip, .code, .list")) {
        const all = [...list.querySelectorAll("button")];
        const now = all.includes(list._at) ? list._at : all.find((b) => b.matches(".on, .sel")) || all[0];
        for (const b of all) if (b.tabIndex !== (b === now ? 0 : -1)) b.tabIndex = b === now ? 0 : -1;
      }
    };

    const frame = document.querySelector(".frame");
    return {
      frame,
      draw() {
        const focus = frame.contains(document.activeElement) ? document.activeElement : null;
        // A terminal at its end stays there while lines come.
        const term = frame.querySelector(".term");
        const end = term && term.scrollTop + term.clientHeight >= term.scrollHeight - 24;
        patch(frame, [
          h(`.app${S.open ? "" : ".gone"}${S.panel ? "" : ".nopanel"}`, { key: "app", "aria-hidden": S.open ? null : "true" },
            h(".rail", { key: "rail", role: "group", "aria-label": "Systems and limits" }, rail()),
            S.panel && h(".panel", { key: "panel", grow: M.small() ? null : "w", role: "group", "aria-label": "Projects and agents" }, h(".in", panel())),
            h(".work", { key: "work" }, h(".strip", { key: "strip", role: "group", "aria-label": "Tabs" }, strip()), h(".body", { key: "body" }, body())),
            S.side && side(),
            h(".over", { key: "over" }, over())),
          !S.open && h(".desk", { key: "desk" }, desk()),
          h(".toasts", { key: "toasts" }, toast()),
        ]);
        frame.querySelector(".app").inert = !S.open;
        const now = frame.querySelector(".term");
        if (now && now === term && end) now.scrollTop = now.scrollHeight;
        if (S.goto) {
          const code = frame.querySelector(".code");
          const at = code?.querySelector(`[data-path="${S.goto}"]`);
          if (at) code.scrollTop = at.offsetTop - code.offsetTop;
          S.goto = null;
        }
        if (S.show) {
          const row = frame.querySelector(`[data-g="w-${S.show}"]`);
          const lists = row?.closest(".lists");
          // Only where it is out of sight, and never while a pointer is on the lists.
          if (lists && !lists.matches(":hover")) {
            const low = row.offsetTop - lists.offsetTop + 30 - lists.clientHeight;
            if (row.offsetTop - lists.offsetTop < lists.scrollTop || low > lists.scrollTop) lists.scrollTop = Math.max(0, low);
          }
          S.show = null;
        }
        const field = frame.querySelector("textarea");
        if (field && S.writing && !field.closest("[inert]") && field._for !== S.writing.row) {
          field._for = S.writing.row;
          field.value = S.writing.text;
          field.focus({ preventScroll: true });
          field.select();
          const code = field.closest(".code");
          requestAnimationFrame(() => {
            const gone = field.getBoundingClientRect().bottom + 12 - code.getBoundingClientRect().bottom;
            if (gone > 0) code.scrollTop += gone;
          });
        }
        rove(frame);
        // What had the focus went: the first thing of what came, else the window.
        const lost = focus && (!frame.contains(document.activeElement) || !focus.isConnected || focus.closest("[inert]"));
        const box = frame.querySelector(".dialog button, .picker button");
        if (box && !box.closest("[inert]") && box !== this.box && focus) box.focus({ preventScroll: true });
        else if (lost) (frame.querySelector(".tray") || frame).focus({ preventScroll: true });
        this.box = box;
        quiet = false;
      },
    };
  };
})();
