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
  Demo.changed = () => {
    V.draw();
    $("#start-over").hidden = !S.touched;
    $("#reopen").hidden = !S.closed.length;
    const words = tell();
    if (cue.textContent !== words) cue.textContent = words;
  };

  // One line of what can be done now.
  const tell = () => {
    const wt = M.here();
    const t = S.tabs[wt.tab];
    if (!S.open) return "Click the zookeepr icon beside the clock.";
    if (S.menu?.kind === "send") return "Choose the agent.";
    if (S.menu?.kind === "new") return "Choose what to start.";
    if (S.menu) return "";
    if (S.writing && wt.tab === "page") return "Write what should change, then Save.";
    if (wt.tab === "page" && M.drafts(wt).length) return "Send your comment, or write another one.";
    if (t?.ask) return "Answer the agent.";
    if (point === 1 && wt.tab === "page" && wt.page.kind === "changes") return wt.notes.some((n) => n.state === "sent") ? "The agent has your comment." : wt.notes.length ? "Your comment is done. Write another one." : "Click + on a line.";
    if (point === 2) return "Close the window, at its top right.";
    if (point === 3) return "Click another system on the left edge.";
    if (point === 4) return S.wt.login ? "Click login-fix to watch the new agent." : "Claude is about to start a second agent.";
    if (point === 5) return "Click another limit.";
    if (M.attention().some((x) => x.status === "blocked")) return "Click the agent that asks.";
    return t?.status === "working" ? "The agent works. Look around meanwhile." : S.touched ? "" : "Two agents are at work.";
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
      const env = S.env === "ssh" ? "win" : "ssh";
      S.env = env;
      S.side = null;
      S.panel = true;
    },
    () => {
      M.spawn();
      M.reveal(S.tabs["login-ai"] ? "login-ai" : "login");
      S.side = null;
      if (!M.small()) S.panel = true;
    },
    () => {
      S.pop = S.pop === "claude" ? "codex" : "claude";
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
  const pick = (p, link) => {
    played = true;
    S.open = true;
    S.menu = S.pop = S.toast = null;
    BRING[p]();
    mark(p);
    Demo.changed();
    if (link) return;
    try {
      history.replaceState(null, "", `#${tabs[p].id}`);
    } catch {}
  };
  tabs.forEach((t, i) => {
    t.onclick = () => pick(i);
    t.onkeydown = (e) => {
      const to = { ArrowRight: (i + 1) % 6, ArrowLeft: (i + 5) % 6, Home: 0, End: 5 }[e.key];
      if (to === undefined) return;
      e.preventDefault();
      pick(to);
      tabs[to].focus();
    };
  });
  $("#start-over").onclick = () => {
    begin();
    played = false;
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
    Demo.later(1200, () => (M.askNext(calm.matches ? 0 : 1600), Demo.changed()), true);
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
    if (p >= 0) pick(p, true);
  };
  addEventListener("hashchange", linked);
  linked();
  matchMedia("(max-width: 760px)").addEventListener("change", () => Demo.changed());
  // A swipe over the window goes to the next point.
  let from = null;
  $(".frame").addEventListener("touchstart", (e) => (from = e.touches.length === 1 ? e.touches[0] : null), { passive: true });
  $(".frame").addEventListener("touchend", (e) => {
    const [dx, dy] = from ? [e.changedTouches[0].clientX - from.clientX, e.changedTouches[0].clientY - from.clientY] : [0, 0];
    from = null;
    if (Math.abs(dx) < 70 || Math.abs(dx) < 2 * Math.abs(dy) || e.target.closest("textarea")) return;
    e.preventDefault(); // no click after it
    pick((point + (dx < 0 ? 1 : 5)) % 6);
  });
})();
