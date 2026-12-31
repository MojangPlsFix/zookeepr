// The guide through the window: each point is a small story, and at any time one thing is the next to press. What was
// done is read from the state, so a detour only changes the way. `Demo.guide` says what is next; `Demo.ring` marks it.
"use strict";
Demo.guide = (M, point, from) => {
  const { S } = M;
  const since = S.log.slice(from);
  const did = (what) => since.includes(what);
  const wt = M.here();
  const small = M.small();
  const LIMITS = 6;
  const to = (at, words, step, of) => ({ at, words, step, of });
  const wait = (words, need) => ({ words, need });
  const end = (words) => ({ end: true, words });

  // ---------- the way back ----------
  const clear = (menu) => {
    if (!S.open) return to("tray", "Click the zookeepr icon beside the clock.");
    if (S.edit) return menu === "edit" ? null : to("cancel", "Close this first.");
    if (S.menu?.kind === "confirm") return to("cancel", "Close this first.");
    if (S.menu && S.menu.kind !== menu) return to("dismiss", S.menu.kind === "palette" ? "Click beside the list to close it." : "Click beside the menu to close it.");
    if (S.pop && point !== LIMITS) return to(`pop-${S.pop}`, "Close the limits.");
  };
  const lists = () => (small && S.side ? to("side-x", "Close the sidebar.") : !S.panel ? to("panel", "Show the projects and agents.") : null);
  const work = () => (small && S.side ? to("side-x", "Close the sidebar.") : small && S.panel ? (S.folded[wt.project] ? to(`p-${wt.project}`, `Unfold ${S.projects[wt.project].name}.`) : to(`w-${wt.id}`, `Go back to ${wt.name}.`)) : null);
  const front = (id) => {
    const goal = S.wt[id];
    if (wt.id === id && !(small && (S.panel || S.side))) return null;
    if (wt.id === id) return work();
    return lists() || (S.env !== goal.env ? to(`env-${goal.env}`, `Go to ${M.W.ENVS[goal.env].name}.`) : S.folded[goal.project] ? to(`p-${goal.project}`, `Unfold ${S.projects[goal.project].name}.`) : to(`w-${id}`, `Click ${goal.name}.`));
  };
  // A changed file, or the folder it is hidden in.
  const changed = (f) => {
    const parts = f.path.split("/").slice(0, -1);
    const keys = parts.map((_, i) => `${wt.id}!${f.staged ? "Staged" : "Not staged"}/${parts.slice(0, i + 1).join("/")}`);
    const key = !S.asList && keys.find((key) => S.folders[key]);
    return key ? to(`fo-${key}`, "Unfold this folder.", 1, 4) : to(`ch-${f.path}`, "Click a changed file.", 1, 4);
  };
  const answer = (t, step, of) => {
    if (wt.id === t.wt && wt.tab === t.id) return work() || to("opt-0", "Answer the agent.", step + 1, of);
    if (S.toast?.tab === t.id && (!S.panel || (small && S.side))) return to(`toast-${t.id}`, "Click the notification.", step, of);
    return lists() || to(`att-${t.id}`, "Click the agent that asks.", step, of);
  };

  const STORIES = [
    () => {
      if (did("answer")) return end("Answered. It works on.");
      const t = M.attention().find((x) => x.status === "blocked");
      return clear() || (t ? answer(t, 1, 2) : wait("Two agents are at work. One will ask you soon.", "ask"));
    },
    () => {
      const own = (w) => M.terminals(w).filter((t) => t.kind !== "shell");
      const goal = wt.page?.kind === "changes" && wt.files.length ? wt : S.wt.promo || Object.values(S.wt).find((w) => w.files.length);
      if (!goal) return end("No changes are left to read.");
      if (did("send")) {
        const open = Object.values(S.wt).some((w) => w.notes.some((n) => n.state === "sent") && own(w).some((t) => t.steps.length || t.busy || t.ask));
        if (!open) return end("Done. Your words are in the code.");
        const asks = own(goal).find((t) => t.ask);
        return clear() || (asks ? answer(asks, 4, 4) : wait("The agent has your comment."));
      }
      if (S.menu?.kind === "send" && own(wt).some((t) => t.status !== "blocked")) return to("to", "Choose the agent.", 4, 4);
      const mine = M.drafts(goal).length > 0;
      if (mine && !own(goal).length && S.menu?.kind === "new") return to("new-claude", "Start an agent for it.", 3, 4);
      if (S.shut[`${goal.id}:${S.writing?.path}`]) S.writing = null;
      const back = clear() || front(goal.id);
      if (back) return back;
      if (mine && !own(goal).length) return to("add", "This worktree needs an agent.", 3, 4);
      const asks = mine && own(goal).every((t) => t.ask) && own(goal)[0];
      if (asks) return wt.tab === asks.id ? answer(asks, 3, 4) : to(`tab-${asks.id}`, "Answer the agent first.", 3, 4);
      if (goal.tab !== "page" || goal.page.kind !== "changes") {
        if (goal.page?.kind === "changes") return to("tab-page", "Go to the changes.");
        if (!S.side) return to("files", "Open the changes.", 1, 4);
        if (S.side !== "changes") return to("sd-changes", "Click Changes.", 1, 4);
        return changed(goal.files.find((f) => f.path.endsWith("client.ts")) || goal.files[0]);
      }
      if (S.writing?.wt === goal.id) return S.writing.text.trim() ? to("save", "Write what should change, or take this. Then Save.", 2, 4) : to("drop", "An empty comment says nothing. Write one, or drop it.", 2, 4);
      if (mine) return to("send", "Send your comment.", 3, 4);
      const seen = goal.files.filter((f) => !S.shut[`${goal.id}:${f.path}`]);
      if (!seen.length) return to(`un-${goal.files[0].path}`, "Unfold this file.", 1, 4);
      const rows = seen.flatMap((f) => f.rows);
      const row = rows.find((r) => /attempt < MAX/.test(r.text) && !goal.notes.some((n) => n.row === r.id)) || rows.find((r) => r.sign === "+" && r.text) || rows[0];
      return to(`pl-${row.id}`, "Click + on this line.", 1, 4);
    },
    () => {
      if (did("close") && since.lastIndexOf("open") > since.indexOf("close")) return end("Back, and nothing stood still.");
      if (!S.open) return to("tray", "Your agents run on. Click the icon beside the clock.", 2, 2);
      return clear() || work() || to("close", "Close the window.", 1, 2);
    },
    () => {
      const seen = new Set(since.filter((x) => x.startsWith("env-")).map((x) => x.slice(4)));
      const left = ["ssh", "win", "wsl"].filter((id) => !seen.has(id) && id !== S.env);
      if (seen.size >= 2 && S.open) return end("Three systems, one window.");
      return clear() || lists() || to(`env-${left[0]}`, `Click ${{ ssh: "BU, a server", win: "Windows", wsl: "Ubuntu, in WSL" }[left[0]]}.`, seen.size + 1, 2);
    },
    () => {
      const asks = S.tabs.login?.ask && S.tabs.login;
      if (S.wt.login && wt.id === "login" && S.open && !(small && (S.panel || S.side))) return end("Codex is at work there. Claude started it.");
      if (S.wt.login) return clear() || { ...front("login"), step: 2, of: 2 };
      return clear() || (asks ? { ...answer(asks, 1, 2), words: wt.tab === asks.id && !work() ? "Claude wants to start Codex. Let it." : "Click the agent that asks.", step: 1, of: 2 } : wait("Claude gets to work.", "spawn"));
    },
    () => {
      const hold = matchMedia("(hover: none)").matches;
      if (did("edit") && !S.edit) return end("It looks like yours now. The same menu pins it to the top.");
      if (S.edit) return clear("edit") || (S.edit.wrong ? to("cancel", "It needs a name. Type one, or cancel.", 4, 4) : S.edit.icon ? to("edit-save", "A colour too, if you like. Then Save.", 4, 4) : to("ic-flask", "Pick an icon.", 3, 4));
      if (S.menu?.rows?.some((r) => r.id === "edit")) return to("mi-edit", "Click Edit.", 2, 4);
      if (S.menu?.kind === "new") return to("new-shell", "Start a shell.", 1, 4);
      const back = clear() || work();
      if (back) return back;
      const t = S.tabs[wt.tab] || M.terminals(wt)[0];
      return t ? to(`tab-${t.id}`, hold ? "Hold this tab down." : "Right-click this tab.", 1, 4) : to("add", "Open a tab.", 1, 4);
    },
    () => {
      const seen = new Set(since.filter((x) => x.startsWith("pop-")));
      if (seen.size >= 2) return end("Always there, never in the way.");
      const next = ["claude", "codex", "copilot"].find((id) => !seen.has(`pop-${id}`));
      return clear() || lists() || to(`pop-${next}`, `Click ${{ claude: "Claude", codex: "Codex", copilot: "Copilot" }[next]}'s limit.`, seen.size + 1, 2);
    },
  ];
  return STORIES[point]();
};

// The mark: a ring that breathes a few rounds, rests, and comes back. After a detour it leaves him alone for a while.
Demo.ring = (stage) => {
  const AFTER = 6000;
  let key = null;
  let el = null;
  let timer = 0;
  let strayed = 0;
  const off = () => {
    clearTimeout(timer);
    el?.removeAttribute("data-ring");
  };
  const breathe = () => {
    if (!el?.isConnected) return;
    Demo.sight(el);
    if (!el?.isConnected) return;
    el.dataset.ring = "go";
    timer = setTimeout(() => {
      el.dataset.ring = "rest";
      timer = setTimeout(breathe, AFTER);
    }, 8000);
  };
  const aim = (wait) => {
    off();
    if (el) timer = setTimeout(breathe, wait);
  };
  const pressed = (e) => {
    // Before what it does has changed the window.
    const hit = el?.contains(e.target);
    strayed = hit ? 0 : strayed + 1;
    if (!hit) aim(Math.min(strayed, 2) * AFTER);
  };
  stage.addEventListener("click", pressed, true);
  stage.addEventListener("contextmenu", pressed, true);
  stage.addEventListener("pointermove", (e) => {
    if (!el?.dataset.ring) return;
    const r = el.getBoundingClientRect();
    el.toggleAttribute("data-near", e.clientX > r.left - 40 && e.clientX < r.right + 40 && e.clientY > r.top - 40 && e.clientY < r.bottom + 40);
  }, { passive: true });
  return {
    get target() {
      return el;
    },
    // `now`: a new story, where nobody strayed. `known`: he has seen it, so the mark takes its time.
    set(next, element, now, known) {
      if (now) strayed = 0;
      if (next === key && element === el && !now) return;
      const same = next === key && el?.dataset.ring;
      off();
      [key, el] = [next, element];
      if (same && el) return breathe();
      aim(strayed ? Math.min(strayed, 2) * AFTER : known && now ? AFTER : 260);
    },
  };
};
