// installed by zookeepr; managed by zookeepr: an update overwrites this file and `[resume] harness_hooks = false`
// in zookeepr's config.toml removes it. Add your own extensions beside it instead of editing it.
// ZOOKEEPR_INTEGRATION=@HARNESS@
// ZOOKEEPR_INTEGRATION_VERSION=@VERSION@
// @ts-nocheck
//
// Tells zookeepr which session runs in the terminal tab, so the tab brings it back after a restart of zookeepr or
// of the machine. Runs only inside a zookeepr terminal, and only for the agent the user started there (omp: not a
// nested omp started from another omp's shell; Pi: the interactive TUI only).

import { execFile } from "node:child_process";
import path from "node:path";

const HARNESS = "@HARNESS@";
const env = process.env;

function enabled() {
  return !!env.ZOOKEEPR_TERMINAL_ID && !!env.ZOOKEEPR_SOCKET && !!env.ZOOKEEPR_BIN_DIR && !(HARNESS === "omp" && env.OMPCODE === "1");
}

function isRoot(ctx) {
  return HARNESS === "pi" ? ctx?.mode === "tui" : ctx?.hasUI === true;
}

function report(ctx, source) {
  if (!isRoot(ctx)) return;
  let file;
  let id;
  try {
    file = ctx?.sessionManager?.getSessionFile?.();
  } catch {}
  try {
    id = ctx?.sessionManager?.getSessionId?.();
  } catch {}
  const args = ["agent", "report-session", HARNESS];
  if (typeof file === "string" && (path.posix.isAbsolute(file) || path.win32.isAbsolute(file))) args.push("--path", file);
  if (typeof id === "string" && id.length > 0) args.push("--id", id);
  if (args.length === 3) return;
  if (source) args.push("--source", String(source));
  const exe = path.join(env.ZOOKEEPR_BIN_DIR, process.platform === "win32" ? "zookeepr.exe" : "zookeepr");
  // Pi's title writes over the command line it was started with, so it tells that itself: zookeepr reads the options from it
  // that a restart must repeat, and drops the rest. In a variable, which no other user can read. A very long one is left out.
  const argv = JSON.stringify(process.argv.slice(2));
  const told = argv.length < 16000 ? { ZOOKEEPR_AGENT_ARGV: argv } : {};
  try {
    execFile(exe, args, { timeout: 2000, windowsHide: true, env: { ...env, ...told } }, () => {});
  } catch {}
}

export default function (pi) {
  if (!enabled()) return;
  pi.on("session_start", (event, ctx) => report(ctx, event?.reason ?? "startup"));
  if (HARNESS === "omp") pi.on("session_switch", (event, ctx) => report(ctx, event?.reason ?? "resume"));
  pi.on("agent_start", (_event, ctx) => report(ctx, undefined));
}
