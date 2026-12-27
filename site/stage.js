// The window that shows what zookeepr does: six points, each a row of frames. It plays by itself while it is in view;
// the visitor's first click, key or swipe makes it theirs, and then only what they do moves it. What it shows is the
// real app's: its words, icons, colours and sizes (docs/ui/ui-spec.toml, the scenes `s-site*` and `s-comments*`).
(() => {
  "use strict";
  const $ = (s, el = document) => el.querySelector(s);
  const still = matchMedia("(prefers-reduced-motion: reduce)");
  const stage = $(".stage");
  const panel = $("#stage-window");
  const tabs = [...stage.querySelectorAll('[role="tab"]')];
  const regions = Object.fromEntries([...panel.querySelectorAll("[data-r]")].map((el) => [el.dataset.r, el]));

  // ---------- drawing ----------
  let hot = new Set(); // what can be clicked now
  const icon = (name, cls = "") => `<svg class="i ${cls}"><use href="#i-${name}"/></svg>`;
  // `at` answers the action `act` when that is one now; else it is a plain box that looks the same.
  const at = (act, cls, label, inner) =>
    hot.has(act)
      ? `<button type="button" class="${cls} hot" data-do="${act}" aria-label="${label}">${inner}</button>`
      : `<div class="${cls}">${inner}</div>`;
  const status = (s) =>
    ({
      working: `<span class="st working">${icon("loading", "SPIN")}</span>`,
      blocked: `<span class="st blocked">!</span>`,
      done: `<span class="st done">${icon("check")}</span>`,
      idle: `<span class="st idle">${icon("circle")}</span>`,
    })[s] || "";

  // The world: the same projects and agents in every point.
  const ENVS = {
    win: { name: "Windows", icon: "env-windows", projects: [["mc-modpack", "folder", "muted", ["mc"]]] },
    wsl: {
      name: "WSL · Ubuntu",
      icon: "env-ubuntu",
      projects: [
        ["zookeepr", "owl", "clay", ["main", "landing", "resize", "login"]],
        ["storefront", "folder", "muted", ["shop", "promo"]],
      ],
    },
    ssh: {
      name: "SSH · build",
      projects: [
        ["ledgerline", "turtle", "sage", ["ledger", "invoice", "tax"]],
        ["status-page", "rocket", "clay", ["page", "dark"]],
      ],
    },
  };
  const ROWS = {
    main: ["main", ""],
    landing: ["landing-page", "* ↑2"],
    resize: ["fix-resize", "↓1"],
    login: ["login-fix", ""],
    shop: ["main", ""],
    promo: ["promo-codes", "*"],
    ledger: ["main", ""],
    invoice: ["invoice-export", "* ↑2"],
    tax: ["tax-rules", "↑1 ↓3"],
    page: ["main", "↓1"],
    dark: ["dark-mode", "*"],
    mc: ["main", ""],
  };
  const AGENTS = [
    ["landing", "claude", "wsl", "11m"],
    ["login", "codex", "wsl", "0m"],
    ["promo", "claude", "wsl", "4m"],
    ["invoice", "claude", "ssh", "3m"],
    ["tax", "opencode", "ssh", "2m"],
    ["dark", "codex", "ssh", "14m"],
  ];
  const USE = {
    claude: ["Claude", 42, "you@example.com", [["5-hour", 42, "resets in 2h 13m"], ["Weekly", 18, "resets Thu 09:00"]]],
    codex: ["Codex", 82, "you@example.com", [["5-hour", 82, "resets in 38m"], ["Weekly", 47, "resets Mon 14:20"]]],
    copilot: ["Copilot", 61, "", [["Premium requests", 61, "resets Fri 01:00"]]],
  };

  const has = (s, id) => id !== "login" || s.st.login;
  const railOf = (s) => {
    const badge = (env) => {
      const n = AGENTS.filter(([id, , e]) => e === env && s.st[id] === "blocked").length;
      const done = AGENTS.some(([id, , e]) => e === env && s.st[id] === "done");
      return n ? `<b class="badge">${n}</b>` : done ? `<span class="ddot"></span>` : "";
    };
    const env = (id) =>
      at(`env-${id}`, `rb${s.env === id ? " on" : ""}`, `Show ${ENVS[id].name}`,
        (ENVS[id].icon ? icon(ENVS[id].icon) : `<span class="srv">BU</span>`) + badge(id));
    const meter = (id) =>
      at(`use-${id}`, `meter${USE[id][1] > 80 ? " warn" : ""}${s.pop === id ? " on" : ""}`,
        `${USE[id][0]}, ${USE[id][1]} percent used${s.pop === id ? ", open" : ""}`, `${icon(id)}<span>${USE[id][1]}%</span>`);
    return `${env("win")}${env("wsl")}${env("ssh")}<div class="rb">${icon("add")}</div><div class="sp"></div>
      ${meter("claude")}${meter("codex")}${meter("copilot")}<div class="rule"></div><div class="rb">${icon("config")}</div>`;
  };

  const panelOf = (s) => {
    const env = ENVS[s.env];
    const attention = AGENTS.filter(([id, , e]) => e === s.env && s.msg[id]);
    const attn = attention.length
      ? `<div class="attn"><div class="sh">Attention <span>${attention.length}</span></div>${attention
          .map(([id, harness, , t]) =>
            at(`go-${id}`, "att", `${ROWS[id][0]}: ${s.msg[id]}`,
              `${status(s.st[id])}<span class="who">${icon(harness)}${ROWS[id][0]}</span><span class="t">${s.ago?.[id] || t}</span><span class="msg">${s.msg[id]}</span>`))
          .join("")}</div>`
      : "";
    const row = (id) =>
      has(s, id)
        ? at(`go-${id}`, `row r-${id}${s.sel === id ? " sel" : ""}${id === "login" ? " fresh" : ""}`, `Open ${ROWS[id][0]}`,
            `<span class="lead">${s.st[id] === "idle" ? "" : status(s.st[id])}</span><span class="name">${ROWS[id][0]}</span><span class="git">${ROWS[id][1]}</span>`)
        : "";
    const tree = env.projects
      .map(([name, ic, color, rows]) =>
        `<div class="row project"><span class="lead">${icon("chevron-down")}</span>${icon(ic, `pico ${color}`)}<span class="name">${name}</span></div>${rows.map(row).join("")}`)
      .join("");
    const agents = AGENTS.filter(([id]) => has(s, id));
    const list = agents
      .map(([id, harness, e, t]) =>
        `<div class="row a-${id}"><span class="lead">${status(s.st[id])}</span>${icon(harness, "harness")}<span class="name">${ROWS[id][0]}</span>${
          e === s.env ? "" : `<span class="env">${ENVS[e].name}</span>`}<span class="t">${s.ago?.[id] || t}</span></div>`)
      .join("");
    return `<div class="phead">${env.name}<span class="tool">${icon("panel-toggle")}</span></div>
      <div class="filter">${icon("search")}Search everything</div>${attn}
      <div class="tree"><div class="sh">Projects ${env.projects.length}</div>${tree}</div>
      <div class="agents"><div class="sh">Agents ${agents.length}</div>${list}</div>`;
  };

  const caps = () =>
    `<div class="cap">${icon("minimize")}</div><div class="cap">${icon("maximize")}</div>${at("close", "cap", "Close the window", icon("window-close"))}`;
  const count = ([more, less]) => `<span class="more">+${more}</span>${less ? `<span class="less">−${less}</span>` : ""}`;
  const stripOf = (s) =>
    `${s.tabs
      .map(([ic, title, st], i) =>
        `<div class="tab${i === s.tab ? " on" : ""}">${icon(ic)}<span class="title">${title}</span>${st === "idle" ? "" : status(st)}${
          i === s.tab ? `<span class="x">${icon("close")}</span>` : ""}</div>`)
      .join("")}<div class="add">${icon("add")}</div><div class="drag"></div>${at("files", `diff${s.side ? " open" : ""}`, "Show the changes: 14 lines", `${icon("files")}${s.count ? count(s.count) : ""}`)}${s.side ? "" : caps()}`;

  // The changes of src/api/client.ts: old number, new number, sign, code.
  const k = (t) => `<span class="k">${t}</span>`;
  const f = (t) => `<span class="fn">${t}</span>`;
  const n = (t) => `<span class="n">${t}</span>`;
  const codeOf = (s) => {
    const rows = [
      [1, "", `${k("import")} { sleep } ${k("from")} <span class="str">'./time'</span>;`],
      [2, "", ""],
      [3, "+", `${k("const")} MAX_RETRIES = ${n(2)};`],
      [4, "+", ""],
      [3, "-", `${k("export async function")} ${f("getJson")}(path) {`],
      [5, "+", `${k("export async function")} ${f("getJson")}(path, attempt = ${n(0)}) {`],
      [6, "", `  ${k("const")} response = ${k("await")} ${f("fetch")}(path);`],
      [7, "+", `  ${k("if")} (response.status &gt;= ${n(500)} &amp;&amp; attempt &lt; MAX_RETRIES) {`, "line"],
      ...(s.fixed ? [[8, "+", `    ${k("await")} ${f("sleep")}(${n(1000)});`, "new"]] : []),
      [s.fixed ? 9 : 8, "+", `    ${k("return")} ${f("getJson")}(path, attempt + ${n(1)});`],
      [s.fixed ? 10 : 9, "+", "  }"],
      [s.fixed ? 11 : 10, "", `  ${k("return")} response.${f("json")}();`],
      [s.fixed ? 12 : 11, "", "}"],
    ];
    const note =
      s.note === "write"
        ? `<div class="note"><div class="nh"><span class="mut">Line 7</span>${at("save", "btn", "Save the comment", "Save")}<span class="ic">${icon("close")}</span></div><p><span class="typed">${COMMENT}</span><i class="caret"></i></p></div>`
        : s.note
          ? `<div class="note"><div class="nh"><b>You</b><span class="mut">${s.note}</span><span class="ic push">${icon("edit")}</span><span class="ic">${icon("close")}</span></div><p>${COMMENT}</p></div>`
          : "";
    return rows
      .map(([no, sign, code, mark]) => {
        const cls = sign === "+" ? "ad" : sign === "-" ? "rm" : "";
        const plus = mark === "line" && (hot.has("plus") || s.note === "write") ? at("plus", "pl", "Comment on line 7", icon("add")) : "";
        return `<div class="cl ${cls}${mark === "new" ? " fresh" : ""}${mark === "line" && hot.has("plus") ? " over" : ""}"><span class="no">${no}</span><span class="sg">${sign}</span><code>${code || " "}</code>${plus}</div>${mark === "line" ? note : ""}`;
      })
      .join("");
  };
  const COMMENT = "Wait a second before you try again.";

  const workOf = (s) =>
    s.changes
      ? `<div class="bar"><b>Not committed</b><span class="mut far">3 files</span><span class="far">${count(s.count)}</span><span class="push"></span>${
          s.note === "Not sent" ? at("send", "btn", "Send 1 comment", "Send 1 comment") : ""
        }<span class="ic">${icon("up")}</span><span class="ic">${icon("down")}</span><span class="ic far">${icon("ws")}</span><span class="ic far">${icon("split")}</span><span class="ic">${icon("more")}</span></div>
         <div class="file"><span class="M">M</span><b>client.ts</b><span class="mut">src/api</span><span class="push">${s.fixed ? count([7, 1]) : count([6, 1])}</span><span class="ic">${icon("add")}</span></div>
         <div class="code">${codeOf(s)}</div>`
      : `<div class="term">${s.term.map((l, i) => (l === ASK ? askOf() : `<span class="l${i >= grown ? " in" : ""}">${l || " "}</span>`)).join("")}</div>`;

  const sideOf = (s) => {
    if (!s.side) return "";
    const file = (act, letter, name, cnt, on, talk) =>
      at(act, `row${on ? " sel" : ""}`, `Show the changes of ${name}`,
        `<span class="lead ${letter}">${letter}</span><span class="name">${name}</span><span class="git">${talk ? icon("comment") : ""}${count(cnt)}</span>`);
    const dir = (name) => `<div class="row dir"><span class="lead">${icon("chevron-down")}</span><span class="name">${name}</span></div>`;
    return `<div class="shead"><span>Files</span><span class="on">Changes <i>3</i></span><span class="drag"></span>${caps()}</div>
      <div class="against"><span class="btn">Not committed</span><span class="mut">Against main ${icon("chevron-down")}</span></div>
      <div class="sh">Staged 1</div>${dir("src/cart")}${file("", "A", "promo.ts", [5, 0])}
      <div class="sh">Not staged 2</div>${dir("src/api")}${file("file", "M", "client.ts", s.fixed ? [7, 1] : [6, 1], s.changes, s.note && s.note !== "write")}${dir("src/cart")}${file("", "M", "CartSummary.tsx", [2, 1])}`;
  };

  const overOf = (s) => {
    if (s.pick)
      return `<div class="picker"><div class="q">Send comments to</div>${at("take", "row sel", "Send to the agent Promo codes, now", `${icon("claude", "harness")}<span class="name">Promo codes</span><span class="git">Now</span>`)}</div>`;
    if (!s.pop) return "";
    const [name, , account, windows] = USE[s.pop];
    return `<div class="pop ${s.pop}"><div class="ph">${icon(s.pop)}<b>${name}</b><span class="push mut">3m ago</span><span class="ic">${icon("refresh")}</span></div><div class="acc">${account || "mojangplsfix"}</div>${windows
      .map(([label, used, reset]) => `<div class="win"><span>${label}</span><b>${used}%</b><span class="mut">${reset}</span><i style="--u:${used / 100}"></i></div>`)
      .join("")}</div>`;
  };

  const toastOf = (s) =>
    s.toast
      ? at("go-landing", "toast", "Notification: landing-page needs input. Allow edit to site/index.html?",
          `<span class="hd"><img src="assets/zookeepr-tray.svg" alt="">zookeepr</span><b>landing-page needs input</b><span>Allow edit to site/index.html?</span><span class="by">Claude Code · zookeepr · WSL · Ubuntu</span>`)
      : "";

  // The desktop behind the closed window, with the tray menu as the app has it.
  const deskOf = (s) =>
    s.closed
      ? `<p class="told">Your agents are still running.</p>
         <div class="menu"><div>2 working · 1 done</div><div>Claude 42 % · Codex 82 % · Copilot 61 %</div><hr>${at("open", "strong", "Open zookeepr", "Open zookeepr")}<div class="fg">Settings</div><hr><div class="fg">Quit zookeepr (stops terminals)</div></div>
         <div class="taskbar">${at("open", "trayicon", "The zookeepr icon beside the clock: open zookeepr", `<img src="assets/zookeepr-tray.svg" alt="">`)}<span>14:32</span></div>`
      : "";

  const VIEWS = { rail: railOf, panel: panelOf, strip: stripOf, work: workOf, side: sideOf, over: overOf, toast: toastOf, desk: deskOf };

  // ---------- what the terminals say ----------
  const dim = (t) => `<span class="dim">${t}</span>`;
  const did = (t) => `<span class="ok">●</span> ${t}`;
  const said = (t) => `<span class="dim">&gt;</span> ${t}`;
  const claude = (dir) => [`<span class="strong">✻ Claude Code</span>`, dim(`  ~/src/${dir}`), ""];
  const ASK = Symbol("ask");
  const askOf = () =>
    `<span class="box"><span class="dim">site/index.html</span>\n\n 40   &lt;h1&gt;zookeepr&lt;/h1&gt;\n<span class="del"> 41 - &lt;p&gt;A multiplexer for agents.&lt;/p&gt;</span>\n<span class="add"> 41 + &lt;p&gt;See which agent needs you.&lt;/p&gt;</span></span>
<span class="l">Do you want to make this edit to index.html?</span>${at("yes", "l pickme", "1. Yes, allow the edit", "› 1. Yes")}<span class="l">  2. Yes, and don't ask again this session</span><span class="l">  3. No, and tell Claude what to do differently (esc)</span>`;
  const SHELL = [`<span class="ok">~/src/zookeepr</span> ${dim("main")}`, "$ git log --oneline -3", `${dim("9f3c2ab")} Tray icon follows the theme`, `${dim("51e07d4")} Faster start`, `${dim("c80aa16")} Fix the resize of a split line`, "$ "];
  const LANDING = [...claude("zookeepr.worktrees/landing-page"), said("Build the landing page in site/"), "", did("Write(site/index.html)"), dim("  └ Wrote 318 lines")];
  const TESTS = [...claude("zookeepr.worktrees/landing-page"), said("Run the tests and fix what fails"), "", did("Bash(npm test)")];
  const PROMO = [...claude("storefront.worktrees/promo-codes"), said("Try a failed request again"), "", did("Update(src/api/client.ts)"), dim("  └ Updated with 6 additions and 1 removal"), "", did("A failed request is now tried two more times.")];
  const INVOICE = [...claude("ledgerline.worktrees/invoice-export"), said("Add a CSV export to the invoice list"), "", did("Read(src/invoices/list.rs)"), dim("  └ Read 184 lines"), "", did("Write(src/invoices/export.rs)"), dim("  └ Wrote 58 lines"), "", did("Bash(cargo test invoices)"), dim("  └ Running…")];
  const PWSH = [`${dim("PS")} C:\\Users\\you\\src\\mc-modpack&gt; .\\gradlew build`, "", "BUILD SUCCESSFUL in 41s", dim("12 actionable tasks: 12 executed"), "", `${dim("PS")} C:\\Users\\you\\src\\mc-modpack&gt; `];
  const HELP = [...claude("zookeepr.worktrees/landing-page"), said("Codex should fix the login redirect, in a worktree of its own")];
  const SPAWN = [...HELP, "", did(`Bash(zookeepr worktree create login-fix --agent codex --prompt "Fix the login redirect")`)];
  const MADE = [...SPAWN, dim(`  └ {"ok":true,"result":{"created":true,"worktree":{"id":"w_5d1c9a07",…`), "", did("Codex works on it in login-fix.")];
  const CODEX = [`<span class="strong">&gt;_ OpenAI Codex</span>${dim(" · ~/src/zookeepr.worktrees/login-fix")}`, "", "› Fix the login redirect", "", "• Explored", dim("  └ Read src/auth/redirect.rs"), "", dim("◦ Working (8s · esc to interrupt)")];

  // ---------- the points ----------
  // A frame: how long it stands while it plays (`t`), what it changes (`set`), what a screen reader hears (`say`), what
  // may be clicked and where that leads (`to`). At `stop` it waits for the visitor once the stage is theirs. `m` is the
  // part of the window a phone shows.
  const BASE = {
    env: "wsl", sel: "landing", ago: null, pop: null, pick: false, side: false, changes: false, note: "", fixed: false, toast: false, closed: false,
    st: { landing: "working", promo: "idle", invoice: "working", tax: "idle", dark: "done" },
    msg: { dark: "Dark mode done, 12 tests pass" },
    tabs: [["claude", "Landing page", "working"], ["shell", "zsh"]], tab: 0, count: [24, 6], term: LANDING, m: "work",
  };
  const st = (o) => ({ ...BASE.st, ...o });
  const landing = (s, extra) => ({ sel: "landing", tabs: [["claude", "Landing page", s], ["shell", "zsh"]], ...extra });
  const POINTS = [
    [
      { t: 2400, m: "panel", say: "You are in a shell. An agent works in landing-page.", set: { sel: "main", tabs: [["shell", "zsh"]], count: null, term: SHELL } },
      { t: 3800, m: "panel", stop: true, to: { "go-landing": 2 }, say: "landing-page needs input. It stands under Attention, and a notification shows it.", set: { st: st({ landing: "blocked" }), msg: { ...BASE.msg, landing: "Allow edit to site/index.html?" }, ago: { landing: "0m" }, toast: true } },
      { t: 3600, m: "work", stop: true, to: { yes: 3 }, say: "The agent asks: make this edit to index.html?", set: landing("blocked", { toast: false, count: [24, 6], term: [...LANDING, "", ASK] }) },
      { t: 1700, m: "work", say: "The agent goes on.", set: landing("working", { st: st({}), msg: BASE.msg, term: [...LANDING, "", did("Update(site/index.html)"), dim("  └ Updated with 1 addition and 1 removal")] }) },
      { t: 3000, m: "work", say: "The agent is done.", set: landing("idle", { st: st({ landing: "idle" }), term: [...LANDING, "", did("Update(site/index.html)"), dim("  └ Updated with 1 addition and 1 removal"), "", did("The landing page is ready.")] }) },
    ],
    [
      { t: 2000, m: "work", stop: true, to: { files: 1 }, say: "The agent in promo-codes has changed three files.", set: { sel: "promo", tabs: [["claude", "Promo codes", "idle"]], count: [13, 2], term: PROMO } },
      { t: 1800, m: "side", stop: true, to: { file: 2 }, say: "The list of changed files is open.", set: { side: true } },
      { t: 2600, m: "work", stop: true, to: { plus: 3 }, say: "The changed lines of client.ts.", set: { changes: true, tabs: [["claude", "Promo codes", "idle"], ["diff", "Changes"]], tab: 1 } },
      { t: 2600, m: "work", stop: true, to: { save: 4 }, say: `A comment on line 7: ${COMMENT}`, set: { note: "write" } },
      { t: 2000, m: "work", stop: true, to: { send: 5 }, say: "The comment stands below the line. It is not sent yet.", set: { note: "Not sent" } },
      { t: 1700, m: "work", stop: true, to: { take: 6 }, say: "Which agent gets it?", set: { pick: true } },
      { t: 2200, m: "work", say: "The agent has your comment and works on it.", set: { pick: false, note: "Sent", st: st({ promo: "working" }), tabs: [["claude", "Promo codes", "working"], ["diff", "Changes"]] } },
      { t: 3600, m: "work", say: "The agent has added a line that waits a second.", set: { note: "Done", fixed: true, count: [14, 2], st: st({ promo: "done" }), msg: { promo: "It waits a second now", ...BASE.msg }, ago: { promo: "0m" }, tabs: [["claude", "Promo codes", "done"], ["diff", "Changes"]] } },
    ],
    [
      { t: 3200, m: "work", stop: true, to: { close: 1 }, say: "An agent runs the tests.", set: { term: [...TESTS, dim("  └ 12 of 48 tests passed")] } },
      { t: 3800, m: "desk", stop: true, to: { open: 2 }, say: "The window is closed. Your agents are still running.", set: { closed: true } },
      { t: 1800, m: "work", say: "The window is back. The tests went on meanwhile.", set: { closed: false, term: [...TESTS, dim("  └ 41 of 48 tests passed")] } },
      { t: 3000, m: "work", say: "All tests pass.", set: landing("idle", { st: st({ landing: "idle" }), term: [...TESTS, dim("  └ 48 of 48 tests passed"), "", did("All tests pass.")] }) },
    ],
    [
      { t: 2800, m: "panel", stop: true, to: { "env-win": 2, "env-ssh": 1 }, say: "WSL Ubuntu: its projects and agents.", set: {} },
      { t: 3600, m: "panel", stop: true, to: { "env-win": 2, "env-wsl": 0 }, say: "The server build: its projects and agents.", set: { env: "ssh", sel: "invoice", tabs: [["claude", "Invoice export", "working"], ["shell", "bash"]], count: [58, 0], term: INVOICE } },
      { t: 3200, m: "panel", stop: true, to: { "env-wsl": 0, "env-ssh": 1 }, say: "Windows itself.", set: { env: "win", sel: "mc", tabs: [["shell", "pwsh"]], count: null, term: PWSH } },
    ],
    [
      { t: 2000, m: "work", say: "You ask Claude to let Codex fix the login.", set: { term: HELP } },
      { t: 2200, m: "work", say: "Claude runs: zookeepr worktree create login-fix, with the agent codex.", set: { term: SPAWN } },
      { t: 3000, m: "panel", stop: true, to: { "go-login": 3 }, say: "The worktree login-fix is there, and Codex works in it.", set: { term: MADE, st: st({ login: "working" }) } },
      { t: 3400, m: "work", say: "Codex works on the login.", set: { sel: "login", tabs: [["codex", "Codex", "working"]], count: null, term: CODEX } },
    ],
    [
      { t: 1600, m: "panel", stop: true, to: { "use-claude": 1, "use-codex": 2, "use-copilot": 3 }, say: "The limits stand at the edge of the window.", set: { pop: null } },
      { t: 3400, m: "panel", stop: true, to: { "use-claude": 0, "use-codex": 2, "use-copilot": 3 }, say: "Claude: 42 percent of 5 hours used, 18 percent of the week.", set: { pop: "claude" } },
      { t: 3000, m: "panel", stop: true, to: { "use-claude": 1, "use-codex": 0, "use-copilot": 3 }, say: "Codex: 82 percent of 5 hours used, 47 percent of the week.", set: { pop: "codex" } },
      { t: 2400, m: "panel", stop: true, to: { "use-claude": 1, "use-codex": 2, "use-copilot": 0 }, say: "Copilot: 61 percent of the premium requests used.", set: { pop: "copilot" } },
    ],
  ];
  // Where a point begins when the visitor picks it: past what only leads up to it.
  const START = [0, 2, 0, 0, 0, 1];
  const SLUGS = tabs.map((t) => t.id);
  const WORDS = tabs.map((t) => t.dataset.say);

  // ---------- playing ----------
  let point = 0;
  let frame = 0;
  let mine = false; // the stage is the visitor's
  let held = false; // the windows are loose (wild.js)
  let halted = false; // stopped with the button
  let seen = false; // in view
  let timer = 0;
  let typing = 0;
  let last = {};
  let terms = [];
  let grown = 0;

  const stateAt = (p, i) => {
    // The points whose frames are choices do not build on each other.
    const own = p === 3 ? [POINTS[p][i]] : POINTS[p].slice(0, i + 1);
    return Object.assign({}, BASE, ...own.map((x) => x.set), { m: POINTS[p][i].m });
  };

  const hush = (el) => {
    for (const c of el.children) {
      if (c.matches("button")) for (const x of c.children) x.setAttribute("aria-hidden", "true");
      else if (c.querySelector("button")) {
        c.removeAttribute("aria-hidden");
        hush(c);
      } else c.setAttribute("aria-hidden", "true");
    }
  };

  const type = (now) => {
    clearInterval(typing);
    const el = $(".typed", panel);
    if (!el || now) return;
    const text = COMMENT;
    let i = 0;
    el.textContent = "";
    typing = setInterval(() => {
      el.textContent = text.slice(0, ++i);
      if (i >= text.length) clearInterval(typing);
    }, 34);
  };

  const draw = () => {
    const f0 = POINTS[point][frame];
    const s = stateAt(point, frame);
    hot = new Set(Object.keys(f0.to || {}));
    grown = 0;
    while (grown < s.term.length && terms[grown] === s.term[grown]) grown++;
    terms = s.term;
    const focus = panel.contains(document.activeElement) ? document.activeElement : null;
    const act = focus?.dataset.do;
    const spin = `spin" style="animation-delay:-${Math.round(performance.now() % 1000)}ms`;
    let wrote = false;
    for (const [name, view] of Object.entries(VIEWS)) {
      const html = view(s);
      if (last[name] === html) continue;
      last[name] = html;
      regions[name].innerHTML = html.replaceAll("SPIN", spin);
      hush(regions[name]);
      wrote ||= name === "work" && s.note === "write";
    }
    if (wrote) type(still.matches);
    regions.app.dataset.m = s.m;
    regions.app.classList.toggle("sided", s.side);
    regions.app.classList.toggle("gone", s.closed);
    regions.app.inert = s.closed;
    if (focus && !panel.contains(document.activeElement)) (act && $(`[data-do="${act}"]`, panel) || panel).focus({ preventScroll: true });
    if (mine) $("#stage-now").textContent = f0.say;
    tabs.forEach((t, i) => {
      t.setAttribute("aria-selected", String(i === point));
      t.tabIndex = i === point ? 0 : -1;
    });
    panel.setAttribute("aria-labelledby", SLUGS[point]);
    $("#stage-title").textContent = tabs[point].dataset.title;
    if ($("#stage-say").textContent !== WORDS[point]) $("#stage-say").textContent = WORDS[point];
  };

  const playing = () => !held && !mine && !halted && seen && !document.hidden && !still.matches;
  // The thin line at the point: how far it has played; full once the visitor has it.
  const mark = () => {
    const f1 = POINTS[point];
    const sum = (list) => list.reduce((a, x) => a + x.t, 0);
    const all = sum(f1);
    tabs.forEach((t, i) => {
      const bar = $("i", t);
      const from = i !== point ? 0 : playing() ? sum(f1.slice(0, frame)) / all : 1;
      bar.style.transition = "none";
      bar.style.transform = `scaleX(${from})`;
      if (i === point && playing()) {
        bar.getBoundingClientRect();
        bar.style.transition = `transform ${f1[frame].t}ms linear`;
        bar.style.transform = `scaleX(${sum(f1.slice(0, frame + 1)) / all})`;
      }
    });
  };

  const schedule = () => {
    clearTimeout(timer);
    timer = 0;
    mark();
    const button = $("#stage-play");
    button.setAttribute("aria-label", mine || halted ? "Play by itself" : "Stop");
    button.classList.toggle("off", mine || halted);
    stage.classList.toggle("mine", mine);
    stage.classList.toggle("idle", !seen || document.hidden);
    const f1 = POINTS[point][frame];
    const end = frame === POINTS[point].length - 1;
    if (held || (mine ? f1.stop || end || document.hidden : !playing())) return;
    timer = setTimeout(() => {
      if (mine) go(point, frame + 1);
      else if (end) go((point + 1) % POINTS.length, 0);
      else {
        // What a click would do is shown as one.
        const next = Object.entries(f1.to || {}).find(([, to]) => to === frame + 1);
        const el = next && $(`[data-do="${next[0]}"]`, panel);
        if (!el) return go(point, frame + 1);
        el.classList.add("press");
        timer = setTimeout(() => go(point, frame + 1), 260);
      }
    }, f1.t);
  };

  const go = (p, i) => {
    if (p !== point) terms = [];
    point = p;
    frame = i;
    // Without motion: straight to where it waits again.
    if (still.matches) while (!POINTS[p][frame].stop && frame < POINTS[p].length - 1) frame++;
    draw();
    schedule();
    stage.classList.toggle("asks", p === 0 && (frame === 1 || frame === 2));
  };

  const take = () => {
    mine = true;
    $("#stage-now").setAttribute("aria-live", "polite");
  };
  const pick = (p) => {
    take();
    if (held) return void (location.hash = SLUGS[p]);
    go(p, START[p]);
    try {
      history.replaceState(null, "", `#${SLUGS[p]}`);
    } catch {}
  };
  const act = (name) => {
    const to = POINTS[point][frame].to?.[name];
    if (to === undefined) return;
    take();
    go(point, to);
  };
  // A click beside what can be clicked: that one shows itself for a moment.
  const hint = () => {
    take();
    schedule();
    for (const el of panel.querySelectorAll(".hot")) {
      el.classList.remove("here");
      el.getBoundingClientRect();
      el.classList.add("here");
    }
  };

  // ---------- the visitor ----------
  panel.addEventListener("click", (e) => {
    const el = e.target.closest("[data-do]");
    if (el) act(el.dataset.do);
    else hint();
  });
  const first = () => $(".hot", panel)?.dataset.do;
  panel.addEventListener("keydown", (e) => {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const to = POINTS[point][frame].to || {};
    const key = e.key.toLowerCase();
    // Enter as the app takes it, `1` and `c` as the agent's question and the changes do, Escape for what is open.
    const name =
      key === "enter" && e.target === panel ? first()
      : key === "1" && to.yes ? "yes"
      : key === "c" && to.plus ? "plus"
      : key === "escape" && point === 5 ? Object.keys(to).find((x) => to[x] === 0)
      : null;
    if (!name) return;
    e.preventDefault();
    act(name);
  });
  panel.addEventListener("animationend", (e) => e.target.classList.remove("in", "fresh", "here"));
  // Tab into the stage: nothing moves under the reader.
  panel.addEventListener("focusin", () => {
    if (mine) return;
    take();
    schedule();
  });
  tabs.forEach((t, i) => {
    t.addEventListener("click", () => pick(i));
    t.addEventListener("keydown", (e) => {
      const to = { ArrowRight: (i + 1) % 6, ArrowLeft: (i + 5) % 6, Home: 0, End: 5 }[e.key];
      if (to === undefined) return;
      e.preventDefault();
      pick(to);
      tabs[to].focus();
    });
  });
  // 1 to 6 choose a point while the stage is in view, but not where something is typed; in the window `1` may be an answer.
  document.addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey || !seen || !/^[1-6]$/.test(e.key)) return;
    if (e.target.closest("input, textarea, select, [contenteditable]")) return;
    pick(e.key - 1);
  });
  let start = null;
  panel.addEventListener("touchstart", (e) => (start = e.touches.length === 1 ? e.touches[0] : null), { passive: true });
  panel.addEventListener("touchend", (e) => {
    if (!start) return;
    const dx = e.changedTouches[0].clientX - start.clientX;
    const dy = e.changedTouches[0].clientY - start.clientY;
    start = null;
    if (Math.abs(dx) < 48 || Math.abs(dx) < 1.6 * Math.abs(dy)) return;
    e.preventDefault(); // no click after it
    pick((point + (dx < 0 ? 1 : 5)) % 6);
  });
  $("#stage-play").addEventListener("click", () => {
    if (mine || halted) {
      mine = halted = false;
      $("#stage-now").setAttribute("aria-live", "off");
      go(point, frame === POINTS[point].length - 1 ? 0 : frame);
    } else {
      halted = true;
      schedule();
    }
  });

  new IntersectionObserver(
    ([e]) => {
      seen = e.intersectionRatio >= 0.35;
      // Once it stands straight it stays so (raw.css).
      if (e.intersectionRatio >= 0.97) $(".set").classList.add("placed");
      schedule();
    },
    { threshold: [0.35, 0.97] },
  ).observe(panel);
  document.addEventListener("visibilitychange", schedule);
  still.addEventListener("change", () => go(point, frame));
  stage.addEventListener("stage-hold", () => {
    held = true;
    mine = halted = false;
    $("#stage-now").setAttribute("aria-live", "off");
    schedule();
  });
  // Where the windows fly to: the first point, with the agent that asks.
  stage.addEventListener("stage-show", () => go(0, 1));
  stage.addEventListener("stage-go", (e) => {
    held = false;
    if (e.detail.pressed) take();
    const p = SLUGS.indexOf(e.detail.then);
    if (p >= 0) pick(p);
    else go(0, 1);
  });
  const linked = () => {
    if (held) return false;
    const p = SLUGS.indexOf(location.hash.slice(1));
    if (p >= 0) pick(p);
    return p >= 0;
  };
  window.addEventListener("hashchange", linked);
  if (!linked()) go(0, 0);
})();
