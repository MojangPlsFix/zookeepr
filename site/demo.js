// The stage: its six points, the one time it plays by itself, and the visitor's keys.
"use strict";
(() => {
  const $ = (s) => document.querySelector(s);
  const tabs = [...document.querySelectorAll(".points [role=tab]")];
  const cue = $("#stage-cue");
  const calm = matchMedia("(prefers-reduced-motion: reduce)");
  let seen = false;
  let point = 0;

  // Later, but only while somebody sees the window. What nobody asked for also waits until no pointer is over the lists,
  // so that no row moves away under it.
  Demo.later = (ms, does, unasked) => {
    const mine = turn;
    const go = () => (mine !== turn ? null : !seen || document.hidden || (unasked && $(".frame .panel:hover, .frame .att:hover")) ? setTimeout(go, 200) : does());
    setTimeout(go, ms);
  };
  // The window from the beginning. What was still to come from before does not come.
  let turn = 0;
  let M, S, A, V;
  const begin = () => {
    turn++;
    M = Demo.model();
    ({ S, A } = M);
    V = Demo.view(M);
    Demo.state = S;
  };
  begin();
  // Where the visitor is in the story of a point, and which stories are over.
  const done = tabs.map(() => false);
  let from = 0; // the first of his deeds that counts for this point
  let over = null; // how it ended
  let needs = 0;
  let fresh = true;
  const next = $("#next");
  const ring = Demo.ring($(".stage"));
  Demo.changed = () => {
    V.draw();
    $("#start-over").hidden = !S.touched;
    $("#reopen").hidden = !S.closed.length;
    const g = over || Demo.guide(M, point, from);
    if (g.end && !over) {
      over = g;
      fresh = true;
      done[point] = true;
      tabs[point].classList.add("done");
      tabs[point].setAttribute("aria-description", "done");
      if (point === 5) g.words += " That is zookeepr.";
    }
    next.hidden = !over && !done[point]; // who comes back may go on at once
    const label = point === 5 ? "Install it" : `Next: ${tabs[point + 1]?.textContent}`;
    if (next.textContent !== label) next.textContent = label;
    const words = `${g.step ? `${g.step} of ${g.of}` : ""}|${g.words}`;
    if (cue.dataset.words !== words) {
      cue.dataset.words = words;
      cue.replaceChildren(g.words);
      if (g.step) cue.prepend(Object.assign(document.createElement("span"), { className: "step", textContent: `${g.step} of ${g.of}` }));
    }
    ring.set(over ? "next" : g.at, over ? next : g.at ? target(g.at) : null, fresh, !over && done[point]);
    fresh = false;
    if (S.toast && ring.target) setTimeout(() => ring.target?.dataset.ring && uncover(ring.target), 200);
    if (g.need && !needs && played)
      needs = setTimeout(() => {
        needs = 0;
        if (over) return;
        if (g.need === "spawn") return M.spawn(), Demo.changed();
        if (!M.askNext(1600)) over = { end: true, words: "Nobody is left to ask." };
        Demo.changed();
      }, S.log.length > from ? 4000 : 300);
  };
  const target = (at) => [...$(".frame").querySelectorAll(`[data-g="${CSS.escape(at)}"]`)].find((x) => !x.closest("[inert]"));
  // The mark is to be seen: its list scrolls to it, and a notification does not lie on it.
  Demo.sight = (el) => {
    const list = el.closest(".code, .list, .lists, .agents, .term");
    if (list) {
      const [r, l] = [el.getBoundingClientRect(), list.getBoundingClientRect()];
      const up = r.top - l.top - (list.matches(".code") ? 72 : 4);
      const down = r.bottom - l.bottom + 40;
      if (r.top < l.top + (list.matches(".code") ? 32 : 0) || r.bottom > l.bottom) list.scrollBy({ top: up < 0 ? up : down, behavior: calm.matches ? "auto" : "smooth" });
    }
    uncover(el);
  };
  const uncover = (el) => {
    const note = $(".toast:not([inert])");
    if (!note || note.contains(el) || !$(".frame").contains(el)) return;
    const [a, b] = [note.getBoundingClientRect(), el.getBoundingClientRect()];
    if (a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top) (S.toast = null), Demo.changed();
  };

  // A point takes the window from where it is to the right place.
  const BRING = [
    () => {
      if (M.attention().some((t) => t.status === "blocked")) {
        const wt = M.here();
        if (S.tabs[wt.tab]?.ask) M.go("main");
      } else {
        M.go("main");
        M.askNext(1600);
      }
      if (M.small()) S.panel = true;
    },
    () => {
      M.go("promo");
      if (!M.small()) S.side = "changes";
      if (M.narrow()) S.panel = false;
      M.page({ kind: "changes" });
      if (!S.writing && !S.wt.promo.notes.length) S.goto = "src/api/client.ts";
    },
    () => {
      M.tests();
      M.reveal("tests");
      S.side = null;
    },
    () => {
      S.side = null;
      S.panel = true;
    },
    () => {
      if (S.tabs.login) M.reveal("login");
      else M.go("main");
      if (!S.wt.login) {
        M.spawn();
        M.reveal("login");
      }
      S.side = null;
      if (!M.small()) S.panel = true;
    },
    () => {
      S.side = null;
      S.panel = true;
    },
  ];
  const mark = (p) => {
    point = p;
    tabs.forEach((t, i) => {
      t.setAttribute("aria-selected", String(i === p));
      t.tabIndex = i === p ? 0 : -1;
    });
    $("#stage-window").setAttribute("aria-labelledby", tabs[p].id);
    $("#stage-title").textContent = tabs[p].dataset.title;
    $("#stage-say").textContent = tabs[p].dataset.say;
  };
  let played = false;
  const pick = (p, { link, focus } = {}) => {
    const way = Math.sign(p - point);
    played = true;
    S.open = true;
    S.menu = S.pop = S.toast = null;
    BRING[p]();
    mark(p);
    from = S.log.length;
    over = null;
    fresh = true;
    clearTimeout(needs);
    needs = 0;
    Demo.changed();
    if (way && !calm.matches) $(".app").animate([{ transform: `translateX(${way * 32}px)`, opacity: 0.3 }, { transform: "none", opacity: 1 }], { duration: 180, easing: "cubic-bezier(0.22, 0.8, 0.3, 1)" });
    if (focus) tabs[p].focus({ preventScroll: true });
    if (link) return;
    try {
      history.replaceState(null, "", `#${tabs[p].id}`);
    } catch {}
  };
  next.onclick = () => {
    if (point < 5) return pick(point + 1, { focus: true });
    const box = $("#install");
    box.scrollIntoView({ behavior: calm.matches ? "auto" : "smooth", block: "center" });
    box.querySelector('[aria-selected="true"]').focus({ preventScroll: true });
    const copy = [...box.querySelectorAll(".copy")].find((b) => b.offsetParent);
    ring.set("install", null, true);
    copy.dataset.ring = "go";
    setTimeout(() => copy.removeAttribute("data-ring"), 8000);
  };
  tabs.forEach((t, i) => {
    t.onclick = () => pick(i);
    t.onkeydown = (e) => {
      const to = { Home: 0, End: 5 }[e.key];
      if (to === undefined) return;
      e.preventDefault();
      pick(to, { focus: true });
    };
  });
  // Left and right go through the points wherever nothing else takes them: not in a field, and not in a list of the window.
  document.addEventListener("keydown", (e) => {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
    if (!step || !seen || e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return;
    if (e.target.closest("input, textarea, .install, .term, .code") || (e.target.closest(".frame") && e.target.closest("button"))) return;
    const p = point + step;
    if (!tabs[p]) return;
    e.preventDefault();
    pick(p, { focus: !!e.target.closest(".points") });
  });
  $("#start-over").onclick = () => {
    begin();
    played = false;
    over = null;
    from = 0;
    fresh = true;
    clearTimeout(needs);
    needs = 0;
    done.fill(false);
    for (const t of tabs) t.classList.remove("done"), t.removeAttribute("aria-description");
    mark(0);
    Demo.changed();
    play();
    tabs[0].focus();
  };
  $("#reopen").onclick = () => A.reopen();

  // ---------- keys, as the app takes them ----------
  $(".frame").addEventListener("keydown", (e) => {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const field = e.target.closest("textarea");
    const t = S.tabs[M.here().tab];
    if (e.key === "Escape") {
      if (S.writing) A.unwrite();
      else if (S.menu || S.pop) A.dismiss();
      else return;
      return e.preventDefault();
    }
    if (field) return;
    if (S.open && !S.menu && t?.ask && t.ask.options[e.key - 1]) return e.preventDefault(), A.answer(t, e.key - 1);
    const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key];
    const list = e.target.closest("button")?.closest(".rail, .panel, .strip, .code, .list, .picker, .dialog, .ask");
    if (!step || !list) return;
    e.preventDefault();
    const all = [...list.querySelectorAll("button:not(:disabled)")];
    const to = all[(all.indexOf(e.target.closest("button")) + step + all.length) % all.length];
    list._at = to;
    for (const b of all) if (!b.closest(".picker, .dialog, .ask")) b.tabIndex = b === to ? 0 : -1;
    to.focus();
  });

  // ---------- the one time it plays by itself ----------
  const play = () => {
    if (played) return;
    played = true;
    // A pointer that lies over the window stops it before a row moves; then point 1 brings the question.
    needs = 1; // the question is on its way
    Demo.later(1200, () => ((needs = 0), M.askNext(calm.matches ? 0 : 1600), Demo.changed()), true);
    M.life();
  };
  mark(0);
  new IntersectionObserver(
    ([e]) => {
      seen = e.isIntersecting;
      if (seen) play();
    },
    { threshold: 0.4 },
  ).observe($(".frame"));
  Demo.changed();
  const linked = () => {
    const p = tabs.findIndex((t) => `#${t.id}` === location.hash);
    if (p >= 0) pick(p, { link: true });
  };
  addEventListener("hashchange", linked);
  linked();
  matchMedia("(max-width: 760px)").addEventListener("change", () => Demo.changed());
  // A swipe over the window goes to the next point.
  let touch = null;
  $(".frame").addEventListener("touchstart", (e) => (touch = e.touches.length === 1 ? e.touches[0] : null), { passive: true });
  $(".frame").addEventListener("touchend", (e) => {
    const [dx, dy] = touch ? [e.changedTouches[0].clientX - touch.clientX, e.changedTouches[0].clientY - touch.clientY] : [0, 0];
    touch = null;
    if (Math.abs(dx) < 70 || Math.abs(dx) < 2 * Math.abs(dy) || e.target.closest("textarea")) return;
    e.preventDefault(); // no click after it
    const p = point + (dx < 0 ? 1 : -1);
    if (tabs[p]) pick(p);
  });
})();
