// What lies over the window: the small menus, the steps of the palette, the Edit window, the questions, the limits, a
// notification, and the desktop behind a closed window.
"use strict";
Demo.over = (M) => {
  const { S, A, W } = M;
  const { ENVS, LIMITS } = W;
  const { h, icon, press, named, status, kindIcon, own } = Demo.draw;
  const say = Demo.say;
  const SWATCHES = ["clay", "sand", "olive", "sage", "teal", "slate", "iris", "rose"];

  // Beside a menu a press closes it, and does nothing else.
  const menu = (name, rows) => [
    h(".beside", { key: "beside", "data-g": "dismiss", onclick: A.dismiss, oncontextmenu: (e) => (e.preventDefault(), A.dismiss()) }, ""),
    h(".menu", { key: "menu", role: "menu", "aria-label": name }, rows),
  ];
  const item = (row, g) =>
    named(row.id, row.does ? press(`mi${row.first ? ".first" : ""}`, row.label, () => A.pick(row), row.icon && icon(row.icon, `harness ${row.color || ""}`), h("span.name", row.label), row.keys && h("span.end", row.keys), row.end && h("span.end", row.end), row.on && h("span.end", icon("check"))) : h(".mi.off", icon(row.icon, "harness"), h("span.name", row.label), h("span.end", row.end)), { "data-g": g || `mi-${row.id}`, role: row.on === undefined ? "menuitem" : "menuitemradio", "aria-checked": row.on === undefined ? null : String(row.on), tabindex: row.does ? -1 : null });

  const scrim = (box) => [h(".scrim", { key: "scrim", "data-g": "dismiss", onclick: A.dismiss }, ""), box];
  const buttons = (all) => h(".two", named("no", press("btn", say("modal_cancel"), A.dismiss, say("modal_cancel")), { "data-g": "cancel" }), all);

  const send = () => {
    const all = M.terminals(M.here()).filter((x) => x.kind !== "shell");
    const row = (x, end, does) => item({ id: `${x.id}${end}`, icon: x.kind, label: M.title(x), end, does }, does && "to");
    const rows = all.flatMap((x) => (x.status === "blocked" ? [] : x.status === "working" ? [row(x, "Working · when it is done", () => A.sendTo(x)), row(x, "Working · now", () => A.sendTo(x, true))] : [row(x, "Now", () => A.sendTo(x, true))]));
    const asks = all.filter((x) => x.status === "blocked").map((x) => row(x, "Waits for you"));
    return menu("Send comments to", all.length ? [rows, asks] : h(".mi.off", { key: "none" }, "No agent runs in this worktree."));
  };

  const CHORDS = ["Ctrl+Shift+1", "Ctrl+Shift+2", "Ctrl+Shift+3", "Ctrl+Shift+4", "Ctrl+Shift+5"];
  const palette = (m) => {
    const rows = M.choices(m);
    let head = null;
    return scrim(h(".palette", { key: "palette", grow: "f", role: "dialog", "aria-label": m.step === "new" ? "New worktree" : say("palette_tab_to_worktree") },
      h(".ask-line", h("span.mut", m.step === "new" ? say("palette_new_worktree_path") : `${say("palette_tab_to_worktree")} ›`), h("input", { key: "in", "data-focus": "", "aria-label": m.step === "new" ? "Name of the branch" : "Worktree", oninput: (e) => A.query(e.target.value) })),
      h(".found", rows.map((r, i) => {
        const top = r.head && r.head !== head && h(".sh", { key: r.head }, (head = r.head));
        return [top, named(r.id, press(`pi${i ? "" : ".mark"}${r.path ? ".tall" : ""}`, r.label, () => A.pick(r), icon(r.icon || "folder", r.color || "muted"), h("span.what", h(`span.name${r.mono ? ".mono" : ""}`, r.label), r.path && h("span.path", r.path)), r.sub && h("span.mut", r.sub), r.end && h("span.end", r.end)))];
      }), !rows.length && h(".none", { key: "none" }, m.step === "new" ? "Type a name." : "No match"))));
  };

  // One window to edit a project, a worktree or a tab. The first icon of the last two is how they look by themselves.
  const edit = () => {
    const e = S.edit;
    if (e.of === "variable") return scrim(M.variableEdit());
    const tab = e.of === "tab" && S.tabs[e.id];
    const self = tab ? kindIcon(tab.kind) : e.of === "worktree" ? "none" : null;
    const shown = e.icon || (e.of === "worktree" ? null : self || "folder");
    const cell = (name, on, does, title) => named(`ic-${title || name}`, press(`cell${on ? ".on" : ""}`, title || name, does, icon(name)), { "aria-pressed": String(on), title: title || name, "data-g": `ic-${title || name}` });
    const icons = Demo.glyphs.filter((name) => !self || name !== "folder");
    const where = tab ? `~/src/${M.folder(S.wt[tab.home] || S.wt[tab.wt])}` : e.of === "project" ? `~/src/${e.id}` : S.wt[e.id].branch;
    return scrim(h(".dialog.edit", { key: "edit", grow: "f", role: "dialog", "aria-label": say(`modal_edit_${e.of}`) }, h("b", say(`modal_edit_${e.of}`)),
      h(`.field${e.wrong ? ".wrong" : ""}`, shown && icon(shown, e.color || "muted"), h("input", { key: "in", "data-focus": e.name, "aria-label": "Name", maxlength: 60, oninput: (x) => A.named(x.target.value) })),
      e.wrong && h(".told-wrong", { key: "wrong" }, "Type a name."),
      h(`.info${shown ? ".in-" : ""}`, e.of === "worktree" && icon("branch"), h("span", where)),
      h(".label", say("modal_icon_label")),
      h(".cells", { key: "cells" }, self && cell(self, !e.icon, () => A.style({ icon: null }), tab ? "Default" : "None"), icons.map((name) => cell(name, e.icon === name || (!self && !e.icon && name === "folder"), () => A.style({ icon: name }))), h("span.cell.wide.off", say("modal_custom_icon"))),
      h(".label", say("modal_colour_label")),
      h(".inks", { key: "inks" }, named("co-none", press(`ink${e.color ? "" : ".on"}`, "No colour", () => A.style({ color: null }), icon("none")), { "aria-pressed": String(!e.color) }), SWATCHES.map((c) => named(`co-${c}`, press(`ink.${c}${e.color === c ? ".on" : ""}`, c, () => A.style({ color: c }), h("i", "")), { "aria-pressed": String(e.color === c), title: c, "data-g": `co-${c}` })), h("span.ink.wide.off", say("modal_custom_colour"))),
      buttons(named("save", press("btn.main", say("modal_save"), A.saveEdit, say("modal_save")), { "data-g": "edit-save" }))));
  };

  const over = () => {
    const m = S.menu;
    if (S.edit) return edit();
    if (m?.kind === "confirm") return scrim(h(".dialog", { key: "confirm", grow: "f", role: "alertdialog", "aria-label": m.title }, h("b", m.title), h("p", m.body), buttons(m.does.map(([label, does, red]) => named(label, press(`btn${red ? ".red" : ""}`, label, () => A.confirm(does), label))))));
    if (m?.kind === "small") return menu(m.name, m.rows.map((r) => item(r)));
    if (m?.kind === "new") {
      const first = S.kind || "shell";
      return menu("New tab", Object.entries(M.NAMES).map(([kind, name], i) => item({ id: kind, label: name, icon: kindIcon(kind), keys: CHORDS[i], does: () => A.newTab(kind), first: kind === first }, `new-${kind}`)).concat(W.PROGRAMS.map((p) => item({ id: `own-${p.name}`, label: p.name, icon: p.icon, color: p.color, does: () => A.newProgram(p) }))));
    }
    if (m?.kind === "send") return send();
    if (m?.kind === "palette") return palette(m);
    if (!S.pop) return [];
    const [name, account, windows] = LIMITS[S.pop];
    return [h(`.pop.${S.pop}`, { key: S.pop, grow: "f", role: "group", "aria-label": `${name}: ${windows.map(([l, u, r]) => `${l} ${u}%, ${r}`).join("; ")}` }, h(".ph", icon(S.pop), h("b", name), h("span.push.mut", "3m ago")), h(".acc", account),
      windows.map(([l, used, reset]) => h(".win", h("span", l), h("b", `${used}%`), h("span.mut", reset), h("i", { style: `--u:${used / 100}` }, ""))))];
  };

  const desk = () => {
    const n = (s) => M.agents().filter((t) => t.status === s).length;
    const [one, many, working, resuming, done] = Demo.words.tray_counts;
    const told = [["blocked", n("blocked") === 1 ? one : many], ["working", working], ["resuming", resuming], ["done", done]].filter(([s]) => n(s)).map(([s, words]) => words.replace("{n}", n(s))).join(" · ");
    return [h("p.told", "Your agents are still running."), h("p.mut", told), h(".taskbar", named("tray", press("tray", "The zookeepr icon beside the clock: open the window", A.openWindow, h("img", { src: "assets/zookeepr-tray.svg", alt: "" }), n("blocked") > 0 && h("span.dot", "")), { "data-g": "tray" }), h("span", "14:32"))];
  };
  // zookeepr's own notification: the sign, who it is, what it says, and where.
  const toast = () => {
    const told = S.toast;
    const t = told && S.tabs[told.tab];
    if (!t || S.edit || S.menu?.kind === "confirm" || S.menu?.kind === "palette") return;
    return [h(".toast", { key: told.id, grow: "t", "data-g": `toast-${t.id}` },
      press("tm", `Notification: ${told.title}. ${told.body}`, () => A.reveal(t.id), status(told.status), own(t, kindIcon(t.kind), "pico"), h("b", told.title), h("span.t", "now"), told.body && h("span.said", told.body), h("span.by", told.by)),
      press("x", "Close the notification", A.untoast, icon("close")))];
  };
  return { over, desk, toast };
};
