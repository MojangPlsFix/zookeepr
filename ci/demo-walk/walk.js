// Walks through the website's demo without a browser (`just demo-walk`; `node ci/demo-walk/walk.js [site folder]`):
//   - every point is followed to its end by pressing what its mark is on, alone and one after the other, wide and on a phone;
//   - everything that can be pressed, opened with the right button or typed in is, each once, from a fresh page.
// It fails on an exception, on a story that does not end, on a text that is a value ("undefined"), on a window with a field that
// does not have the keyboard, and when a menu or window was never seen.
"use strict";
const path = require("node:path");
const { open } = require("./dom.js");

const site = process.argv[2] || path.join(__dirname, "../../site");
const WIDE = () => false;
const PHONE = (query) => /max-width|hover: none/.test(query);
// What has to come up on the way: the names of menus and windows.
const SEEN = [
  "New tab", "Send comments to", "tab", "page", "worktree", "project", "changes", "file", "Edit project", "Edit worktree", "Edit tab",
  "Add variable", "Edit variable", "New worktree", "Move tab to worktree", "Remove a worktree?", "Close a running program?",
];

const failed = [];
// What an `async` handler throws.
process.on("unhandledRejection", (err) => {
  console.error(`demo-walk: ${err.stack}`);
  process.exit(1);
});
const attempt = (way, does) => {
  try {
    return does();
  } catch (err) {
    const at = err.stack?.split("\n").find((line) => /site[\\/]demo[\w-]*\.js|site[\\/]main\.js/.test(line));
    failed.push(`${way}: ${err.message}${at ? ` (${at.trim().replace(/^at /, "").replace(site, "site")})` : ""}`);
  }
};

const tabsOf = (page) => page.document.querySelectorAll(".points [role=tab]");
const start = (has) => {
  const page = open(site, has);
  page.clock.go(3000);
  return page;
};

// ---------- the stories ----------
const follow = (page, p) => {
  const { document, clock } = page;
  const tab = tabsOf(page)[p];
  let last = "";
  for (let n = 0; n < 60; n++) {
    if (tab.classList.contains("done")) return;
    clock.go(500);
    const cue = document.querySelector("#stage-cue").textContent;
    const mark = document.querySelector(".frame [data-ring]");
    last = `${cue} [${mark ? mark.dataset.g : "no mark"}]`;
    if (!mark) clock.go(3000);
    else if (/^(\d of \d)?(Right-click|Hold)/.test(cue)) mark.dispatchEvent(document.event("contextmenu"));
    else document.press(mark);
  }
  throw new Error(`the story does not end; it stands at: ${last}`);
};
const stories = (has, name) => {
  const count = tabsOf(start(has)).length;
  if (count < 7) throw new Error(`only ${count} points`);
  for (let p = 0; p < count; p++)
    attempt(`${name}, point ${p + 1} alone`, () => {
      const page = start(has);
      page.document.press(tabsOf(page)[p]);
      follow(page, p);
    });
  attempt(`${name}, one point after the other`, () => {
    const page = start(has);
    for (let p = 0; p < count; p++) {
      follow(page, p);
      const next = page.document.querySelector("#next");
      if (next.hidden) throw new Error(`no way on from point ${p + 1}`);
      page.document.press(next);
    }
    page.clock.go(20000);
  });
};

// ---------- everything there is ----------
const seen = new Set();
const names = new Set();
const AREAS = ".menu, .dialog, .palette, .pop, .toast, .vars, .side, .code, .term, .strip, .panel, .rail, .notice, .desk, .stage";
const plain = (text) => text.replace(/\d+/g, "#");
// What can be done on `page` now: its name, which finds it again after the same way, and what it does.
const deeds = ({ document }) => {
  const all = new Map();
  const put = (el, how, does) => {
    if (el.closest("[inert], [hidden]") || el.disabled) return;
    const area = el.closest(AREAS);
    // One icon or colour of the grid is as good as another.
    if (el.matches(".cell, .ink") && [...all.keys()].some((key) => key.includes(` ${el.classList.contains("ink") ? "colour" : "icon"} in `))) return;
    const kind = how === "right-click" ? `${el.dataset.menu.split(":")[0]} ` : "";
    const what = (el.matches(".cell") && "icon") || (el.matches(".ink") && "colour") || kind + (el.querySelector("[aria-label]")?.getAttribute("aria-label") || "") || el.getAttribute("aria-label") || el.dataset.g || el.textContent || el.getAttribute("class");
    const key = plain(`${how} ${what} in ${area?.getAttribute("aria-label") || area?.getAttribute("class") || "the page"}`);
    if (!all.has(key)) all.set(key, () => does(el));
  };
  for (const el of document.querySelectorAll("button, .beside, .scrim, [data-menu], input, textarea")) {
    if (el.matches("button, .beside, .scrim")) put(el, "press", (x) => document.press(x));
    if (el.hasAttribute("data-menu")) put(el, "right-click", (x) => x.dispatchEvent(document.event("contextmenu")));
    if (el.ondblclick) put(el, "double-click", (x) => (document.press(x), x.dispatchEvent(document.event("dblclick"))));
    if (el.tag !== "input" && el.tag !== "textarea") continue;
    put(el, "type in", (x) => {
      for (const text of ["a b", "", "NEW"]) {
        x.focus();
        x.value = text;
        x.dispatchEvent(document.event("input"));
        x.dispatchEvent(document.event("keydown", { key: "Enter" }));
        if (!x.isConnected || x.closest("[inert]")) return;
      }
    });
  }
  return all;
};
const look = ({ document }, before) => {
  const frame = document.querySelector(".frame");
  for (const el of frame.querySelectorAll("span, b, p, button, input, div")) {
    const own = el.childNodes.filter((x) => x.data !== undefined).map((x) => x.data);
    for (const text of [...own, el.getAttribute("aria-label") || ""]) if (/^(undefined|null|true|false|NaN)$|\bundefined\b|\[object /.test(text)) throw new Error(`it says "${text}"`);
  }
  const over = frame.querySelector(".menu:not([inert]), .dialog:not([inert]), .palette:not([inert])");
  const name = over?.getAttribute("aria-label");
  if (name) names.add(name);
  if (over && name !== before && over.querySelector("input, textarea") && !over.querySelector(":is(input, textarea):focus")) throw new Error(`${name} has a field, and the keyboard is elsewhere`);
  return name;
};
const everything = (has) => {
  const go = (way) => {
    const page = start(has);
    let name;
    for (const key of way) {
      const deed = deeds(page).get(key);
      if (!deed) return null; // what it was on came by the clock, and is not there this time
      deed();
      page.clock.go(400);
      name = look(page, name);
    }
    return page;
  };
  const ways = [[]];
  for (let at = 0; at < ways.length; at++) {
    const way = ways[at];
    const page = attempt(way.join(" › ") || "the start", () => go(way));
    if (!page || way.length > 7) continue;
    for (const key of deeds(page).keys()) {
      if (seen.has(key)) continue;
      seen.add(key);
      ways.push([...way, key]);
    }
  }
};

const began = Date.now();
attempt("wide", () => stories(WIDE, "wide"));
attempt("phone", () => stories(PHONE, "phone"));
everything(WIDE);
for (const name of SEEN) if (!names.has(name)) failed.push(`"${name}" never opened; there were ${[...names].join(", ")}`);
for (const line of failed.slice(0, 20)) console.error(`demo-walk: ${line}`);
if (failed.length) {
  console.error(`demo-walk: ${failed.length} failed`);
  process.exit(1);
}
console.log(`demo-walk: ok (7 points, ${seen.size} deeds, ${names.size} menus and windows, ${((Date.now() - began) / 1000).toFixed(1)} s)`);
