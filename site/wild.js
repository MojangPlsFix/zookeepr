// The page's one piece of theatre: a dozen agents' windows lie about until the key brings them into the one window of the
// stage, where each is a row. Only transforms and opacity move. Without this file, without motion and by a link to a
// point the stage is there at once.
(() => {
  "use strict";
  const stage = document.querySelector(".stage");
  const set = stage.querySelector(".set");
  const opening = document.querySelector(".opening");
  const keys = [document.querySelector("#key"), document.querySelector("#loose")];
  const calm = matchMedia("(prefers-reduced-motion: reduce)");
  if (calm.matches || document.querySelector(".tabs")?.querySelector(`[id="${CSS.escape(location.hash.slice(1) || "-")}"]`)) return;

  // Who, where it belongs in the window, how it stands, and its last lines.
  const WINDOWS = [
    ["claude", "landing-page", ".r-landing", "blocked", ["Write(site/index.html)", "Make this edit to index.html?", "› 1. Yes   2. No"]],
    ["codex", "dark-mode", ".a-dark", "done", ["Edited src/theme.css +48 -12", "Dark mode done, 12 tests pass"]],
    ["claude", "invoice-export", ".a-invoice", "working", ["Write(src/invoices/export.rs)", "Bash(cargo test invoices)", "Running…"]],
    ["shell", "zookeepr", ".r-main", "", ["$ git log --oneline -3", "9f3c2ab Tray icon follows the theme"]],
    ["claude", "promo-codes", ".r-promo", "idle", ["Update(src/api/client.ts)", "A failed request is now tried", "two more times."]],
    ["opencode", "tax-rules", ".a-tax", "idle", ["Round per line, as you said.", "All 31 tests pass."]],
    ["shell", "mc-modpack", ".rail .rb", "", ["PS> .\\gradlew build", "BUILD SUCCESSFUL in 41s"]],
    ["shell", "fix-resize", ".r-resize", "", ["$ npm run dev", "ready on localhost:5173"]],
    ["shell", "storefront", ".r-shop", "", ["$ git pull", "Already up to date."]],
    ["shell", "status-page", ".rail .rb:nth-child(3)", "", ["$ tail -f deploy.log", "14:31 deploy finished"]],
    ["shell", "ledgerline", ".rail .rb:nth-child(3)", "", ["$ psql ledger", "ledger=# \\dt", "(14 rows)"]],
    ["shell", "zsh", ".strip .tab", "", ["$ htop", "load 1.42 0.97 0.80"]],
  ];
  const icon = (name, cls = "") => `<svg class="i ${cls}"><use href="#i-${name}"/></svg>`;
  const MARK = { blocked: "!", done: icon("check"), working: icon("loading", "spin"), idle: icon("circle") };
  const layer = document.createElement("div");
  layer.className = "wild";
  layer.setAttribute("aria-hidden", "true");
  layer.innerHTML = WINDOWS.map(
    ([who, name, , st, lines], i) =>
      `<div class="w" style="--n:${i}"><div class="d"><div class="wt">${icon(who)}<span>${name}</span>${st ? `<span class="st ${st}">${MARK[st]}</span>` : ""}</div><pre>${lines.join("\n")}</pre></div></div>`,
  ).join("");
  set.prepend(layer);
  const wins = [...layer.children];

  // Where they lie: in the empty place beside the title, and over the place of the window. Fractions of those two, a turn.
  const BESIDE = [[0.02, 0.5, -5], [0.7, 0, 5]];
  const OVER = [[0.03, 0.01, 4], [0.27, 0.05, -6], [0.51, -0.01, 3], [0.74, 0.08, -4], [0.12, 0.34, -3], [0.38, 0.38, 5], [0.62, 0.36, -5], [0.82, 0.42, 6], [0.22, 0.68, 3], [0.55, 0.72, -4]];
  let places = [];
  const lay = () => {
    const at = layer.getBoundingClientRect();
    const wide = document.documentElement.clientWidth;
    const mark = document.querySelector(".mark").getBoundingClientRect();
    const line = document.createRange();
    line.selectNodeContents(document.querySelector("h1").firstChild);
    const top = Math.max(mark.top, line.getBoundingClientRect().bottom + 14);
    const lede = document.querySelector(".lede").getBoundingClientRect();
    const [w, h] = [wins[0].offsetWidth, wins[0].offsetHeight];
    // Beside the title only where there is a place for them that no word stands in.
    const free = { x: mark.right + 32, y: top, w: wide - mark.right - 32, h: lede.top - top - 12 };
    const beside = free.w > 1.6 * w && free.h > h + 8 ? BESIDE.map(([x, y, r]) => [free.x + x * (free.w - 0.6 * w), free.y + y * (free.h - h), r]) : [];
    const count = wide < 761 ? 6 : 12;
    const box = set.getBoundingClientRect();
    const phone = [[0.02, 0.02, -4], [0.36, 0.17, 5], [0.0, 0.33, 3], [0.34, 0.49, -5], [0.04, 0.65, 4], [0.36, 0.8, -3]];
    const over = (wide < 761 ? phone : OVER).map(([x, y, r]) => [x * wide, box.top + y * box.height, r]);
    places = [...beside, ...over].slice(0, count).map(([x, y, r]) => ({ x: x - at.left, y: y - at.top, r }));
    // The one that asks lies where it is seen: in the front row over the window.
    if (beside.length) places.splice(0, 0, ...places.splice(3, 1));
    wins.forEach((el, i) => {
      el.hidden = !places[i];
      if (places[i]) el.style.transform = lying(places[i]);
    });
  };
  const lying = (p) => `translate(${p.x}px, ${p.y}px) rotate(${p.r}deg)`;
  const home = (i) => {
    const at = layer.getBoundingClientRect();
    const el = [...stage.querySelectorAll(WINDOWS[i][2])].find((x) => x.getClientRects().length) || stage.querySelector(".frame");
    const to = el.getBoundingClientRect();
    return `translate(${to.left - at.left}px, ${to.top - at.top}px) scale(${Math.min(1.4, to.width / wins[i].offsetWidth)}, ${Math.min(1, to.height / wins[i].offsetHeight)})`;
  };

  let loose = false;
  let busy = false;
  let timer = 0;
  const TURN = 760;
  const say = () => {
    keys[1].setAttribute("aria-label", "Let them loose");
    opening.inert = !loose;
    stage.classList.toggle("loose", loose);
    document.querySelector("#stage-window").inert = loose;
  };
  const fly = (inwards) =>
    wins.map((el, i) => {
      if (!places[i]) return null;
      const from = lying(places[i]);
      const frames = [{ transform: from, opacity: 1 }, { opacity: 1, offset: 0.7 }, { transform: home(i), opacity: 0 }];
      return el.animate(frames, {
        duration: TURN, delay: (inwards ? i : wins.length - i) * 34, fill: "both",
        easing: "cubic-bezier(0.5, 0, 0.15, 1)", direction: inwards ? "normal" : "reverse",
      }).finished;
    });

  const tame = async (pressed, then) => {
    clearTimeout(timer);
    if (!loose || busy) return;
    busy = true;
    // The window itself stands straight while they come.
    set.classList.add("placed", "coming");
    stage.dispatchEvent(new CustomEvent("stage-show"));
    loose = false;
    const flights = fly(true);
    say();
    const held = document.activeElement === keys[0] || document.activeElement === document.body;
    if (pressed && stage.getBoundingClientRect().bottom > innerHeight + 80) stage.scrollIntoView({ behavior: "smooth", block: "start" });
    await Promise.all(flights);
    layer.hidden = true;
    set.classList.remove("coming");
    busy = false;
    stage.dispatchEvent(new CustomEvent("stage-go", { detail: { pressed, then } }));
    if (pressed && held) document.querySelector("#stage-window").focus({ preventScroll: true });
  };
  const free = async () => {
    if (loose || busy) return;
    busy = true;
    stage.dispatchEvent(new CustomEvent("stage-hold"));
    layer.hidden = false;
    lay();
    loose = true;
    const flights = fly(false);
    say();
    await Promise.all(flights);
    for (const a of wins.flatMap((el) => el.getAnimations())) a.cancel();
    busy = false;
    keys[0].focus({ preventScroll: true });
  };

  keys[0].addEventListener("click", () => tame(true));
  keys[1].addEventListener("click", free);
  document.addEventListener("keydown", (e) => {
    if (e.ctrlKey || e.altKey || e.metaKey || e.target.closest("input, textarea, select, [contenteditable]")) return;
    if (e.key.toLowerCase() === "k") loose ? tame(true) : free();
  });
  // A link to a point, or one of its numbers: they come in, and it stands there.
  window.addEventListener("hashchange", () => tame(true, location.hash.slice(1)));
  new IntersectionObserver(
    ([e]) => {
      clearTimeout(timer);
      layer.classList.toggle("rest", !e.isIntersecting);
      if (loose && !busy && e.intersectionRatio >= 0.35) timer = setTimeout(() => tame(false), 4000);
    },
    { threshold: [0, 0.35] },
  ).observe(set);
  let width = 0;
  addEventListener("resize", () => {
    if (loose && !busy && width !== innerWidth) lay();
    width = innerWidth;
  });
  calm.addEventListener("change", () => tame(false));

  stage.dispatchEvent(new CustomEvent("stage-hold"));
  document.documentElement.classList.add("theatre");
  loose = true;
  say();
  lay();
  document.fonts.ready.then(() => loose && !busy && lay());
})();
