// installed by zookeepr; managed by zookeepr: an update overwrites this file and `[resume] harness_hooks = false`
// in zookeepr's config.toml removes it. Add your own plugins beside its folder instead of editing it.
// ZOOKEEPR_INTEGRATION=@HARNESS@
// ZOOKEEPR_INTEGRATION_VERSION=@VERSION@
//
// Tells zookeepr which session the terminal shows, so the tab brings it back after a restart of zookeepr or of the
// machine. Runs only inside a zookeepr terminal, in the process of its interface. OpenCode 1 calls `tui` and OpenCode 2
// `setup`: one plain object for both, as in herdr's src/integration/assets/opencode/herdr-tui-session.js. OpenCode 2
// tells its status itself (OSC 7501); for OpenCode 1 this file does.

import { execFile } from "node:child_process";
import path from "node:path";

const HARNESS = "@HARNESS@";
const POLL_MS = 200;
const env = process.env;
const enabled = !!env.ZOOKEEPR_TERMINAL_ID && !!env.ZOOKEEPR_SOCKET && !!env.ZOOKEEPR_BIN_DIR;

function report(id) {
  const exe = path.join(env.ZOOKEEPR_BIN_DIR, process.platform === "win32" ? "zookeepr.exe" : "zookeepr");
  try {
    execFile(exe, ["agent", "report-session", HARNESS, "--id", id], { timeout: 2000, windowsHide: true }, () => {});
  } catch {}
}

// Calls `look` until the returned function is called. It tells the root session on the screen (no `id` on the start
// page) and whether that works: it is reported when it comes on the screen and whenever a turn begins.
function watch(look) {
  let last = {};
  const timer = setInterval(() => {
    const now = look();
    if (now.id && (now.id !== last.id || (now.working && !last.working))) report(now.id);
    last = now;
  }, POLL_MS);
  timer.unref?.();
  return () => clearInterval(timer);
}

// The topmost known ancestor of session `id`: a subagent's session is its child.
function rootOf(id, get) {
  const seen = new Set();
  while (!seen.has(id)) {
    seen.add(id);
    id = get(id)?.parentID ?? id;
  }
  return id;
}

function setup(context) {
  if (!enabled) return;
  const sessions = context.data.session;
  return watch(() => {
    const route = context.ui.router.current();
    if (route.type !== "session") return {};
    const id = rootOf(route.sessionID, (one) => sessions.get(one));
    return { id, working: sessions.status(id) === "running" };
  });
}

async function tui(api) {
  if (!enabled) return;
  const sessions = api.state.session;
  // The status is that of every session shown here, as version 2 tells it: one goes on when the user looks at another.
  const shown = new Set();
  const children = new Map();
  const subscriptions = ["session.created", "session.updated"].map((type) =>
    api.event.on(type, (event) => {
      const info = event.properties?.info;
      if (info?.parentID) children.set(info.id, info);
    }),
  );
  const get = (id) => sessions.get(id) ?? children.get(id);
  let sent;
  const send = (status) => {
    if (status === sent) return;
    sent = status;
    api.renderer.writeOut(`\x1b]7501;state=${status}:app=${HARNESS}\x1b\\`);
  };
  const stop = watch(() => {
    const route = api.route.current;
    const id = route.name === "session" ? rootOf(route.params.sessionID, get) : undefined;
    if (id) shown.add(id);
    const busy = [...shown, ...children.keys()].filter(
      (one) => shown.has(rootOf(one, get)) && (sessions.status(one)?.type ?? "idle") !== "idle",
    );
    if (busy.some((one) => sessions.permission(one).length > 0)) send("blocked:kind=permission");
    else if (busy.some((one) => sessions.question(one).length > 0)) send("blocked:kind=question");
    else send(busy.length > 0 ? "working" : "idle");
    return { id, working: busy.some((one) => rootOf(one, get) === id) };
  });
  api.lifecycle.onDispose(() => {
    stop();
    for (const unsubscribe of subscriptions) unsubscribe();
    if (sent) api.renderer.writeOut("\x1b]7501;state=clear\x1b\\");
  });
}

export default { id: "zookeepr.session", setup, tui };
