// The hands on the window: a right click or a long press opens the menu of what is there, a tab is dragged, and the keys do
// what they do in the app.
"use strict";
Demo.hands = (frame, get) => {
  const S = () => get().S;
  const A = () => get().A;
  const spot = (x, y) => {
    const f = frame.getBoundingClientRect();
    return { x: x - f.left, y: y - f.top };
  };
  const open = (el, at) => {
    const of = el.closest("[data-menu]")?.dataset.menu;
    if (!of || !S().open) return false;
    const cut = of.indexOf(":");
    A().menu(of.slice(0, cut), of.slice(cut + 1), at);
    return true;
  };

  // ---------- the right button, and a finger that stays ----------
  let byKey = 0;
  let hold = 0;
  let held = false;
  frame.addEventListener("contextmenu", (e) => {
    if (e.target.closest("input, textarea")) return;
    if (Date.now() - byKey < 600 || held) return e.preventDefault();
    if (e.target.closest(".menu") || open(e.target, spot(e.clientX, e.clientY))) e.preventDefault();
  });
  frame.addEventListener("touchstart", (e) => {
    clearTimeout(hold);
    held = false;
    const { target } = e;
    const { clientX, clientY } = e.touches[0];
    if (e.touches.length === 1 && target.closest("[data-menu]")) hold = setTimeout(() => (held = open(target, spot(clientX, clientY))), 500);
  }, { passive: true });
  frame.addEventListener("touchmove", () => clearTimeout(hold), { passive: true });
  frame.addEventListener("touchend", (e) => {
    clearTimeout(hold);
    if (!held) return;
    e.preventDefault(); // no click after it
    e.stopImmediatePropagation();
    setTimeout(() => (held = false), 400);
  });
  frame.addEventListener("pointerover", (e) => {
    const row = e.pointerType === "mouse" && e.target.closest("button.mi");
    if (row && row !== document.activeElement) row.focus({ preventScroll: true });
  });

  // ---------- a tab in the hand ----------
  let drag = null;
  frame.addEventListener("pointerdown", (e) => {
    const tab = e.pointerType !== "touch" && e.button === 0 && e.target.closest(".tb")?.closest("[data-tab]");
    drag = tab ? { id: tab.dataset.tab, x: e.clientX, moves: false } : null;
  });
  document.addEventListener("pointermove", (e) => {
    if (!drag || (!drag.moves && Math.abs(e.clientX - drag.x) < 6)) return;
    if (!e.buttons) return void (drag = null);
    drag.moves = true;
    frame.classList.add("dragging");
    const over = [...frame.querySelectorAll("[data-tab]")].find((t) => {
      const r = t.getBoundingClientRect();
      return e.clientX >= r.left && e.clientX < r.right;
    });
    if (!over || over.dataset.tab === drag.id) return;
    // Only once the pointer is where the tab will be, so that a wide and a narrow one do not change places for ever.
    const mine = frame.querySelector(`[data-tab="${CSS.escape(drag.id)}"]`).getBoundingClientRect();
    const r = over.getBoundingClientRect();
    if (mine.left < r.left ? e.clientX > r.right - mine.width : e.clientX < r.left + mine.width) A().order(drag.id, over.dataset.tab);
  });
  document.addEventListener("pointerup", () => {
    frame.classList.remove("dragging");
    if (drag?.moves) {
      // The press that ends it is no click.
      const stop = (e) => (e.stopPropagation(), e.preventDefault());
      frame.addEventListener("click", stop, { capture: true, once: true });
      setTimeout(() => frame.removeEventListener("click", stop, true), 0);
    }
    drag = null;
  });
  // The side buttons of the mouse go back and forward, as in the app.
  frame.addEventListener("mousedown", (e) => (e.button === 3 || e.button === 4) && e.preventDefault());
  frame.addEventListener("mouseup", (e) => {
    if (e.button !== 3 && e.button !== 4) return;
    e.preventDefault();
    A().walk(e.button === 3 ? -1 : 1);
  });

  // ---------- keys ----------
  const inMenu = (e, menu) => {
    const all = [...menu.querySelectorAll("button")];
    const at = all.indexOf(document.activeElement);
    const letter = e.key.length === 1 && e.key !== " " && [...all.slice(at + 1), ...all.slice(0, at + 1)].find((b) => b.ariaLabel.toLowerCase().startsWith(e.key.toLowerCase()));
    const to = { ArrowDown: all[(at + 1) % all.length], ArrowUp: all.at(at - 1), Home: all[0], End: all.at(-1) }[e.key] || letter;
    if (e.key === "Tab") A().dismiss();
    else if (to) to.focus();
    else if (e.key === "Enter" || e.key === " ") return;
    e.preventDefault();
  };
  frame.addEventListener("keydown", (e) => {
    const [s, a, M] = [S(), A(), get()];
    const wt = M.here();
    const t = s.tabs[wt.tab];
    const inPage = s.open && !s.vars && !s.menu && !s.edit && wt.tab === "page";
    if (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) {
      const el = e.target.closest("[data-menu]") || e.target.parentNode?.querySelector?.("[data-menu]:has(:focus)");
      if (!el) return;
      byKey = Date.now();
      e.preventDefault();
      return void open(el, Demo.under(el));
    }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f" && inPage) return e.preventDefault(), a.find();
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    if (e.key === "Escape") {
      if (s.menu || s.pop || s.edit) a.dismiss();
      else if (s.vars) a.unvars();
      else if (s.writing) a.unwrite();
      else if (s.find) a.unfind();
      else return;
      return e.preventDefault();
    }
    const menu = frame.querySelector(".menu:not([inert])");
    if (menu && s.menu) return inMenu(e, menu);
    if (e.target.closest("input")) {
      const down = { Enter: e.shiftKey ? -1 : 1, ArrowDown: 1, ArrowUp: -1 }[e.key];
      if (!down) return;
      if (e.target.closest(".vars")) e.key === "Enter" && (e.target.blur(), (frame.querySelector(".vr.sel") || frame).focus());
      else if (e.target.closest(".find")) a.findNext(down);
      else if (e.key !== "Enter") return;
      else if (s.edit) a.saveEdit();
      else if (s.menu?.kind === "palette") M.choices(s.menu)[0] && a.pick(M.choices(s.menu)[0]);
      else frame.querySelector(".list .rw .row")?.click();
      return e.preventDefault();
    }
    if (e.target.closest("textarea")) return;
    if (s.open && !s.vars && !s.menu && !s.edit && t?.ask?.options[e.key - 1]) return e.preventDefault(), a.answer(t, e.key - 1);
    if (e.key.toLowerCase() === "f" && inPage && wt.page.kind === "changes") {
      const path = e.target.closest(".fd")?.querySelector(".file").dataset.path || wt.page.path || wt.files[0]?.path;
      return path && (e.preventDefault(), a.shut(path));
    }
    const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key];
    const list = e.target.closest("button")?.closest(".rail, .panel, .strip, .code, .list, .dialog, .ask");
    if (!step || !list) return;
    const all = Demo.stops(list);
    const at = all.indexOf(e.target.closest("button"));
    if (at < 0) return;
    e.preventDefault();
    const to = all[(at + step + all.length) % all.length];
    list._at = to;
    for (const b of all) if (!b.closest(".dialog, .ask")) b.tabIndex = b === to ? 0 : -1;
    to.focus();
  });
};
