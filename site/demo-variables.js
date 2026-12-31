// The environment variables of the settings, opened from the menu of a project or a worktree: whom they are for and the list.
// A wider place's are grey, and one that is set here takes the place of it. One is added and edited in a window; nothing
// changes before its button.
"use strict";
Demo.variables = (M) => {
  const { S, A, did } = M;
  const say = Demo.say;
  const [forWhom, forAll, forOne] = Demo.words.variables_for;
  const [everywhere, ofProject, ofWorktree] = Demo.words.variables_places;
  const [addOne, editOne] = Demo.words.modal_own;
  const SECRET = /KEY|TOKEN|SECRET|PASS|PWD|CREDENTIAL|AUTH|COOKIE/i;
  S.values = {
    all: { EDITOR: "nvim", GITHUB_TOKEN: "made-up", LOG_LEVEL: "info" },
    "project:zookeepr": { API_URL: "http://localhost:8080", LOG_LEVEL: "debug", PORT: "3000" },
  };
  const label = (at) => {
    const [of, id] = at.split(/:(.*)/);
    const fill = (text, names) => text.replace(/\{(\w+)\}/g, (all, name) => names[name]);
    if (of === "project") return fill(ofProject, { name: id });
    return of === "all" ? everywhere : fill(ofWorktree, { project: S.wt[id].project, name: S.wt[id].name });
  };
  // From the nearest place to the widest.
  const chain = (at) => {
    const [of, id] = at.split(/:(.*)/);
    return of === "all" ? [at] : of === "project" ? [at, "all"] : [at, `project:${S.wt[id].project}`, "all"];
  };
  const rows = () => {
    const { at } = S.vars;
    const all = new Map();
    for (const place of chain(at)) for (const [name, value] of Object.entries(S.values[place] || {})) if (!all.has(name)) all.set(name, { name, value, from: place === at ? null : label(place).toLowerCase() });
    return [...all.values()].sort((a, b) => (a.name < b.name ? -1 : 1));
  };
  const own = () => (S.values[S.vars.at] ??= {});
  const choose = (name) => (S.vars.name = name);
  const start = (at) => {
    S.vars = { at, from: `${M.here().id}/${M.here().tab}`, text: "" };
    choose(rows()[0]?.name);
    if (M.small()) S.panel = false, S.side = null;
  };
  const edit = (name) => {
    const it = rows().find((r) => r.name === name);
    S.edit = { of: "variable", id: name, name: name || "", value: it?.value || "", far: it?.from || null, covered: SECRET.test(name || ""), wrong: null };
  };
  const remove = (name) => {
    const at = rows().findIndex((r) => r.name === name);
    delete own()[name];
    choose(rows()[Math.min(at, rows().length - 1)]?.name);
  };
  M.variables = start;
  // Another tab or worktree in front closes the page, as a tab does in the app.
  M.leaveVariables = () => {
    if (S.vars && (S.vars.from !== `${M.here().id}/${M.here().tab}` || !(S.vars.at.startsWith("worktree:") ? S.wt[S.vars.at.slice(9)] : true))) S.vars = null;
  };
  Object.assign(A, {
    unvars: did(() => (S.vars = null)),
    place: did((at) => {
      const places = ["all", ...Object.values(S.wt).filter((w) => w.env === S.env).flatMap((w, i, list) => [list.findIndex((x) => x.project === w.project) === i && `project:${w.project}`, `worktree:${w.id}`]).filter(Boolean)];
      S.menu = { ...at, kind: "small", name: forWhom, rows: places.map((id) => ({ id, label: label(id), does: () => start(id) })) };
    }),
    variable: did(choose),
    seekVariable: did((text) => (S.vars.text = text)),
    editVariable: did(edit),
    menuVariable: did((at, name) => {
      choose(name);
      const far = rows().find((r) => r.name === name).from;
      S.menu = { ...at, kind: "small", name, rows: [{ id: "edit", label: "Edit…", does: () => edit(name) }, ...(far ? [] : [{ id: "remove", label: "Remove", does: () => remove(name) }])] };
    }),
    valued: did((value) => (S.edit.value = value)),
    uncover: did(() => Object.assign(S.edit, { covered: false, opened: S.edit.value })),
    saveVariable: did(() => {
      const e = S.edit;
      if (e.far) return void Object.assign(e, { id: null, far: null, covered: false, opened: e.value });
      const name = e.name.trim();
      if (!/^[A-Za-z_]\w*$/.test(name)) return void (e.wrong = "Type a name.");
      if (name !== e.id && name in own()) return void (e.wrong = `${name} is here already.`);
      if (e.id) delete own()[e.id];
      own()[name] = e.value;
      S.vars.text = "";
      choose(name);
      S.edit = null;
    }),
  });

  // The window of one, over the page.
  M.variableEdit = () => {
    const { h, press, named } = Demo.draw;
    const e = S.edit;
    const { at } = S.vars;
    const title = e.id ? editOne : addOne;
    const go = e.far ? say("variables_own") : e.id ? say("modal_save") : say("variables_add");
    // A handler that returns false would keep the key from the field.
    const keys = (x) => {
      if (x.key !== "Enter" || x.shiftKey) return;
      x.preventDefault();
      x.stopPropagation();
      A.saveVariable();
    };
    const value = e.far || e.covered
      ? h("button.vi.vbig", { key: "covered", type: "button", "aria-label": say("variables_value"), onclick: e.far ? null : A.uncover, onfocus: e.far ? null : A.uncover }, SECRET.test(e.name) || e.covered ? say("variables_hidden") : e.value)
      : h("textarea.vi.vbig", { key: "value", "aria-label": say("variables_value"), [e.opened === undefined ? "data-value" : "data-focus"]: e.opened ?? e.value, spellcheck: "false", oninput: (x) => A.valued(x.target.value), onkeydown: keys });
    return h(".dialog.edit", { key: "edit", grow: "f", role: "dialog", "aria-label": title }, h("b", title),
      h(".vsmall", say("variables_name")),
      e.far ? h(".field", h("span.mut", e.name)) : h(`.field${e.wrong ? ".wrong" : ""}`, h("input", { key: "in", [e.opened === undefined ? "data-focus" : "data-value"]: e.name, "aria-label": say("variables_name"), maxlength: 60, oninput: (x) => A.named(x.target.value) })),
      e.wrong && h(".told-wrong", { key: "wrong" }, e.wrong),
      h(".info", say("variables_named", { place: label(at).replace(/^\w/, (c) => c.toLowerCase()) })),
      h(".vsmall", say("variables_value")), value,
      h(".vsmall", e.far ? say("variables_set_for", { whose: e.far }) : say("variables_kept")),
      h(".two", named("no", press("btn", say("modal_cancel"), A.dismiss, say("modal_cancel")), { "data-g": "cancel" }), named("save", press("btn.main", go, A.saveVariable, go), { "data-g": "edit-save" })));
  };

  return () => {
    const { h, icon, press, named } = Demo.draw;
    const { at, name, text } = S.vars;
    const all = rows();
    const found = all.filter((r) => `${r.name} ${SECRET.test(r.name) ? "" : r.value}`.toLowerCase().includes(text.trim().toLowerCase()));
    const shown = (r) => (SECRET.test(r.name) && r.value ? say("variables_hidden") : r.value);
    return h(".vars", { key: "vars", role: "region", "aria-label": say("variables_title") },
      h(".vh1", h("b", say("variables_title")), h("span.push", ""), named("close", press("x", "Close", A.unvars, icon("close")))),
      h(".vline", { key: "for" }, h("span", forWhom, h("span.vsmall", at === "all" ? forAll : forOne)), h("span.push", ""), named("at", press("btn.vat", `${say("variables_title")}: ${label(at)}`, (e) => A.place(Demo.under(e.currentTarget)), h("span.name", label(at)), icon("chevron-down")), { "aria-haspopup": "menu" })),
      h(".vline", { key: "bar" }, icon("search", "muted"), h("input.vq", { key: "q", placeholder: say("variables_find"), "aria-label": say("variables_find"), "data-value": text, oninput: (e) => A.seekVariable(e.target.value) }), h("span.mut", `${found.length} variable${found.length === 1 ? "" : "s"}`), named("add", press("btn", say("variables_add"), () => A.editVariable(null), say("variables_add")))),
      h(".list.vl", { key: `l-${at}`, role: "group", "aria-label": say("variables_title") }, found.map((r) => named(r.name, press(`vr${r.name === name ? ".sel" : ""}${r.from ? ".far" : ""}`, `${r.name}, ${shown(r)}${r.from ? `, ${r.from}` : ""}`, () => A.variable(r.name), h("span.vn", r.name), h("span.vv", shown(r)), r.from && h("span.vsmall", r.from)), { ondblclick: () => A.editVariable(r.name), onkeydown: (e) => void (e.key === "Enter" && (e.preventDefault(), e.stopPropagation(), A.editVariable(r.name))), oncontextmenu: (e) => void (e.preventDefault(), e.stopPropagation(), A.menuVariable(Demo.under(e.currentTarget), r.name)) }))));
  };
};
