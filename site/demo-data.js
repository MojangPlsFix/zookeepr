// The world of the window: invented projects, their files, what changed in them, and what their agents say. A diff
// is a whole file, each line with its sign.
"use strict";
window.Demo = {};
Demo.world = () => {
  // The user's own programs, below the others behind +.
  const PROGRAMS = [{ name: "Dev server", icon: "rocket", color: "sage", lines: ["$ npm run dev", "", "  VITE ready in 212 ms", "  Local: http://localhost:5173/"] }];
  const lines = (text) => text.replace(/^\n|\n$/g, "").split("\n");
  const CLIENT = `
 import { sleep } from './time';
 
+const MAX_RETRIES = 2;
+
-export async function getJson(path) {
+export async function getJson(path, attempt = 0) {
   const response = await fetch(path);
+  if (response.status >= 500 && attempt < MAX_RETRIES) {
+    return getJson(path, attempt + 1);
+  }
   return response.json();
 }`;
  const PROMO = `
+// Codes a customer can enter.
+export const promos = {
+  WINTER: 0.1,
+  FRIENDS: 0.2,
+};`;
  const SUMMARY = `
 // The box at the end of the cart.
 import { useCart } from './useCart';
 
 export function CartSummary() {
-  const { items, label } = useCart();
+  const { items, label, discount } = useCart();
 
   return (
     <section className="summary">
       <h2>Summary</h2>
+      {discount && <p>Discount: {discount}</p>}
       <p>Total: {label}</p>
     </section>
   );
 }`;
  const INDEX = `
 <!doctype html>
 <title>zookeepr</title>
 <link rel="stylesheet" href="style.css">
 <main>
   <h1>zookeepr</h1>
   <p>A multiplexer for agents.</p>
+  <pre class="install">curl … | bash</pre>
+  <a href="https://github.com/MojangPlsFix/zookeepr">GitHub</a>
 </main>`;
  const STYLE = `
 body {
   margin: 0;
-  background: #111;
+  background: #000;
+  color: #d0d0d0;
 }
+.install { border: 1px solid #3a3a3a; }`;
  const EXPORT = `
+use crate::invoices::Invoice;
+
+/// One line per invoice, amounts in cents.
+pub fn csv(invoices: &[Invoice]) -> String {
+    let mut out = String::from("number,customer,cents\\n");
+    for i in invoices {
+        out.push_str(&format!("{},{},{}\\n", i.number, i.customer, i.cents));
+    }
+    out
+}`;
  const LIST = `
 pub fn routes() -> Router {
     Router::new()
         .get("/invoices", list)
+        .get("/invoices.csv", export_csv)
 }`;
  const THEME = `
 :root {
   --page: #fff;
   --text: #111;
 }
+@media (prefers-color-scheme: dark) {
+  :root {
+    --page: #000;
+    --text: #d0d0d0;
+  }
+}`;
  const REDIRECT = `
 pub fn after_login(target: &str) -> Redirect {
-    Redirect::to(target)
+    // Only to a page of our own.
+    let path = if target.starts_with('/') { target } else { "/" };
+    Redirect::to(path)
 }`;

  // path, staged?, diff
  const CHANGES = {
    landing: [["site/index.html", 0, INDEX], ["site/style.css", 0, STYLE]],
    promo: [["src/cart/promo.ts", 1, PROMO], ["src/api/client.ts", 0, CLIENT], ["src/cart/CartSummary.tsx", 0, SUMMARY]],
    invoice: [["src/invoices/export.rs", 1, EXPORT], ["src/invoices/list.rs", 0, LIST]],
    dark: [["src/theme.css", 0, THEME]],
  };
  const before = (diff) => lines(diff).filter((l) => l[0] !== "+").map((l) => l.slice(1)).join("\n");
  const FILES = {
    zookeepr: {
      "site/index.html": before(INDEX),
      "site/style.css": before(STYLE),
      "src/auth/redirect.rs": before(REDIRECT),
      "src/main.rs": "mod auth;\n\nfn main() {\n    println!(\"hello\");\n}",
      "Cargo.toml": "[package]\nname = \"zookeepr\"\nedition = \"2024\"",
      "README.md": "# zookeepr\n\nA terminal multiplexer for coding agents.",
    },
    storefront: {
      "src/api/client.ts": before(CLIENT),
      "src/api/time.ts": "export const sleep = (ms) => new Promise((done) => setTimeout(done, ms));",
      "src/cart/CartSummary.tsx": before(SUMMARY),
      "src/cart/useCart.ts": "import { getJson } from '../api/client';\n\nexport async function useCart() {\n  return getJson('/api/cart');\n}",
      "package.json": "{\n  \"name\": \"storefront\",\n  \"scripts\": { \"dev\": \"vite\" }\n}",
      "README.md": "# storefront\n\nThe shop.",
    },
    ledgerline: {
      "src/invoices/list.rs": before(LIST),
      "src/tax.rs": "/// Rounded per invoice, as the tax office does it.\npub fn vat(net: i64, rate: i64) -> i64 {\n    (net * rate + 50) / 100\n}",
      "Cargo.toml": "[package]\nname = \"ledgerline\"",
      "README.md": "# ledgerline\n\nInvoices without a spreadsheet.",
    },
    "status-page": {
      "src/theme.css": before(THEME),
      "index.html": "<!doctype html>\n<title>Status</title>\n<h1>All systems are up.</h1>",
      "README.md": "# status-page",
    },
    "mc-modpack": {
      "mods/ores.toml": "[copper]\nveins = 12\ndepth = [0, 64]",
      "build.gradle": "plugins { id 'java' }\nversion = '1.4.0'",
      "README.md": "# mc-modpack\n\nTwelve mods that like each other.",
    },
  };

  const claude = (dir) => ["✻ Claude Code", `  ~/src/${dir}`, ""];
  // id: branch, project, git marks, tabs: [id, kind, title, status, time, message, lines]
  const WORKTREES = {
    main: ["main", "zookeepr", "", [["zk-sh", "shell", "zsh", "", "", "", [
      "~/src/zookeepr main", "$ git log --oneline -4", "9f3c2ab Tray icon follows the theme", "51e07d4 Faster start",
      "c80aa16 Fix the resize of a split line", "7d11e90 Release 0.1.0-alpha.6", "",
      "~/src/zookeepr main", "$ cargo test --quiet", "running 48 tests", "................................................",
      "test result: ok. 48 passed; 0 failed", "", "~/src/zookeepr main", "$ █"]],
      ["zk-lint", "shell", "clippy", "error", "", "", ["~/src/zookeepr main", "$ cargo clippy", "error: this expression creates a reference which is immediately dereferenced", "  --> src/auth/redirect.rs:2:18", "", "~/src/zookeepr main", "$ █"]]]],
    landing: ["landing-page", "zookeepr", "↑2", [
      ["landing-ai", "claude", "Landing page", "working", "11m", "", [...claude("zookeepr.worktrees/landing-page"), "> Build the landing page in site/", "", "● Read(README.md)", "  └ Read 212 lines", "", "● Write(site/style.css)", "  └ Wrote 34 lines", "", "● Update(site/index.html)", "  └ Updated with 2 additions"]],
      ["landing-sh", "shell", "http.server", "working", "", "", ["~/src/zookeepr.worktrees/landing-page landing-page", "$ python3 -m http.server -d site", "Serving HTTP on 0.0.0.0 port 8000"]]]],
    resize: ["fix-resize", "zookeepr", "↓1", [["resize-sh", "shell", "zsh", "", "", "", ["~/src/zookeepr.worktrees/fix-resize fix-resize", "$ git status --short --branch", "## fix-resize...origin/fix-resize [behind 1]", "", "~/src/zookeepr.worktrees/fix-resize fix-resize", "$ █"]]]],
    shop: ["main", "storefront", "", [["shop-sh", "shell", "vite", "working", "", "", ["~/src/storefront main", "$ npm run dev", "", "  VITE ready in 212 ms", "  Local: http://localhost:5173/"]]]],
    promo: ["promo-codes", "storefront", "", [
      ["promo-ai", "claude", "Promo codes", "idle", "4m", "", [...claude("storefront.worktrees/promo-codes"), "> Add promo codes, and try a failed request again", "", "● Write(src/cart/promo.ts)", "  └ Wrote 5 lines", "", "● Update(src/api/client.ts)", "  └ Updated with 6 additions and 1 removal", "", "● Update(src/cart/CartSummary.tsx)", "  └ Updated with 2 additions and 1 removal", "", "● Codes work in the cart, and a failed request is tried two more times."]]]],
    ledger: ["main", "ledgerline", "", [["ledger-sh", "shell", "bash", "", "", "", ["dev@build:~/src/ledgerline$ systemctl status ledgerline", "● ledgerline.service - Invoices", "  Active: active (running) since Mon; 3 days ago", "", "dev@build:~/src/ledgerline$ █"]]]],
    invoice: ["invoice-export", "ledgerline", "↑2", [
      ["invoice-ai", "claude", "Invoice export", "working", "3m", "", [...claude("ledgerline.worktrees/invoice-export"), "> Add a CSV export to the invoice list", "", "● Read(src/invoices/list.rs)", "  └ Read 184 lines", "", "● Write(src/invoices/export.rs)", "  └ Wrote 10 lines", "", "● Bash(cargo test invoices)", "  └ Running…"]],
      ["invoice-sh", "shell", "cargo test", "done", "", "", ["dev@build:~/src/ledgerline.worktrees/invoice-export$ cargo test", "test result: ok. 28 passed; 0 failed", "", "dev@build:~/src/ledgerline.worktrees/invoice-export$ █"]]]],
    tax: ["tax-rules", "ledgerline", "↑1 ↓3", [["tax-ai", "opencode", "Tax rules", "idle", "26m", "", ["█▀▀ opencode", "  ~/src/ledgerline.worktrees/tax-rules", "", "> Which rounding do we use for VAT?", "", "Per invoice, in src/tax.rs, line 2. Two old invoices were rounded per line."]]]],
    page: ["main", "status-page", "↓1", [["page-sh", "shell", "bash", "", "", "", ["dev@build:~/src/status-page$ tail -n 2 deploy.log", "14:02 build ok", "14:03 deployed", "dev@build:~/src/status-page$ █"]]]],
    dark: ["dark-mode", "status-page", "", [["dark-ai", "codex", "Dark mode", "done", "14m", "Dark mode done, 12 tests pass", [">_ OpenAI Codex · ~/src/status-page.worktrees/dark-mode", "", "› Add a dark mode that follows the system", "", "• Edited src/theme.css +6 -0", "• Ran npm test", "  └ 12 passed", "", "Dark mode done, 12 tests pass."]]]],
    mc: ["main", "mc-modpack", "", [["mc-sh", "shell", "pwsh", "", "", "", ["PS C:\\Users\\you\\src\\mc-modpack> .\\gradlew build", "", "BUILD SUCCESSFUL in 41s", "  12 actionable tasks: 12 executed", "", "PS C:\\Users\\you\\src\\mc-modpack> █"]]]],
  };
  const ENVS = {
    win: { name: "Windows", icon: "env-windows", projects: [["mc-modpack", "folder", "muted"]], front: "mc" },
    wsl: { name: "WSL · Ubuntu", icon: "env-ubuntu", projects: [["zookeepr", "owl", "clay"], ["storefront", "folder", "muted"]], front: "main" },
    ssh: { name: "SSH · build", projects: [["ledgerline", "turtle", "sage"], ["status-page", "rocket", "clay"]], front: "invoice" },
  };
  const LIMITS = {
    claude: ["Claude", "you@example.com", [["5-hour", 42, "resets in 2h 13m"], ["Weekly", 18, "resets Thu 09:00"]]],
    codex: ["Codex", "you@example.com", [["5-hour", 82, "resets in 38m"], ["Weekly", 47, "resets Mon 14:20"]]],
    copilot: ["Copilot", "mojangplsfix", [["Premium requests", 61, "resets Fri 01:00"]]],
  };
  const PINNED = ["shop-sh"];
  return { PINNED, PROGRAMS, lines, CHANGES, FILES, WORKTREES, ENVS, LIMITS, REDIRECT, claude };
};
