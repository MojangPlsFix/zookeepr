// What the window is: one state, and what can be done to it. Nothing here draws; `Demo.changed` is called after a change.
"use strict";
Demo.model = () => {
  const W = Demo.world();
  const say = Demo.say;
  const NAMES = Object.fromEntries(["shell", "claude", "codex", "omp", "pi", "opencode", "copilot"].map((kind, i) => [kind, Demo.words.harness_names[i]]));
  let serial = 0;
  const S = {
    open: true, env: "wsl", front: {}, wt: {}, tabs: {}, closed: [], folded: {}, panel: true,
    side: null, folders: {}, pop: null, menu: null, writing: null, toast: null, touched: false, goto: null, show: null, asking: null,
    asList: false, pins: [], projects: {}, edit: null, vars: null, notice: null, pill: null, find: null, seek: "", last: [], shut: {}, places: [], place: -1,
    log: [], // what the visitor did, for the guide (demo-guide.js)
  };
  const diffOf = ([path, staged, text]) => ({ path, staged: !!staged, rows: W.lines(text).map((l) => ({ id: ++serial, sign: l[0].trim(), text: l.slice(1) })) });
  // A tab stands beside the one it was opened from, and the pinned ones stand first.
  const put = (wt, id, after) => {
    const pinned = wt.tabs.filter((x) => S.pins.includes(x)).length;
    const at = after ? Math.max(wt.tabs.indexOf(after) + 1, pinned) : wt.tabs.length;
    wt.tabs.splice(S.pins.includes(id) ? pinned : at, 0, id);
  };
  const addTab = (wt, [id, kind, title, status, ago, msg, lines], after) => {
    S.tabs[id] = { id, wt, kind, title, status, ago, msg, lines: lines.map((text) => ({ id: ++serial, text })), ask: null, steps: [], busy: false, free: false, life: 0,
      home: wt, name: null, icon: null, color: null };
    put(S.wt[wt], id, after);
    return S.tabs[id];
  };
  const addWorktree = (id, [branch, project, marks, tabs], env) => {
    S.wt[id] = { id, name: branch, branch, icon: null, color: null, project, env, marks, tabs: [], tab: null, page: null, files: (W.CHANGES[id] || []).map(diffOf), notes: [] };
    for (const t of tabs) addTab(id, t);
    S.wt[id].tab = S.wt[id].tabs[0] || null;
  };
  for (const [env, e] of Object.entries(W.ENVS)) {
    S.front[env] = e.front;
    for (const [name, icon, color] of e.projects) S.projects[name] = { name, icon, color };
    for (const [id, wt] of Object.entries(W.WORKTREES)) if (e.projects.some(([p]) => p === wt[1])) addWorktree(id, wt, env);
  }

  for (const id of W.PINNED) S.pins.push(id);

  // ---------- reading ----------
  const here = () => S.wt[S.front[S.env]];
  // The tab of a file or of the changes is one of them, called "page".
  const terminals = (wt) => wt.tabs.filter((id) => id !== "page").map((id) => S.tabs[id]);
  const title = (t) => t.name || t.title;
  const agents = () => Object.values(S.tabs).filter((t) => t.kind !== "shell");
  const shown = (t) => S.open && here().id === t.wt && here().tab === t.id;
  const attention = () => agents().filter((t) => t.status === "blocked" || t.status === "done").sort((a, b) => (a.status === "done") - (b.status === "done"));
  const label = (t) => (S.wt[t.wt].name === "main" ? S.projects[S.wt[t.wt].project].name : S.wt[t.wt].name);
  const folder = (wt) => (wt.branch === "main" ? wt.project : `${wt.project}.worktrees/${wt.branch}`);
  const count = (files) => files.flatMap((f) => f.rows).reduce((c, r) => [c[0] + (r.sign === "+"), c[1] + (r.sign === "-")], [0, 0]);
  const drafts = (wt) => wt.notes.filter((n) => n.state === "draft");
  const text = (wt, path) => {
    const f = wt.files.find((x) => x.path === path);
    return f ? f.rows.filter((r) => r.sign !== "-").map((r) => r.text) : W.FILES[wt.project][path].split("\n");
  };
  const paths = (wt) => [...new Set([...Object.keys(W.FILES[wt.project]), ...wt.files.map((f) => f.path)])];

  // ---------- agents at work ----------
  // A step is a pause and what comes after it. An agent takes one after the other; a question stops it until it is
  // answered. `Demo.later` holds a step back while nobody sees the window.
  const pump = (t) => {
    if (t.busy || t.ask || t.gone || !t.steps.length) return;
    t.busy = true;
    const [ms, does] = (t.now = t.steps.shift());
    const { life } = t;
    Demo.later(ms, () => {
      if (t.gone || t.life !== life) return;
      t.busy = false;
      t.now = null;
      if (typeof does === "string") tell(t, does);
      else does(t);
      Demo.changed();
      pump(t);
    });
  };
  const run = (t, steps) => {
    t.steps.push(...steps);
    pump(t);
  };
  const tell = (t, line) => void t.lines.push({ id: ++serial, text: line });
  const begin = (t) => {
    // Its notification goes: it is no longer true.
    if (S.toast?.tab === t.id) S.toast = null;
    Object.assign(t, { status: "working", ago: "0m", msg: "" });
  };
  const notify = (t, what) => {
    if (shown(t) && !document.hidden) return;
    S.toast = { tab: t.id, id: ++serial, title: say(what, { worktree: label(t) }), body: t.msg, status: t.status,
      by: say("notice_place", { project: S.projects[S.wt[t.wt].project].name, env: W.ENVS[S.wt[t.wt].env].name }) };
    const { id } = S.toast;
    // Its time stands still under the pointer.
    const goes = () => S.toast?.id === id && (document.querySelector(".toast:hover") ? Demo.later(1000, goes) : ((S.toast = null), Demo.changed()));
    Demo.later(8000, goes);
  };
  const finish = (msg) => (t) => {
    t.msg = msg;
    t.ago = "0m";
    // Work that waits already goes on, so there is no result to look at yet.
    if (t.steps.length) return;
    t.status = shown(t) ? "idle" : "done";
    if (t.status === "done") notify(t, "toast_title_done");
  };
  const ask = (q) => (t) => {
    if (S.asking === t.id) S.asking = null;
    if (t.free && q.again) return void t.steps.unshift(...q.answers[0]);
    Object.assign(t, { ask: q, status: "blocked", ago: "0m", msg: q.msg });
    notify(t, "toast_title_blocked");
  };
  const change = (path, edit) => (t) => {
    const wt = S.wt[t.home]; // a program goes on in the folder it is in
    if (!wt) return;
    let f = wt.files.find((x) => x.path === path);
    if (!f) wt.files.push((f = { path, staged: false, rows: W.FILES[wt.project][path].split("\n").map((l) => ({ id: ++serial, sign: "", text: l })) }));
    edit(f, (sign, line) => ({ id: ++serial, sign, text: line, fresh: true }));
  };

  // What the agents ask, one after the other.
  const edit = (n, was, is) => ({
    msg: "Allow edit to site/index.html?", again: true, title: "Edit file",
    box: ["site/index.html", ` ${n} - ${was}`, ` ${n} + ${is}`],
    question: "Do you want to make this edit to index.html?",
    options: ["Yes", "Yes, and don't ask again this session (shift+tab)", "No, and tell Claude what to do differently (esc)"], // site-demo: Claude Code's own words
  });
  const landingEdit = (was, is, n, done) => {
    const q = edit(n, was, is);
    const yes = [
      [350, begin], [500, "● Update(site/index.html)"],
      [450, (t) => {
        change("site/index.html", (f, row) => {
          const at = f.rows.findIndex((r) => r.text.includes(was) && r.sign !== "-");
          if (at < 0) return;
          const old = f.rows[at];
          f.rows.splice(at, 1, ...(old.sign === "+" ? [] : [row("-", old.text)]), row("+", old.text.replace(was, is)));
        })(t);
        tell(t, "  └ Updated with 1 addition and 1 removal");
      }],
      [1500, ""], [0, `● ${done}`], [400, finish(done)],
    ];
    q.answers = [yes, [[0, (t) => void (t.free = true)], ...yes], [[200, ""], [0, "● Update(site/index.html)"], [0, "  └ No changes made"], [700, ""], [0, "● All right. What should I do instead?"], [0, (t) => Object.assign(t, { status: "idle", msg: "" })]]];
    return q;
  };
  const QUESTIONS = {
    "landing-ai": [
      () => landingEdit("<p>A multiplexer for agents.</p>", "<p>See which agent needs you.</p>", 6, "The landing page is ready."),
      () => landingEdit("<title>zookeepr</title>", "<title>zookeepr · alpha</title>", 2, "The title says alpha now."),
      () => landingEdit("GitHub</a>", "Source on GitHub</a>", 8, "The link is clearer now."),
    ],
    "tax-ai": [
      () => {
        const answer = (words) => [[350, begin], [300, `> ${words}`], [900, ""], [0, `Good. All invoices are rounded ${words.toLowerCase()} from now on.`], [900, "✓ 31 tests pass"], [500, finish(`Rounded ${words.toLowerCase()}, 31 tests pass`)]];
        return { msg: "Round per line or per invoice?", title: "Question", box: null, question: "Round per line or per invoice?", options: ["Per line", "Per invoice", "Let me think about it"], answers: [answer("Per line"), answer("Per invoice"), [[300, "> Let me think about it"], [500, "Take your time. I change nothing until then."], [0, (t) => Object.assign(t, { status: "idle", msg: "" })]]] };
      },
    ],
  };
  // The next question of an agent that is free; at first of the one that works on the landing page.
  const askNext = (ms) => {
    if (S.tabs[S.asking]) return true;
    for (const id of ["landing-ai", "tax-ai"]) {
      const t = S.tabs[id];
      if (!t || t.gone || t.ask || (t.free && id === "landing-ai") || t.steps.length || t.busy) continue;
      const list = QUESTIONS[id];
      const make = list.length > 1 ? list.shift() : list[0];
      S.asking = id;
      run(t, [[ms / 2, begin], [ms / 2, (x) => ask(make())(x)]]);
      return true;
    }
    return false;
  };

  // ---------- what the visitor does ----------
  const small = () => matchMedia("(max-width: 760px)").matches;
  const narrow = () => matchMedia("(max-width: 1100px)").matches;
  const did = (does) => (...args) => {
    S.touched = true;
    does(...args);
    Demo.changed();
  };
  const look = () => {
    const t = S.tabs[here().tab];
    if (t && S.open && (t.status === "done" || t.status === "error")) t.status = t.kind === "shell" ? "" : "idle";
    if (t && S.toast?.tab === t.id) S.toast = null;
  };
  const go = (id) => {
    const wt = S.wt[id];
    if (!wt) return;
    S.env = wt.env;
    S.front[wt.env] = id;
    S.folded[wt.project] = false;
    S.pop = S.menu = S.vars = null;
    S.show = id;
    if (small()) (S.panel = false), (S.side = null);
    look();
  };
  const reveal = (id) => {
    const t = S.tabs[id];
    if (!t) return void (S.toast = null);
    if (!S.open) S.log.push("open");
    S.open = true;
    S.wt[t.wt].tab = id;
    go(t.wt);
  };
  const close = (id) => {
    const t = S.tabs[id];
    const wt = S.wt[t.wt];
    const at = wt.tabs.indexOf(id);
    wt.tabs.splice(at, 1);
    if (wt.tab === id) wt.tab = wt.tabs[at] || wt.tabs[at - 1] || null;
    delete S.tabs[id];
    t.pin = S.pins.includes(id);
    S.pins = S.pins.filter((x) => x !== id);
    t.gone = true;
    S.closed.push({ t, at });
    if (S.toast?.tab === id) S.toast = null;
    S.menu = null;
    look();
  };
  const page = (what) => {
    const wt = here();
    if (!wt.tabs.includes("page")) put(wt, "page", wt.tab);
    if (what.kind === "file") S.last = [{ wt: wt.id, path: what.path, at: Date.now() }, ...S.last.filter((x) => x.wt !== wt.id || x.path !== what.path)].slice(0, 20);
    if (wt.page?.kind !== what.kind || wt.page.path !== what.path) S.find = null;
    wt.page = { ...wt.page, ...what };
    wt.tab = "page";
    S.menu = S.pop = null;
    if (small()) S.side = null;
  };
  const COMMENT = { ts: (s) => `// ${s}`, tsx: (s) => `// ${s}`, rs: (s) => `// ${s}`, css: (s) => `/* ${s} */`, html: (s) => `<!-- ${s} -->` };
  const HINT = "Wait a second before you try again.";
  const WHY = "Add a comment that says why.";
  const REASONS = {
    "promo.ts": "For the winter sale", "client.ts": "The server is slow to wake up", "CartSummary.tsx": "Only when there is a discount",
    "index.html": "The first thing a visitor reads", "style.css": "Black, like the app", "export.rs": "Cents, so that nothing is rounded",
    "list.rs": "The same list, for spreadsheets", "theme.css": "Follows the system", "redirect.rs": "Nobody is sent to a foreign page",
  };
  // The agent takes a comment: the one that is suggested it follows, any other it puts beside the line in his words.
  const follow = (note) => (t) => {
    const wt = S.wt[t.home];
    if (!wt) return;
    change(note.path, (f, row) => {
      const at = f.rows.findIndex((r) => r.id === note.row);
      if (at < 0) return;
      const indent = f.rows[at].text.match(/^ */)[0];
      if (note.text === HINT) f.rows.splice(at + 1, 0, row("+", `${indent}  await sleep(1000);`));
      else f.rows.splice(at, 0, row("+", indent + COMMENT[note.path.split(".").pop()]((note.text === WHY && REASONS[note.path.split("/").at(-1)] || note.text).replace(/\s+/g, " ").replace(/\*\/|-->/g, "").slice(0, 90))));
    })(t);
    note.state = "done";
    if (!wt.files.some((f) => f.path === note.path && f.rows.some((r) => r.id === note.row))) return void tell(t, `● The line in ${note.path} is gone already.`);
    tell(t, `● Update(${note.path})`);
    tell(t, "  └ Updated with 1 addition");
  };

  const A = {
    env: did((env) => {
      S.env = env;
      S.log.push(`env-${env}`);
      S.pop = S.menu = null;
      look();
    }),
    go: did(go),
    reveal: did(reveal),
    fold: did((project) => void (S.folded[project] = !S.folded[project])),
    panel: did(() => {
      S.panel = !S.panel;
      if (S.panel && narrow()) S.side = null;
      if (!S.panel && small()) S.pop = null; // it hangs on the rail, which goes too
    }),
    tab: did((id) => {
      here().tab = id;
      S.menu = S.vars = null;
      look();
    }),
    closeTab: did((id) => {
      if (id === "page") {
        const wt = here();
        const at = wt.tabs.indexOf("page");
        wt.tabs.splice(at, 1);
        wt.page = S.find = null;
        if (wt.tab === "page") wt.tab = wt.tabs[at] || wt.tabs[at - 1] || null;
        if (S.writing?.wt === wt.id) S.writing = null;
        return look();
      }
      const t = S.tabs[id];
      const names = { harness: t.kind === "shell" ? title(t) : NAMES[t.kind], worktree: S.wt[t.wt].name };
      const asks = t.status === "blocked";
      if (!asks && t.status !== "working") return close(id);
      const what = asks ? `${names.harness} waits for you in ${names.worktree}. Closing the tab stops it.` : t.kind === "shell" ? `${names.harness} is still running in ${names.worktree}. Closing the tab stops it.` : say("confirm_body_working", names);
      S.menu = { kind: "confirm", title: say(t.kind === "shell" ? "confirm_title_running" : asks ? "confirm_title_blocked" : "confirm_title_working"), body: what, does: [[say("confirm_action_close_tab"), () => close(id), true]] };
    }),
    confirm: did((does) => {
      S.menu = null;
      does();
    }),
    plus: did((at) => (S.menu = S.menu?.kind === "new" ? null : { kind: "new", ...at }) && (S.pop = null)),
    dismiss: did(() => (S.menu = S.pop = S.edit = null)),
    newTab: did((kind) => {
      const wt = here();
      const dir = folder(wt);
      const shell = { win: ["pwsh", [`PS C:\\Users\\you\\src\\${dir}> █`]], wsl: ["zsh", [`~/src/${dir} ${wt.name}`, "$ █"]], ssh: ["bash", [`dev@build:~/src/${dir}$ █`]] }[S.env];
      const first = { claude: [...W.claude(dir), "> █"], codex: [`>_ OpenAI Codex · ~/src/${dir}`, "", "› █"], opencode: ["█▀▀ opencode", `  ~/src/${dir}`, "", "> █"] }[kind] || [`${NAMES[kind]} · ~/src/${dir}`, "", "> █"];
      const t = addTab(wt.id, kind === "shell" ? [`t${++serial}`, "shell", shell[0], "", "", "", shell[1]] : [`t${++serial}`, kind, NAMES[kind], "idle", "0m", "", first], wt.tab);
      S.kind = kind;
      wt.tab = t.id;
      S.menu = null;
    }),
    // It runs in the tab, so that closing it asks.
    newProgram: did(({ name, icon, color, lines }) => {
      const wt = here();
      const t = addTab(wt.id, [`t${++serial}`, "shell", name, "working", "", "", lines], wt.tab);
      Object.assign(t, { icon, color });
      wt.tab = t.id;
      S.menu = null;
    }),
    reopen: did(() => {
      const { t } = S.closed.pop();
      const back = { ...t, gone: false, busy: false, now: null, steps: t.now ? [t.now, ...t.steps] : t.steps };
      S.tabs[t.id] = back;
      if (t.pin) S.pins.push(t.id);
      put(S.wt[t.wt], t.id);
      reveal(t.id);
      // An agent comes back with its conversation; what it was doing goes on.
      if (t.kind !== "shell") pump(back);
    }),
    answer: did((t, i) => {
      S.log.push("answer");
      const steps = t.ask.answers[i];
      t.ask = null;
      if (S.toast?.tab === t.id) S.toast = null;
      t.msg = "";
      Object.assign(t, { status: "working" });
      t.steps.unshift(...steps);
      pump(t);
    }),
    side: did((which) => {
      S.side = S.side === which || (S.side && !which) ? null : which || S.lastSide || (here().files.length ? "changes" : "files");
      if (S.side) S.lastSide = S.side;
      if (S.side && narrow()) S.panel = false;
    }),
    folder: did((key) => void (S.folders[key] = !S.folders[key])),
    changes: did((path) => {
      delete S.shut[`${here().id}:${path}`];
      page({ kind: "changes", path });
      S.goto = path;
    }),
    file: did((path, line) => {
      page({ kind: "file", path });
      S.goto = line ? `line-${line}` : null;
    }),
    shut: did((path) => {
      const key = `${here().id}:${path}`;
      S.shut[key] = !S.shut[key];
      if (S.shut[key] && S.writing?.path === path && S.writing.wt === here().id) S.writing = null;
    }),
    stage: did((f) => void (f.staged = !f.staged)),
    write: did((path, row, line) => {
      const known = S.writing?.row === row.id;
      const retry = path.endsWith("client.ts") && /attempt < MAX/.test(row.text) && !here().notes.some((n) => n.row === row.id);
      S.writing = known ? null : { wt: here().id, path, row: row.id, line, text: retry ? HINT : WHY };
    }),
    editNote: did((n) => {
      here().notes.splice(here().notes.indexOf(n), 1);
      S.writing = { wt: here().id, path: n.path, row: n.row, line: n.line, text: n.text };
    }),
    dropNote: did((n) => void here().notes.splice(here().notes.indexOf(n), 1)),
    unwrite: did(() => (S.writing = null)),
    typed: (value) => {
      const had = !!S.writing.text.trim();
      S.writing.text = value;
      S.touched = true;
      if (had !== !!value.trim()) Demo.changed();
    },
    save: did(() => {
      const { path, row, line, text: words } = S.writing;
      if (!words.trim()) return;
      here().notes.push({ id: ++serial, path, row, line, text: words.trim(), state: "draft" });
      S.writing = null;
    }),
    send: did((at) => void (S.menu = { kind: "send", ...at })),
    sendTo: did((t, now) => {
      const wt = here();
      const notes = drafts(wt);
      S.log.push("send");
      for (const n of notes) n.state = "sent";
      S.menu = null;
      const steps = [
        [500, begin], [0, ""], [0, `> My notes on the changes in this worktree. (${notes.length})`], [1100, ""],
        ...notes.flatMap((n) => [[1300, follow(n)]]),
        [900, ""], [0, notes.length > 1 ? "● Your comments are in." : "● Your comment is in."], [300, finish(notes.length > 1 ? "Your comments are in" : "Your comment is in")],
      ];
      if (now) t.steps.unshift(...steps);
      else t.steps.push(...steps);
      pump(t);
    }),
    pop: did((who) => {
      S.pop = S.pop === who ? null : who;
      if (S.pop) S.log.push(`pop-${who}`);
      S.menu = null;
    }),
    closeWindow: did(() => {
      S.open = false;
      S.log.push("close");
      S.pop = S.menu = null;
    }),
    openWindow: did(() => {
      S.open = true;
      S.log.push("open");
      look();
    }),
    untoast: did(() => (S.toast = null)),
  };

  // ---------- what the points need ----------
  const helper = (id, title) => S.tabs[id] || addTab("main", [id, "claude", title, "idle", "0m", "", W.claude("zookeepr")]);
  const tests = () => {
    const t = helper("tests", "Tests");
    if (t.status === "working") return;
    let line;
    const steps = [[0, begin], [0, "> Run the tests and fix what fails"], [700, ""], [0, "● Bash(cargo test)"], [500, (x) => (tell(x, ""), (line = x.lines.at(-1)))]];
    for (let n = 3; n <= 48; n += 5) steps.push([1500, () => void (line.text = `  └ ${n} of 48 tests passed`)]);
    run(t, [...steps, [700, ""], [0, "● All 48 tests pass."], [200, finish("All 48 tests pass")]]);
  };
  const spawn = () => {
    const t = helper("login", "Login");
    if (S.wt.login || t.steps.length || t.busy || t.ask) return;
    run(t, [
      [0, begin], [0, "> Codex should fix the login redirect, in a worktree of its own"], [1300, ""],
      [0, ask(permit)],
    ]);
  };
  const COMMAND = 'zookeepr worktree create login-fix --agent codex --prompt "Fix the login redirect"';
  const permit = {
    msg: "Allow a worktree with Codex?", title: "Bash command", box: [COMMAND], question: "Do you want to proceed?",
    options: ["Yes", "Yes, and don't ask again for zookeepr commands", "No, and tell Claude what to do differently (esc)"], // site-demo: Claude Code's own words
  };
  const made = [
      [250, begin], [0, `● Bash(${COMMAND})`],
      [1100, (x) => {
        if (S.wt.login) return;
        tell(x, '  └ {"ok":true,"result":{"created":true,"worktree":{"id":"w_5d1c9a07",…');
        addWorktree("login", ["login-fix", "zookeepr", "", [["login-ai", "codex", "Codex", "working", "0m", "", [">_ OpenAI Codex · ~/src/zookeepr.worktrees/login-fix", "", "› Fix the login redirect", ""]]]], "wsl");
        S.folded.zookeepr = false;
        S.show = "login";
        run(S.tabs["login-ai"], [
          [2200, "• Explored"], [300, "  └ Read src/auth/redirect.rs"], [2600, "• Edited src/auth/redirect.rs +3 -1"],
          [0, (c) => void S.wt[c.home]?.files.push(diffOf(["src/auth/redirect.rs", 0, W.REDIRECT]))],
          [2400, "• Ran cargo test auth"], [500, "  └ 9 passed"], [900, ""], [0, "The login only leads to pages of our own now."], [200, finish("Login redirect fixed, 9 tests pass")],
        ]);
      }],
      [900, ""], [0, "● Codex works on it in login-fix."], [200, finish("Codex works in login-fix")],
  ];
  permit.answers = [made, made, [[300, "● All right. Nothing was created."], [0, (t) => Object.assign(t, { status: "idle", msg: "" })]]];
  const life = () =>
    run(S.tabs["invoice-ai"], [[21000, (t) => void (t.lines.at(-1).text = "  └ 31 passed")], [1400, ""], [0, "● CSV export done, 31 tests pass."], [300, finish("CSV export done, 31 tests pass")]]);

  const M = { S, A, W, NAMES, did, look, close, addWorktree, put, pump, terminals, title, folder, here, agents, shown, attention, label, count, drafts, text, paths, go, reveal, page, askNext, tests, spawn, life, small, narrow, fresh: () => ++serial };
  Demo.menus(M);
  M.variablesPage = Demo.variables(M);
  return M;
};
