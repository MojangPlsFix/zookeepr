// The environment variables of the settings, opened from the menu of a project or a worktree: whom they are for, the list,
// and the fields of the chosen one. A wider place's are grey, and one that is set here takes the place of it.
"use strict";
Demo.variables = (M) => {
  const { S, A, did } = M;
  const say = Demo.say;
  const [forWhom, forAll, forOne] = Demo.words.variables_for;
  const [everywhere, ofProject, ofWorktree] = Demo.words.variables_places;
  const [aName, aValue] = Demo.words.variables_fields;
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
  const choose = (name) => Object.assign(S.vars, { name, open: false });
  const start = (at) => {
    S.vars = { at, from: `${M.here().id}/${M.here().tab}`, text: "" };
    choose(rows()[0]?.name);
    if (M.small()) S.panel = false, S.side = null;
  };
  const free = () => {
    let n = 1;
    while (`NEW_${n}` in own()) n++;
    return `NEW_${n}`;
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
    setVariable: did((value) => (own()[S.vars.name] = value)),
    openVariable: did((open) => (S.vars.open = open)),
    nameVariable: did((name) => {
      name = name.trim();
      if (!/^[A-Za-z_]\w*$/.test(name) || name in own()) return;
      own()[name] = own()[S.vars.name];
      delete own()[S.vars.name];
      choose(name);
    }),
    addVariable: did(() => {
      const name = free();
      own()[name] = "";
      S.vars.text = "";
      choose(name);
    }),
    removeVariable: did(() => {
      const at = rows().findIndex((r) => r.name === S.vars.name);
      delete own()[S.vars.name];
      choose(rows()[Math.min(at, rows().length - 1)]?.name);
    }),
    ownVariable: did(() => (own()[S.vars.name] = rows().find((r) => r.name === S.vars.name).value)),
  });

  return () => {
    const { h, icon, press, named } = Demo.draw;
    const { at, name, text, open } = S.vars;
    const all = rows();
    const found = all.filter((r) => `${r.name} ${SECRET.test(r.name) ? "" : r.value}`.toLowerCase().includes(text.trim().toLowerCase()));
    const it = all.find((r) => r.name === name);
    const shown = (r) => (SECRET.test(r.name) && r.value ? say("variables_hidden") : r.value);
    const field = (key, label_, value, more) => h("label.vf", { key }, h("span.mut", label_), it.from ? h("span.vi.off", value) : h("input.vi", { key: `${key}-${at}-${name}`, "aria-label": label_, "data-value": value, spellcheck: "false", autocomplete: "off", ...more }));
    return h(".vars", { key: "vars", role: "region", "aria-label": say("variables_title") },
      h(".vh1", h("b", say("variables_title")), h("span.push", ""), named("close", press("x", "Close", A.unvars, icon("close")))),
      h(".vline", { key: "for" }, h("span", forWhom, h("span.vsmall", at === "all" ? forAll : forOne)), h("span.push", ""), named("at", press("btn.vat", `${say("variables_title")}: ${label(at)}`, (e) => A.place(Demo.under(e.currentTarget)), h("span.name", label(at)), icon("chevron-down")), { "aria-haspopup": "menu" })),
      h(".vline", { key: "bar" }, icon("search", "muted"), h("input.vq", { key: "q", placeholder: say("variables_find"), "aria-label": say("variables_find"), "data-value": text, oninput: (e) => A.seekVariable(e.target.value) }), h("span.mut", `${found.length} variable${found.length === 1 ? "" : "s"}`), named("add", press("btn", say("variables_add"), A.addVariable, say("variables_add")))),
      h(".list.vl", { key: `l-${at}`, role: "group", "aria-label": say("variables_title") }, found.map((r) => named(r.name, press(`vr${r.name === name ? ".sel" : ""}${r.from ? ".far" : ""}`, `${r.name}, ${shown(r)}${r.from ? `, ${r.from}` : ""}`, () => A.variable(r.name), h("span.vn", r.name), h("span.vv", shown(r)), r.from && h("span.vsmall", r.from))))),
      it && [field("name", aName, it.name, { onchange: (e) => A.nameVariable(e.target.value) }), field("value", aValue, open ? it.value : shown(it), { onfocus: (e) => ((e.target.value = it.value), A.openVariable(true)), onblur: () => A.openVariable(false), oninput: (e) => A.setVariable(e.target.value) })],
      h(".vline.vend", { key: "end" }, h("span.vsmall", it?.from ? say("variables_set_for", { whose: it.from }) : say("variables_kept")), h("span.push", ""), it && named("act", it.from ? press("btn", say("variables_own"), A.ownVariable, say("variables_own")) : press("btn", "Remove", A.removeVariable, "Remove"))));
  };
};
