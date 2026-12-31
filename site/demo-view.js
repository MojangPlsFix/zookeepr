// What the window shows, made from the state (demo-model.js): the rail, the panel, the tabs, a terminal, a file or the
// changes, and the sidebar. Signs, words, order and sizes are the app's (docs/ui/ui-spec.toml).
"use strict";
Demo.view = (M) => {
  const { S, A, W, NAMES } = M;
  const { ENVS, LIMITS } = W;
  const { h, icon, press, named, patch, status, sum, ahead, STATUS, kindIcon, own, base, dir, coded, said, withMenu, moves } = Demo.draw;
  const say = Demo.say;

  const rail = () => {
    const env = (id) => {
      const of = M.agents().filter((t) => S.wt[t.wt].env === id);
      const asks = of.filter((t) => t.status === "blocked").length;
      return named(id, press(`rb${S.env === id ? ".on" : ""}`, `${ENVS[id].name}${asks ? `, ${asks} ${asks > 1 ? "wait" : "waits"} for you` : ""}`, () => A.env(id),
        ENVS[id].icon ? icon(ENVS[id].icon) : h("span.srv", "BU"),
        asks ? h("b.badge", String(asks)) : of.some((t) => t.status === "done") && h("span.ddot", "")), { "data-g": `env-${id}`, title: ENVS[id].name, "aria-pressed": String(S.env === id) });
    };
    const meter = (id) => {
      const used = LIMITS[id][2][0][1];
      return named(id, press(`meter${used > 80 ? ".warn" : ""}${S.pop === id ? ".on" : ""}`, `${LIMITS[id][0]}, ${used} percent used`, () => A.pop(id), icon(id === "codex" ? "openai" : id), h("span", `${used}%`)), { "data-g": `pop-${id}`, "aria-expanded": String(S.pop === id) });
    };
    return [env("win"), env("wsl"), env("ssh"), h(".rb.off", icon("add")), h(".sp", ""), meter("claude"), meter("codex"), meter("copilot"), h(".rule", ""), h(".rb.off", icon("config"))];
  };

  // Who an agent is: always its own logo, and the worktree it works in.
  const agentName = (t, away) => {
    const wt = S.wt[t.wt];
    return [icon(kindIcon(t.kind), "harness"), h("span.name", M.label(t)), wt.name !== wt.branch && h("span.branch", wt.branch), away && h("span.env", ENVS[wt.env].name)];
  };
  const panel = () => {
    const waiting = M.attention();
    const env = ENVS[S.env];
    const pinned = S.pins.map((id) => S.tabs[id]);
    const rowOf = (wt) => {
      const tabs = M.terminals(wt).filter((t) => t.kind !== "shell");
      const st = ["blocked", "error", "done", "working", "resuming", "idle"].find((s) => tabs.some((t) => t.status === s));
      return withMenu("worktree", wt.id, named(`w-${wt.id}`, press(`row${M.here().id === wt.id ? ".sel" : ""}`, `${wt.name}${st ? `, ${STATUS[st]}` : ""}`, () => A.go(wt.id),
        h("span.lead", status(st)), wt.icon && own(wt, "", "pico"), h("span.name", wt.name), wt.name !== wt.branch && h("span.branch", wt.branch),
        h("span.git", wt.files.length > 0 && sum(M.count(wt.files)), ahead(wt.marks))), { grow: "h", "data-g": `w-${wt.id}` }),
        press("dots", "New worktree", () => A.newWorktree(wt.project), icon("add")));
    };
    const inside = (name) => {
      const all = M.agents().filter((t) => S.wt[t.wt].project === name);
      const asks = all.filter((t) => t.status === "blocked").length;
      return h("span.git", asks > 0 && h("span.asks", String(asks)), all.some((t) => t.status === "done") && status("done"));
    };
    return [
      h(".phead", env.name, named("hide", press("tool", say("tooltip_hide_panel"), A.panel, icon("panel-toggle")))),
      h(".filter.off", icon("search"), "Search everything"),
      h(".lists",
        pinned.length > 0 && h(".pins", { key: "pins", grow: "h" }, h(".sh", `${say("section_pinned")} ${pinned.length}`),
          pinned.map((t) => h(".rw", { key: `p-${t.id}`, grow: "h", "data-menu": `tab:${t.id}` }, press(`row${M.shown(t) ? ".cur" : ""}`, `${say("section_pinned")}: ${M.title(t)}${t.status ? `, ${STATUS[t.status]}` : ""}`, () => A.reveal(t.id),
            h("span.lead", status(t.status)), own(t, kindIcon(t.kind), "harness"), h("span.name", t.kind === "shell" ? M.title(t) : M.label(t)), t.kind === "shell" && h("span.env", M.label(t))),
            press("pinned", say("tooltip_unpin_tab"), () => A.pin(t.id), icon("pinned"))))),
        waiting.length > 0 && h(".attn", { key: "attn", grow: "h" }, h(".sh", `${say("section_attention")} ${waiting.length}`, waiting.some((t) => t.status === "done") && named("read", press("dots.read", say("action_mark_read"), A.read, icon("check-all")))),
          waiting.map((t) => withMenu("tab", t.id, named(t.id, press(`att${M.shown(t) ? ".cur" : ""}`, `${M.label(t)}, ${STATUS[t.status]}: ${t.msg}`, () => A.reveal(t.id),
            status(t.status), h("span.who", agentName(t, S.wt[t.wt].env !== S.env)), h("span.t", t.ago), h("span.msg", t.msg)), { grow: "h", "data-g": `att-${t.id}` })))),
        h(".tree", { key: "tree" }, h(".sh", `${say("section_projects")} ${env.projects.length}`),
          env.projects.map(([name]) => {
            const it = S.projects[name];
            const all = Object.values(S.wt).filter((w) => w.project === name);
            return h(".proj", { key: name },
              withMenu("project", name, named(name, press("row.project", `${it.name}, ${S.folded[name] ? "show" : "hide"} its worktrees`, () => A.fold(name),
                h("span.lead", icon(S.folded[name] ? "chevron-right" : "chevron-down")), own(it, "folder", "pico"), h("span.name", it.name), S.folded[name] && inside(name)), { "data-g": `p-${name}`, "aria-expanded": String(!S.folded[name]) }),
                press("dots", "New worktree", () => A.newWorktree(name), icon("add"))),
              ...(S.folded[name] ? [] : all.map(rowOf)));
          }))),
      h(".agents", h(".sh", `${say("section_agents")} ${M.agents().length}`),
        M.agents().map((t) => withMenu("tab", t.id, named(t.id, press(`row${M.shown(t) ? ".cur" : ""}`, `${M.label(t)}, ${NAMES[t.kind]}, ${STATUS[t.status]}`, () => A.reveal(t.id),
          h("span.lead", status(t.status)), agentName(t, S.wt[t.wt].env !== S.env), h("span.t", t.ago)), { grow: "h" })))),
    ];
  };

  const caps = () => [!M.small() && h(".cap.off", icon("minimize")), !M.small() && h(".cap.off", icon("maximize")), named("close", press("cap.close", "Close the window", A.closeWindow, icon("window-close")), { "data-g": "close" })];
  const strip = () => {
    const wt = M.here();
    const tab = (id) => {
      const on = wt.tab === id;
      const t = S.tabs[id];
      const file = !t && wt.page.kind === "file";
      const name = t ? M.title(t) : file ? base(wt.page.path) : "Changes";
      const pin = S.pins.includes(id);
      return h(`.tab${on ? ".on" : ""}${pin ? ".pin" : ""}`, { key: id, "data-g": `tab-${id}`, "data-tab": id, "data-menu": t ? `tab:${id}` : "page:" },
        press("tb", `Tab ${name}${t?.status ? `, ${STATUS[t.status]}` : ""}`, () => A.tab(id), t ? own(t, kindIcon(t.kind)) : icon(file ? "file" : "diff"), h("span.title", name), t?.status !== "idle" && status(t?.status)),
        pin ? named("x", press("pinned", say("tooltip_unpin_tab"), () => A.pin(id), icon("pinned"))) : named("x", press("x", `Close the tab ${name}`, () => A.closeTab(id), icon("close"))));
    };
    const walk = (step) => {
      const where = M.way(step);
      const [back, forward] = Demo.words[where ? "tooltip_go" : "tooltip_nowhere"];
      return named(`walk${step}`, press("arrow", (step < 0 ? back : forward).replace("{place}", where), () => A.walk(step), icon(step < 0 ? "arrow-left" : "arrow-right")), { disabled: !where });
    };
    const [left, right] = S.pins.some((id) => wt.tabs.includes(id)) ? [0, (S.hidden?.[0] || 0) + (S.hidden?.[1] || 0)] : S.hidden || [0, 0];
    const more = (n, side) => n > 0 && named(side, press(`tmore.${side}`, say(`{n} more ${n > 1 ? "tabs" : "tab"}`, { n }), () => view.reach(side), icon2(side), `+${n}`));
    const icon2 = () => status(["blocked", "error", "done"].find((s) => S.hiddenIds?.some((id) => S.tabs[id]?.status === s)));
    return [
      walk(-1), walk(1),
      !S.panel && named("show", press("lone", say("tooltip_show_panel"), A.panel, icon("panel-toggle"), !M.narrow() && h("span", wt.name)), { "data-g": "panel", grow: M.small() ? null : "l" }),
      h(".tabsof", { key: "tabs" }, more(left, "left"), h(".tscroll", { key: "scroll" }, wt.tabs.map(tab)), more(right, "right")),
      named("add", press("add", say("tooltip_new_tab"), (e) => A.plus(Demo.under(e.currentTarget)), icon("add")), { "data-g": "add", "aria-haspopup": "menu", "aria-expanded": String(S.menu?.kind === "new") }),
      h(".drag", ""),
      named("files", press(`diff${S.side ? ".open" : ""}`, `Files and changes, ${S.side ? "open" : "closed"}`, () => A.side(), icon("files"), wt.files.length > 0 && sum(M.count(wt.files))), { "data-g": "files", "aria-expanded": String(!!S.side) }),
      ...(S.side && !M.small() ? [] : caps().map((cap) => cap && named(cap.props.key, cap, { grow: M.small() ? null : "l" }))),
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
  // The field comes first, so that Tab goes from it to Save and Drop, which stand above it.
  const writing = () =>
    h(".note.write", { key: "write", grow: "h" },
      h("textarea", { key: "text", rows: 2, "aria-label": "Your comment", maxlength: 300, oninput: (e) => A.typed(e.target.value) }),
      h(".nh", h("span.mut", `Line ${S.writing.line}`), h("span.push", ""),
      h("button.btn", { "data-g": "save", does: A.save, disabled: !S.writing.text.trim(), "aria-label": "Save the comment" }, "Save"), named("drop", press("ic", "Drop the comment", A.unwrite, icon("close")), { "data-g": "drop" })));
  // Where the words that are looked for stand in a row. The letters are all as wide as each other.
  let hits = [];
  const marks = (row) => hits.map((x, i) => x.row === row && h(`i.hit${i === S.find.at ? ".now" : ""}`, { key: `hit${x.at}`, style: `left:${x.at}ch;width:${S.find.text.length}ch` }, "")).filter(Boolean);
  const isNew = (f) => f.rows.every((r) => r.sign === "+");
  const fileOf = (wt, f) => {
    let [was, is] = [0, 0];
    const shut = !!S.shut[`${wt.id}:${f.path}`];
    return h(".fd", { key: f.path }, h(".file", { "data-path": f.path, "data-menu": `file:${f.path}` },
      named("fold", press("fold", `${Demo.words.tooltip_fold[+shut].split("  ")[0]} ${base(f.path)}`, () => A.shut(f.path), icon(shut ? "chevron-right" : "chevron-down"), h(`span.${isNew(f) ? "A" : "M"}`, isNew(f) ? "A" : "M"), h("b", base(f.path)), h("span.mut", dir(f.path)), h("span.push", sum(M.count([f])))), { "aria-expanded": String(!shut), "data-g": `un-${f.path}` }),
      press("ic", f.staged ? `Unstage ${base(f.path)}` : `Stage ${base(f.path)}`, () => A.stage(f), icon(f.staged ? "remove" : "add"))),
      !shut &&
      f.rows.map((r) => {
        const line = r.sign === "-" ? was + 1 : is + 1;
        if (r.sign !== "+") was++;
        if (r.sign !== "-") is++;
        return [
          h(`.cl${r.sign === "+" ? ".ad" : r.sign === "-" ? ".rm" : ""}${S.writing?.row === r.id ? ".over" : ""}`, { key: r.id, grow: r.fresh ? "h" : null },
            h("span.no", String(r.sign === "-" ? was : is)), h("span.sg", r.sign || " "), h("code", marks(r.id), coded(r.text)),
            named("pl", press("pl", `Comment on line ${r.sign === "-" ? was : is} of ${base(f.path)}`, () => A.write(f.path, r, line), icon("add")), { "data-g": `pl-${r.id}` })),
          ...wt.notes.filter((n) => n.row === r.id).map((n) => noteOf(wt, n)),
          S.writing?.row === r.id && writing(),
        ];
      }));
  };
  // What is looked for on the page: over its upper right corner, as in a browser.
  const findLine = () =>
    S.find && h(".find", { key: "find", grow: "f" }, icon("search"), h("input", { key: "in", "data-focus": S.find.text, "aria-label": say(M.here().page.kind === "file" ? "find_in_file" : "find_in_changes"), placeholder: say(M.here().page.kind === "file" ? "find_in_file" : "find_in_changes"), oninput: (e) => A.findText(e.target.value) }),
      h("span.mut", S.find.text ? (hits.length ? `${S.find.at + 1} of ${hits.length}` : "No match") : ""),
      named("up", press("ic", "Previous match", () => A.findNext(-1), icon("chevron-up")), { disabled: !hits.length }), named("down", press("ic", "Next match", () => A.findNext(1), icon("chevron-down")), { disabled: !hits.length }));
  const pageOf = (wt) => {
    if (wt.page.kind === "file")
      return [h(".bar", h("b", base(wt.page.path)), h("span.mut", dir(wt.page.path)), h("span.push", ""), h(".ic.off", icon("more"))), findLine(), h(".code", { key: `f-${wt.id}-${wt.page.path}`, keep: `f-${wt.id}-${wt.page.path}`, tabindex: 0, role: "region", "aria-label": wt.page.path }, M.text(wt, wt.page.path).map((l, i) => h(".cl", { key: i, "data-line": i + 1 }, h("span.no", String(i + 1)), h("span.sg", " "), h("code", marks(i), coded(l)))))];
    const n = M.drafts(wt).length;
    const send = `Send ${n} ${n === 1 ? "comment" : "comments"}`;
    return [
      h(".bar", h("b", "Not committed"), h("span.mut.far", `${wt.files.length} ${wt.files.length === 1 ? "file" : "files"}`), h("span.far", sum(M.count(wt.files))), h("span.push", ""),
        n > 0 && named("send", press("btn", send, (e) => A.send(Demo.under(e.currentTarget)), send), { "data-g": "send", "aria-haspopup": "menu" }),
        named("prev", press("ic", "Previous change", () => A.step(-1), icon("chevron-up"))), named("next", press("ic", "Next change", () => A.step(1), icon("chevron-down"))),
        h(".ic.off.far", icon("whitespace")), h(".ic.off.far", icon("split-view")), h(".ic.off.far", icon("more"))),
      findLine(),
      h(".code", { key: `c-${wt.id}`, keep: `c-${wt.id}` }, wt.files.length ? inOrder(wt.files).map((f) => fileOf(wt, f)) : h(".none", "No changes.")),
    ];
  };
  const notice = () =>
    S.notice && h(".notice", { key: S.notice.id, role: "status" }, h("span", S.notice.text), h("span.push", ""), S.notice.action && named("act", press("say", S.notice.action, A.act, S.notice.action)), named("bye", press("say", say("notice_dismiss"), A.unnotice, say("notice_dismiss"))));
  const body = () => {
    const wt = M.here();
    hits = M.hits();
    if (S.vars) return variables();
    if (wt.tab === "page") return pageOf(wt);
    const t = S.tabs[wt.tab];
    return t ? h(".term", { key: t.id, keep: t.id, end: 1, tabindex: 0, role: "region", "aria-label": `Terminal ${M.title(t)}` }, terminal(t)) : h(".none", { key: "none" }, "No tab is open here.");
  };

  // Staged first; in each folder the folders, then its files.
  const inOrder = (files) => {
    const key = (f) => f.path.split("/").map((part, i, all) => (i < all.length - 1 ? "0" : "1") + part.toLowerCase()).join("/");
    return [...files].sort((a, b) => b.staged - a.staged || (key(a) < key(b) ? -1 : 1));
  };

  const side = () => {
    const wt = M.here();
    const files = inOrder(wt.files);
    const tree = (paths, pre) => {
      const dirs = [...new Set(paths.filter((p) => p.slice(pre.length).includes("/")).map((p) => p.slice(pre.length).split("/")[0]))].sort();
      const pad = `padding-left:${12 + 16 * (pre.split("/").length - 1)}px`;
      return [
        ...dirs.flatMap((d) => {
          const key = `${wt.id}:${pre}${d}`;
          const shut = S.folders[key];
          return [named(key, press("row.dir", `Folder ${d}`, () => A.folder(key), h("span.lead", icon(shut ? "chevron-right" : "chevron-down")), h("span.name", d), paths.some((p) => p.startsWith(`${pre}${d}/`) && wt.files.some((f) => f.path === p)) && h("span.git", h("i.dot", ""))), { grow: "h", style: pad, "aria-expanded": String(!shut) }), ...(shut ? [] : tree(paths.filter((p) => p.startsWith(`${pre}${d}/`)), `${pre}${d}/`))];
        }),
        ...paths.filter((p) => !p.slice(pre.length).includes("/")).sort().map((p) => {
          const f = wt.files.find((x) => x.path === p);
          const mark = f && (isNew(f) ? "A" : "M");
          return withMenu("file", p, named(p, press(`row${wt.tab === "page" && wt.page.kind === "file" && wt.page.path === p ? ".sel" : ""}`, `File ${p}`, () => A.file(p), h(`span.lead.${mark || ""}`, mark || ""), h("span.name", base(p))), { grow: "h", style: pad }));
        }),
      ];
    };
    // The changed files stand under their folders, which fold, or as a list. One order for both, and for the page.
    const group = (title, list) => {
      const row = (f, level, where) => {
        const talk = wt.notes.filter((n) => n.path === f.path).length;
        const mark = isNew(f) ? "A" : "M";
        return withMenu("file", f.path, named(f.path, press(`row${wt.tab === "page" && wt.page.kind === "changes" && wt.page.path === f.path ? ".sel" : ""}`, `Changes of ${f.path}`, () => A.changes(f.path), h(`span.lead.${mark}`, mark), h("span.name", base(f.path)), where && h("span.mut.where", dir(f.path)), h("span.git", talk > 0 && icon("comment"), sum(M.count([f])))), { grow: "h", style: `padding-left:${12 + 16 * level}px`, "data-g": `ch-${f.path}` }),
          press("dots", f.staged ? "Unstage" : "Stage", () => A.stage(f), icon(f.staged ? "remove" : "add")));
      };
      const under = (files, pre, level) => {
        const inside = files.filter((f) => f.path.slice(pre.length).includes("/"));
        const dirs = [...new Set(inside.map((f) => f.path.slice(pre.length).split("/")[0]))];
        return [
          ...dirs.flatMap((name) => {
            let whole = `${pre}${name}`;
            const here = inside.filter((f) => f.path.startsWith(`${whole}/`));
            // One that holds nothing but a folder stands in one row with it.
            const next = () => new Set(here.map((f) => f.path.slice(whole.length + 1).split("/").slice(0, -1)[0]));
            for (let only = next(); only.size === 1 && !only.has(undefined); only = next()) whole += `/${[...only][0]}`;
            const key = `${wt.id}!${title}/${whole}`;
            const shut = S.folders[key];
            return [
              named(key, press("row.dir", `Folder ${whole}`, () => A.folder(key), h("span.lead", icon(shut ? "chevron-right" : "chevron-down")), h("span.name", whole.slice(pre.length))), { grow: "h", style: `padding-left:${12 + 16 * level}px`, "data-g": `fo-${key}`, "aria-expanded": String(!shut) }),
              ...(shut ? [] : under(here, `${whole}/`, level + 1)),
            ];
          }),
          ...files.filter((f) => !inside.includes(f)).map((f) => row(f, level)),
        ];
      };
      return list.length > 0 && h(".grp", { key: title, grow: "h" }, h(".sh", `${title} ${list.length}`), S.asList ? list.map((f) => row(f, 0, true)) : under(list, "", 0));
    };
    // `client.ts:7` opens a file at that line; an empty field has the files opened last.
    const [, sought, line] = S.seek.trim().toLowerCase().match(/^(?:\.\/)?(.*?)(?::(\d+)(?::\d+)?)?$/);
    const onPage = wt.tab === "page" && wt.page.kind === "file" && wt.page.path;
    const last = S.last.filter((x) => x.wt === wt.id && x.path !== onPage).slice(0, 5);
    const hit = (p, end) => withMenu("file", p, named(`s-${p}`, press("row", `File ${p}`, () => A.file(p, +line || 0), h("span.name", base(p)), h("span.mut.where", dir(p)), h("span.git", end)), { style: "padding-left:12px" }));
    const files_ = () => {
      if (sought) {
        const found = M.paths(wt).filter((p) => p.toLowerCase().includes(sought));
        const rank = (p) => (base(p).toLowerCase().startsWith(sought) ? 0 : 1) - last.some((x) => x.path === p) / 2;
        return found.length ? found.sort((a, b) => rank(a) - rank(b)).map((p) => hit(p, line && `line ${line}`)) : h(".none", "No match");
      }
      const ago = (at) => (Date.now() - at < 60000 ? "now" : `${Math.floor((Date.now() - at) / 60000)}m`);
      return [last.length > 0 && h(".grp", { key: "last" }, h(".sh", say("files_last_opened")), last.map((x) => hit(x.path, ago(x.at)))), h(".tr", { key: "tree" }, tree(M.paths(wt), ""))];
    };
    return h(".side", { key: "side", grow: M.small() ? null : "w" }, h(".in",
      h(".shead", press(`sd${S.side === "files" ? ".on" : ""}`, "Files", () => S.side !== "files" && A.side("files"), "Files"), named("sd2", press(`sd${S.side === "changes" ? ".on" : ""}`, "Changes", () => S.side !== "changes" && A.side("changes"), "Changes ", h("i", String(wt.files.length))), { "data-g": "sd-changes" }), h(".drag", ""),
        M.small() ? named("sx", press("cap", "Close the sidebar", () => A.side(), icon("close")), { "data-g": "side-x" }) : caps()),
      S.side === "files"
        ? [h(".seek", { key: "seek" }, icon("search"), h("input", { key: "in", value: S.seek, placeholder: "Find a file", "aria-label": "Find a file", oninput: (e) => A.seek(e.target.value) })), h(".list", { key: `l-${wt.id}`, keep: `l-${wt.id}` }, files_())]
        : [h(".against", { key: "ag" }, h("span.on", "Not committed"), h("span.off", "Against main ", icon("chevron-down")), press("lm", "More", (e) => Demo.menuUnder(e.currentTarget, "changes", wt.id), icon("more"))), h(".list", { key: `g-${wt.id}`, keep: `g-${wt.id}` }, wt.files.length ? [group("Staged", files.filter((f) => f.staged)), group("Not staged", files.filter((f) => !f.staged))] : h(".none", "No changes."))]));
  };

  const { over, desk, toast } = Demo.over(M);
  const variables = M.page;

  // Lists have one stop for Tab; the arrow keys go through them.
  const rove = (frame) => {
    for (const list of frame.querySelectorAll(".rail, .panel, .strip, .code, .list")) {
      const stops = Demo.stops(list);
      const now = stops.includes(list._at) ? list._at : stops.find((b) => b.matches(".on, .sel")) || stops[0];
      for (const b of list.querySelectorAll("button:not(.dots, .pl, .note.write button)")) if (b.tabIndex !== (b === now ? 0 : -1)) b.tabIndex = b === now ? 0 : -1;
    }
  };

  const frame = document.querySelector(".frame");
  const touch = matchMedia("(hover: none)");
  const wtTab = () => `${M.here().id}/${M.here().tab}`;
  const top = (code, el) => el.getBoundingClientRect().top - code.getBoundingClientRect().top;
  // The first line of each change.
  const firsts = (code) => [...(code?.querySelectorAll(".cl.ad, .cl.rm") || [])].filter((r) => !r.previousElementSibling?.matches(".ad, .rm, .note"));
  const view = {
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
          h(".work", { key: "work" }, h(".strip", { key: "strip", role: "group", "aria-label": "Tabs" }, strip()), notice(), h(".body", { key: "body" }, body(), S.pill && h(".pill", { key: S.pill.id }, S.pill.text))),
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
        const all = S.goto === "next" || S.goto === "prev" ? firsts(code) : [];
        const at = S.goto === "hit" ? code?.querySelector(".hit.now") : S.goto === "next" ? all.find((r) => top(code, r) > 40) : S.goto === "prev" ? all.findLast((r) => top(code, r) < 30) : code?.querySelector(S.goto.startsWith("line-") ? `[data-line="${S.goto.slice(5)}"]` : `[data-path="${CSS.escape(S.goto)}"]`);
        const y = at && top(code, at);
        if (at?.matches(".file")) code.scrollTop += top(code, at.parentNode);
        else if (at && (S.goto !== "hit" || y < 72 || y > code.clientHeight - 30)) code.scrollTop += y - 36;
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
      for (const input of frame.querySelectorAll("input, textarea.vi")) {
        // A field that opens has the keys; the one that finds files says what is looked for also after "Start over".
        const words = input.getAttribute("data-focus");
        if (words !== null && !input._open) {
          input._open = true;
          input.value = words;
          if (!input.closest(".dialog") || !touch.matches) input.focus({ preventScroll: true }), input.select();
        } else if (input.hasAttribute("data-value")) {
          if (input !== document.activeElement && input.value !== input.dataset.value) input.value = input.dataset.value;
        } else if (words === null && input !== document.activeElement && input.value !== S.seek) input.value = S.seek;
      }
      // What had the focus is there but was moved, or it went: then the first thing of what came, else the window.
      const box = frame.querySelector(".menu .first") || frame.querySelector(".menu button, .dialog .btn, .dialog button");
      const lost = focus && (!frame.contains(document.activeElement) || focus.closest("[inert]"));
      if (box && !box.closest("[inert]") && box !== this.box && !frame.querySelector(".dialog input:focus")) (box.closest(".dialog")?.querySelector(".btn") || box).focus({ preventScroll: true });
      else if (lost && focus.isConnected && !focus.closest("[inert]")) focus.focus({ preventScroll: true });
      else if (lost) (this.back?.isConnected ? this.back : frame.querySelector(".tray") || frame).focus({ preventScroll: true });
      if (box && !this.box) this.back = focus;
      this.box = box;
      this.fit(wtTab());
      moves();
    },
    // The small menu stands where it was asked for, and turns where it has no room. The tab in front is in sight, and a
    // number says how many are not.
    fit(front) {
      const menu = frame.querySelector(".menu:not([inert])");
      if (menu && S.menu) {
        const { clientWidth: w, clientHeight: h } = frame;
        const { x, y, up = y } = S.menu;
        const [mw, mh] = [menu.offsetWidth, menu.offsetHeight];
        menu.style.left = `${Math.max(8, x + mw > w - 8 ? Math.min(x - (S.menu.under ? mw - S.menu.wide : mw), w - 8 - mw) : x)}px`;
        menu.style.top = `${Math.max(8, y + mh > h - 8 ? up - mh : y)}px`;
      }
      const strip = frame.querySelector(".tscroll");
      if (!strip) return;
      strip.onscroll = () => this.count();
      if (front !== this.front || strip.clientWidth !== this.wide) {
        this.front = front;
        this.wide = strip.clientWidth;
        this.reveal(strip.querySelector(".tab.on"));
      }
      this.count();
    },
    reveal(tab) {
      const strip = frame.querySelector(".tscroll");
      if (!tab || tab.closest(".tscroll") !== strip) return;
      const [t, l] = [tab.getBoundingClientRect(), strip.getBoundingClientRect()];
      // Clear of the numbers at the edges, as far as there is room.
      const pad = Math.max(0, Math.min(44, l.width - t.width));
      if (t.left < l.left + pad) strip.scrollLeft += t.left - l.left - pad;
      else if (t.right > l.right - pad) strip.scrollLeft += Math.min(t.right - l.right + (tab.nextElementSibling ? pad : 0), t.left - l.left - pad);
    },
    count() {
      const strip = frame.querySelector(".tscroll");
      const l = strip.getBoundingClientRect();
      // One without its icon is out of sight.
      const out = [...strip.children].filter((t) => !t.matches(".pin")).map((t) => [t.dataset.tab, t.getBoundingClientRect()]).map(([id, r]) => [id, r.left + 8 < l.left ? 0 : r.left + 30 > l.right ? 1 : null]);
      const hidden = [0, 1].map((side) => out.filter((x) => x[1] === side).length);
      const key = JSON.stringify(out.filter((x) => x[1] !== null));
      if (key === this.key) return;
      this.key = key;
      S.hidden = hidden;
      S.hiddenIds = out.filter((x) => x[1] !== null).map((x) => x[0]);
      this.again();
    },
    // The number brings the tab that asks into sight, else the next one that is hidden.
    reach(side) {
      const strip = frame.querySelector(".tscroll");
      const all = [...strip.children].filter((t) => S.hiddenIds.includes(t.dataset.tab));
      const asks = all.find((t) => S.tabs[t.dataset.tab]?.status === "blocked");
      const l = strip.getBoundingClientRect();
      const left = all.filter((t) => t.getBoundingClientRect().left < l.left);
      this.reveal(asks || (side === "left" || left.length === all.length ? left.at(-1) : all.find((t) => !left.includes(t))));
      this.count();
    },
    again() {
      // Not after "Start over": then another view draws.
      requestAnimationFrame(() => Demo.state === S && this.draw());
    },
  };
  return view;
};
