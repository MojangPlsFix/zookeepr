// What came with alpha 8 for the hands: the small menus, the Edit window, pins and the order of the tabs, back and forward,
// a new worktree, taking one off the list, and finding. It adds to what demo-model.js can do.
"use strict";
Demo.menus = (M) => {
  const { S, A, W, NAMES, did, here } = M;
  const say = Demo.say;
  const word = (text) => {
    if (!Demo.words.menu_rows.includes(text)) throw new Error(`No menu says ${text}`);
    return text;
  };
  const notice = (text, action, does) => {
    const id = M.fresh();
    S.notice = { id, text, action, does };
    Demo.later(10000, () => S.notice?.id === id && ((S.notice = null), Demo.changed()));
  };
  const pill = (text) => {
    const id = M.fresh();
    S.pill = { id, text };
    Demo.later(1200, () => S.pill?.id === id && ((S.pill = null), Demo.changed()));
  };
  const copied = () => pill(say("settings_copied")); // the visitor's own clipboard is left alone
  const others = (id) => here().tabs.filter((x) => x !== id && !S.pins.includes(x));

  // ---------- pins ----------
  const pin = (id) => {
    const wt = S.wt[S.tabs[id].wt];
    const on = S.pins.includes(id);
    wt.tabs.splice(wt.tabs.indexOf(id), 1);
    S.pins = S.pins.filter((x) => x !== id);
    const first = wt.tabs.filter((x) => S.pins.includes(x)).length;
    wt.tabs.splice(first, 0, id);
    if (!on) S.pins.push(id), S.log.push("pin");
  };

  // ---------- an agent again, in its conversation ----------
  const restart = (t) => {
    t.life++;
    Object.assign(t, { ask: null, steps: [], busy: false, now: null, msg: "", status: "resuming" });
    if (S.asking === t.id) S.asking = null;
    if (S.toast?.tab === t.id) S.toast = null;
    Demo.later(1600, () => t.status === "resuming" && ((t.status = "idle"), (t.ago = "0m"), Demo.changed()));
  };
  const askRestart = (t) => {
    const which = { working: 0, blocked: 1 }[t.status];
    if (which === undefined) return restart(t);
    const [title, first] = Demo.words.restart_agent[which];
    const harness = NAMES[t.kind];
    S.menu = { kind: "confirm", title, body: `${say(first, { harness, worktree: S.wt[t.wt].name })} Restarting stops it. ${harness} then comes back in the same conversation.`, does: [["Restart", () => restart(t), true]] };
  };
  const closeOthers = (id) => {
    const all = others(id);
    const busy = all.map((x) => S.tabs[x]).filter((t) => t?.status === "working" || t?.status === "blocked");
    const does = () => {
      for (const x of all) x === "page" ? A.closeTab(x) : M.close(x);
      here().tab = id;
    };
    if (!busy.length) return does();
    const names = busy.map((t) => (t.kind === "shell" ? M.title(t) : NAMES[t.kind]));
    S.menu = { kind: "confirm", title: say("close_others_title"), body: `${names.join(" and ")} ${names.length > 1 ? "are" : "is"} still running in ${here().name}. Closing the tabs stops ${names.length > 1 ? "them" : "it"}.`, does: [[`Close ${all.length} ${all.length > 1 ? "tabs" : "tab"}`, does, true]] };
  };

  // ---------- a worktree off the list ----------
  const take = (id) => {
    const wt = S.wt[id];
    const at = Object.keys(S.wt).indexOf(id);
    const tabs = M.terminals(wt);
    const pins = S.pins.filter((x) => S.tabs[x].wt === id);
    for (const t of tabs) (t.gone = true), delete S.tabs[t.id];
    S.pins = S.pins.filter((x) => !pins.includes(x));
    S.closed = S.closed.filter(({ t }) => t.wt !== id);
    if (S.writing?.wt === id) S.writing = null;
    if (S.toast && !S.tabs[S.toast.tab]) S.toast = null;
    delete S.wt[id];
    if (S.front[wt.env] === id) S.front[wt.env] = Object.values(S.wt).find((w) => w.project === wt.project).id;
    M.look();
    return () => {
      const all = Object.entries(S.wt);
      all.splice(at, 0, [id, wt]);
      for (const [key] of all) delete S.wt[key];
      Object.assign(S.wt, Object.fromEntries(all));
      for (const t of tabs) {
        S.tabs[t.id] = { ...t, gone: false, busy: false, now: null, steps: t.now ? [t.now, ...t.steps] : t.steps };
        if (t.kind !== "shell") M.pump(S.tabs[t.id]);
      }
      S.pins.push(...pins);
      S.show = id;
    };
  };
  const askRemove = (wt) => {
    const n = M.terminals(wt).length;
    const names = { worktree: wt.name, tabs: n > 1 ? ` and closes its ${n} tabs` : n ? " and closes its tab" : "" };
    const gone = () => {
      const back = take(wt.id);
      notice(say("notice_off_list", { name: wt.name }), say("notice_undo"), () => (back(), (S.notice = null)));
    };
    const discard = () => (S.menu = { kind: "confirm", title: say("confirm_title_discard"), body: say("confirm_body_discard", names), does: [[say("confirm_action_discard"), () => void take(wt.id), true]] });
    S.menu = { kind: "confirm", title: say("confirm_title_remove_worktree"), body: say("confirm_body_remove_worktree", names), does: [[say("confirm_action_hide_worktree"), gone], [say("confirm_action_delete_worktree"), () => (wt.files.length ? discard() : void take(wt.id)), true]] };
  };

  // ---------- the Edit window ----------
  const edit = (of, id) =>
    Demo.fetchGlyphs(() => {
      const it = of === "tab" ? S.tabs[id] : of === "worktree" ? S.wt[id] : S.projects[id];
      if (!it) return;
      S.menu = S.pop = null;
      S.edit = { of, id, name: of === "tab" ? M.title(it) : it.name, icon: it.icon, color: it.color === "muted" ? null : it.color, wrong: false };
      Demo.changed();
    });
  const NONE = { project: "folder" };

  // ---------- what a menu has ----------
  const give = (path) => {
    const wt = here();
    const all = M.terminals(wt).filter((t) => t.kind !== "shell");
    const free = all.filter((t) => t.status !== "blocked");
    const to = (t) => {
      const last = t.lines.at(-1);
      const typed = `~/src/${M.folder(wt)}/${path} █`;
      if (last?.text.endsWith("█")) last.text = last.text.slice(0, -1) + typed;
      else t.lines.push({ id: M.fresh(), text: "" }, { id: M.fresh(), text: `> ${typed}` });
      wt.tab = t.id;
      if (M.small()) S.side = null;
      M.look();
    };
    if (!free.length) return notice(all.length ? "This agent waits for you first." : "No agent runs in this worktree.");
    if (free.length === 1) return to(free[0]);
    S.menu = { ...S.gave, kind: "small", name: "Give to agent", rows: free.map((t) => ({ id: t.id, label: M.title(t), icon: t.kind, does: () => to(t) })) };
  };
  const paths = [["path", "Copy path", copied], ["relative", "Copy relative path", copied]];
  const ROWS = {
    tab: (id) => {
      const t = S.tabs[id];
      const agent = t.kind !== "shell";
      const mine = here().id === t.wt;
      return [
        ["edit", "Edit…", () => edit("tab", id)],
        ["path", "Copy path", copied],
        Object.values(S.wt).some((w) => w.env === S.wt[t.wt].env && w.id !== t.wt) && ["move", "Move to worktree…", () => (S.menu = { kind: "palette", step: "move", tab: id, text: "" })],
        ["pin", S.pins.includes(id) ? "Unpin" : "Pin", () => pin(id)],
        agent && t.status === "idle" && !M.shown(t) && ["unread", say("action_mark_unread"), () => Object.assign(t, { status: "done", msg: t.msg || "Done" }), true],
        agent && t.status !== "resuming" && ["restart", "Restart agent", () => askRestart(t), true],
        mine && others(id).length > 0 && ["others", "Close others", () => closeOthers(id)],
        ["close", "Close", () => A.closeTab(id), "", "Ctrl+Shift+W"],
      ];
    },
    page: () => {
      const { kind, path } = here().page;
      return [...(kind === "file" ? ROWS.file(path) : []), others("page").length > 0 && ["others", "Close others", () => closeOthers("page")], ["close", "Close", () => A.closeTab("page"), "", "Ctrl+Shift+W"]];
    },
    worktree: (id) => {
      const wt = S.wt[id];
      return [
        ["edit", "Edit…", () => edit("worktree", id)], ["variables", "Environment variables…", () => M.variables(`worktree:${id}`)], paths[0], ["branch", "Copy branch", copied],
        ["new", "New worktree…", () => A.newWorktree(wt.project), true, "Ctrl+Shift+N"],
        wt.branch !== "main" && ["remove", "Remove…", () => askRemove(wt)],
      ];
    },
    project: (name) => [["edit", "Edit…", () => edit("project", name)], ["variables", "Environment variables…", () => M.variables(`project:${name}`)], ["new", "New worktree…", () => A.newWorktree(name), true, "Ctrl+Shift+N"]],
    // The changed files, under their folders or one below the other.
    changes: () => [
      ["list", "Show as list", () => (S.asList = true), "", "", S.asList],
      ["tree", "Show as tree", () => (S.asList = false), "", "", !S.asList],
    ],
    file: (path) => {
      const wt = here();
      const f = wt.files.find((x) => x.path === path);
      const inChanges = wt.tab === "page" && wt.page.kind === "changes" && f;
      return [
        ["open", "Open", () => A.file(path)],
        inChanges && ["fold", S.shut[`${wt.id}:${path}`] ? "Unfold" : "Fold", () => A.shut(path), "", "F"],
        f && ["stage", f.staged ? "Unstage" : "Stage", () => A.stage(f)],
        ["give", "Give to agent…", () => give(path)],
        ...paths,
      ];
    },
  };
  M.rows = (of, id) => ROWS[of](id).filter(Boolean).map(([key, label, does, own, keys, on]) => ({ id: key, label: own ? label : word(label), does, keys, on }));

  // ---------- the palette's steps ----------
  M.choices = ({ step, text, tab, project }) => {
    const words = text.trim().toLowerCase();
    if (step === "move") {
      const t = S.tabs[tab];
      return Object.values(S.wt).filter((w) => w.env === S.wt[t.wt].env && w.id !== t.wt && `${w.project} ${w.name}`.toLowerCase().includes(words)).map((w) => ({
        id: w.id, label: w.name, sub: w.project, icon: S.projects[w.project].icon, color: S.projects[w.project].color,
        does: () => {
          const from = S.wt[t.wt];
          const at = from.tabs.indexOf(tab);
          from.tabs.splice(at, 1);
          if (from.tab === tab) from.tab = from.tabs[at] || from.tabs[at - 1] || null;
          t.wt = w.id;
          M.put(w, tab);
        },
      }));
    }
    const branch = text.trim().replace(/\s+/g, "-").replace(/[^\w./-]/g, "").slice(0, 40);
    const mine = Object.values(S.wt).filter((w) => w.project === project);
    const rows = mine.filter((w) => w.branch.includes(words)).map((w) => ({ id: w.id, head: "Local branches", label: w.branch, mono: true, icon: "branch", path: `~/src/${M.folder(w)}`, end: say("open_worktree_end"), does: () => M.go(w.id) }));
    if (branch && !mine.some((w) => w.branch === branch))
      rows.unshift({
        id: "create", icon: "add", label: say("create_branch_row", { name: branch, base: "origin/main" }), path: `~/src/${project}.worktrees/${branch}`,
        does: () => {
          const id = `w${M.fresh()}`;
          const dir = `~/src/${project}.worktrees/${branch}`;
          const { env } = mine[0];
          M.addWorktree(id, [branch, project, "", [[`t${M.fresh()}`, "shell", { win: "pwsh", wsl: "zsh", ssh: "bash" }[env], "", "", "", env === "wsl" ? [`${dir} ${branch}`, "$ █"] : [`${env === "ssh" ? `dev@build:${dir}$` : `PS C:\\Users\\you\\src\\${project}.worktrees\\${branch}>`} █`]]]], env);
          M.go(id);
        },
      });
    return rows;
  };

  // ---------- back and forward ----------
  const now = () => {
    const wt = here();
    return { wt: wt.id, tab: wt.tab, ...(wt.tab === "page" ? { kind: wt.page.kind, path: wt.page.kind === "file" ? wt.page.path : null } : {}) };
  };
  const same = (a, b) => a && b && ["wt", "tab", "kind", "path"].every((k) => (a[k] ?? null) === (b[k] ?? null));
  const there = (p) => S.wt[p.wt] && p.tab && S.wt[p.wt].tabs.includes(p.tab);
  const way = (step) => {
    let at = S.place + step;
    while (S.places[at] && (!there(S.places[at]) || same(S.places[at], now()))) at += step;
    return S.places[at] ? at : -1;
  };
  M.way = (step) => {
    const at = way(step);
    if (at < 0) return null;
    const { wt, tab, kind, path } = S.places[at];
    return tab !== "page" ? M.title(S.tabs[tab]) : kind === "file" ? path.split("/").at(-1) : `Changes of ${S.wt[wt].name}`;
  };
  M.visit = () => {
    M.leaveVariables();
    const p = now();
    if (!p.tab || same(p, S.places[S.place])) return;
    S.places.splice(S.place + 1, Infinity, p);
    if (S.places.length > 50) S.places.shift();
    S.place = S.places.length - 1;
  };

  // ---------- finding on the page ----------
  // The files of the side and of the page: staged first; in each folder the folders, then its files.
  M.inOrder = (files) => {
    const key = (f) => f.path.split("/").map((part, i, all) => (i < all.length - 1 ? "0" : "1") + part.toLowerCase()).join("/");
    return [...files].sort((a, b) => b.staged - a.staged || (key(a) < key(b) ? -1 : 1));
  };
  M.hits = () => {
    const wt = here();
    const what = S.find?.text.toLowerCase();
    if (!what || wt.tab !== "page") return [];
    const rows = wt.page.kind === "file" ? M.text(wt, wt.page.path).map((text, i) => ({ id: i, text })) : M.inOrder(wt.files).flatMap((f) => f.rows.map((r) => ({ id: r.id, text: r.text, path: f.path })));
    return rows.flatMap((r) => {
      const line = r.text.toLowerCase();
      const found = [];
      for (let at = line.indexOf(what); at >= 0; at = line.indexOf(what, at + what.length)) found.push({ row: r.id, path: r.path, at });
      return found;
    });
  };
  const toHit = () => {
    const hit = M.hits()[S.find.at];
    if (!hit) return;
    if (hit.path) delete S.shut[`${here().id}:${hit.path}`];
    S.goto = "hit";
  };

  Object.assign(A, {
    menu: did((of, id, at) => {
      S.pop = null;
      S.menu = { kind: "small", of, id, ...at, name: of, rows: M.rows(of, id) };
      S.gave = at;
      S.log.push("menu");
    }),
    pick: did((row) => {
      S.menu = null;
      row.does();
    }),
    query: did((text) => (S.menu.text = text)),
    newWorktree: did((project) => (S.menu = { kind: "palette", step: "new", project, text: "" })),
    pin: did(pin),
    read: did(() => {
      for (const t of M.agents()) if (t.status === "done") t.status = "idle";
      if (S.toast && S.tabs[S.toast.tab]?.status !== "blocked") S.toast = null;
    }),
    // By the hand that drags it: within the pinned ones, or within the others.
    order: did((id, before) => {
      const { tabs } = here();
      const at = tabs.indexOf(before);
      if (id === before || at < 0 || S.pins.includes(id) !== S.pins.includes(before)) return;
      tabs.splice(tabs.indexOf(id), 1);
      tabs.splice(at, 0, id);
    }),
    walk: did((step) => {
      const at = way(step);
      if (at < 0) return;
      const p = S.places[at];
      S.place = at;
      S.wt[p.wt].tab = p.tab;
      if (p.kind) S.wt[p.wt].page = { kind: p.kind, path: p.path };
      M.go(p.wt);
    }),
    act: did(() => S.notice.does()),
    unnotice: did(() => (S.notice = null)),
    style: did((what) => Object.assign(S.edit, what)),
    named: (name) => {
      Object.assign(S.edit, { name, wrong: name.trim() ? null : S.edit.wrong });
      Demo.changed();
    },
    saveEdit: did(() => {
      if (S.edit.of === "variable") return A.saveVariable();
      const { of, id, icon, color } = S.edit;
      const name = S.edit.name.trim();
      const it = of === "tab" ? S.tabs[id] : of === "worktree" ? S.wt[id] : S.projects[id];
      if (!name && of !== "tab") return void (S.edit.wrong = true);
      if (it) Object.assign(it, { name: of === "tab" && (!name || name === it.title) ? null : name, icon: icon || NONE[of] || null, color });
      S.edit = null;
      S.log.push("edit");
    }),
    find: did(() => {
      const picked = String(getSelection()).trim();
      S.find = { text: picked && !picked.includes("\n") ? picked : S.find?.text || "", at: 0 };
      toHit();
    }),
    findText: did((text) => {
      S.find = { text, at: 0 };
      toHit();
    }),
    findNext: did((step) => {
      const n = M.hits().length;
      if (n) S.find.at = (S.find.at + step + n) % n;
      toHit();
    }),
    unfind: did(() => (S.find = null)),
    seek: did((text) => (S.seek = text)),
    step: did((step) => (S.goto = step > 0 ? "next" : "prev")),
  });
};
// The icons of the Edit window come when it opens first.
Demo.fetchGlyphs = (then) => {
  if (Demo.glyphs) return then();
  const script = document.createElement("script");
  script.src = "demo-glyphs.js";
  script.onload = then;
  document.head.append(script);
};
