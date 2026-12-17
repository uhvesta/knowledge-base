// Real VS Code, for comparing rb web's look with: code-server (VS Code
// 1.151 in the browser) with its own defaults, opened on the same review
// as rb-app's snapshots, at the same size. Saves vscode-*.png in $OUT and
// prints the sizes and colours of VS Code's parts as JSON.
//
//   CODE_SERVER=…/bin/code-server CHROME=/usr/bin/google-chrome OUT=target/rb-web \
//     node crates/rb/web/test/vscode-reference.mjs

import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import puppeteer from "puppeteer-core";

const out = resolve(process.env.OUT || "target/rb-web");
mkdirSync(out, { recursive: true });
const root = mkdtempSync(join(tmpdir(), "vscode-reference-"));
const repo = join(root, "sync-42");
const write = (path, text) => {
  mkdirSync(dirname(join(repo, path)), { recursive: true });
  writeFileSync(join(repo, path), text);
};
const git = (...args) =>
  execFileSync("git", ["-c", "user.name=Ada", "-c", "user.email=ada@example.com", ...args], { cwd: repo, stdio: "pipe" });
mkdirSync(repo, { recursive: true });
git("init", "-q", "-b", "main");
write("README.md", "# Sync\n\nKeeps two folders the same.\n");
write("Cargo.toml", '[package]\nname = "sync"\nversion = "0.1.0"\n');
write("src/lib.rs", "pub mod sync;\npub mod old;\n");
write("src/old.rs", "// Gone in this change.\npub fn old() {}\n");
write(
  "src/sync.rs",
  "use std::time::Duration;\n\n/// Copies what changed.\npub fn sync(from: &str, to: &str) -> Result<(), String> {\n    let changes = scan(from)?;\n    for change in changes {\n        copy(&change, to)?;\n    }\n    Ok(())\n}\n\nfn scan(dir: &str) -> Result<Vec<String>, String> {\n    Ok(vec![dir.to_string()])\n}\n\nfn copy(path: &str, to: &str) -> Result<(), String> {\n    let _ = (path, to);\n    Ok(())\n}\n",
);
git("add", "-A");
git("commit", "-qm", "base");
execFileSync("rm", [join(repo, "src/old.rs")]);
write("src/lib.rs", "pub mod retry;\npub mod sync;\n");
write(
  "src/sync.rs",
  "use std::time::Duration;\n\nuse crate::retry::retry;\n\n/// Copies what changed, trying each copy again when it fails.\npub fn sync(from: &str, to: &str) -> Result<(), String> {\n    let changes = scan(from)?;\n    for change in changes {\n        retry(3, Duration::from_millis(200), || copy(&change, to))?;\n    }\n    Ok(())\n}\n\nfn scan(dir: &str) -> Result<Vec<String>, String> {\n    Ok(vec![dir.to_string()])\n}\n\nfn copy(path: &str, to: &str) -> Result<(), String> {\n    let _ = (path, to);\n    Ok(())\n}\n",
);
write(
  "src/retry.rs",
  "use std::time::Duration;\n\n/// Runs `work` up to `times` times, waiting `pause` between tries.\npub fn retry<T, E>(times: u32, pause: Duration, mut work: impl FnMut() -> Result<T, E>) -> Result<T, E> {\n    let mut left = times;\n    loop {\n        match work() {\n            Ok(value) => return Ok(value),\n            Err(e) if left <= 1 => return Err(e),\n            Err(_) => {\n                left -= 1;\n                std::thread::sleep(pause);\n            }\n        }\n    }\n}\n",
);
git("add", "src/retry.rs");

const data = join(root, "data");
mkdirSync(join(data, "User"), { recursive: true });
writeFileSync(
  join(data, "User/settings.json"),
  JSON.stringify({
    "workbench.startupEditor": "none",
    "workbench.colorTheme": "Default Dark Modern",
    "workbench.secondarySideBar.defaultVisibility": "hidden",
    "terminal.integrated.defaultProfile.linux": "bash",
    "security.workspace.trust.enabled": false,
    "workbench.tips.enabled": false,
    "chat.disableAIFeatures": true,
    "workbench.panel.defaultLocation": "right",
    "telemetry.telemetryLevel": "off",
  }),
);
const port = 47990;
const server = spawn(
  process.env.CODE_SERVER,
  ["--auth", "none", "--bind-addr", `127.0.0.1:${port}`, "--user-data-dir", data, "--extensions-dir", join(root, "ext"),
    "--disable-telemetry", "--disable-update-check", "--disable-getting-started-override", "--disable-workspace-trust", repo],
  { stdio: "inherit", env: { ...process.env, HOME: root } },
);
await new Promise((r) => setTimeout(r, 8000));

const browser = await puppeteer.launch({
  executablePath: process.env.CHROME || "/usr/bin/google-chrome",
  headless: true,
  args: ["--no-sandbox", "--font-render-hinting=none"],
});
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
try {
  const page = await browser.newPage();
  await page.setViewport({ width: 1280, height: 800, deviceScaleFactor: 2 });
  await page.emulateMediaFeatures([{ name: "prefers-color-scheme", value: "dark" }]);
  await page.goto(`http://127.0.0.1:${port}/?folder=${encodeURIComponent(repo)}`, { waitUntil: "load" });
  await page.waitForSelector(".monaco-workbench", { timeout: 90000 });
  await page.waitForFunction(() => [...document.querySelectorAll(".explorer-item")].some((n) => n.textContent.trim() === "src"), { timeout: 60000 });
  await sleep(4000);
  const shot = async (name) => {
    await sleep(1500);
    await page.screenshot({ path: join(out, `vscode-${name}.png`) });
  };
  const item = async (name) => {
    const found = await page.evaluateHandle((name) => [...document.querySelectorAll(".explorer-item")].find((n) => n.textContent.trim() === name), name);
    await found.asElement()?.click();
    await sleep(800);
  };
  await item("src");
  await item("sync.rs");
  await item("retry.rs");
  await shot("01-editor");
  const ctrl = async (key, shift = false) => {
    await page.keyboard.down("Control");
    if (shift) await page.keyboard.down("Shift");
    await page.keyboard.press(key);
    if (shift) await page.keyboard.up("Shift");
    await page.keyboard.up("Control");
  };
  await ctrl("p");
  await sleep(800);
  await page.keyboard.type("sy");
  await shot("02-quick-open");
  await page.keyboard.press("Escape");
  await ctrl("f");
  await page.keyboard.type("left");
  await shot("03-find");
  await page.keyboard.press("Escape");
  await ctrl("Backquote");
  await sleep(3000);
  await page.keyboard.type("git status --short\n");
  await shot("04-terminal");
  // The sizes of VS Code's parts, to copy.
  const parts = await page.evaluate(() => {
    const pick = (sel) => {
      const n = document.querySelector(sel);
      if (!n) return null;
      const r = n.getBoundingClientRect();
      const s = getComputedStyle(n);
      return {
        x: r.x, y: r.y, w: r.width, h: r.height,
        font: `${s.fontWeight} ${s.fontSize}/${s.lineHeight} ${s.fontFamily}`,
        color: s.color, bg: s.backgroundColor, pad: s.padding, margin: s.margin, border: s.border, radius: s.borderRadius,
        letter: s.letterSpacing, transform: s.textTransform,
      };
    };
    const sels = [
      ".monaco-workbench", ".part.titlebar", ".command-center .search-label", ".command-center-center",
      ".part.activitybar", ".activitybar .action-item", ".activitybar .action-label",
      ".part.sidebar", ".part.sidebar .composite.title", ".part.sidebar .title-label h2",
      ".pane-header", ".pane-header .title", ".explorer-folders-view .monaco-list-row",
      ".explorer-folders-view .monaco-list-row .monaco-icon-label", ".explorer-folders-view .monaco-tl-twistie",
      ".explorer-folders-view .monaco-tl-indent", ".explorer-folders-view .label-name", ".explorer-folders-view .monaco-icon-label-container",
      ".explorer-folders-view .monaco-list-row.selected", ".explorer-folders-view .monaco-list-row.focused",
      ".monaco-icon-label::before", ".explorer-folders-view .monaco-decoration-itemColor",
      ".tabs-and-actions-container", ".tab", ".tab.active", ".tab .tab-label", ".tab .tab-actions", ".tab.active .tab-border-top-container",
      ".breadcrumbs-control", ".monaco-breadcrumb-item", ".monaco-editor .view-lines", ".monaco-editor .view-line", ".monaco-editor .line-numbers",
      ".monaco-editor .current-line", ".monaco-editor-background", ".part.panel", ".part.panel .composite.title", ".panel .action-label",
      ".xterm-rows", ".part.statusbar", ".statusbar-item", ".statusbar-item a", ".find-widget", ".find-widget .monaco-inputbox",
    ];
    return Object.fromEntries(sels.map((s) => [s, pick(s)]));
  });
  console.log("VSCODE-PARTS " + JSON.stringify(parts));
  const html = await page.evaluate(() => document.querySelector(".explorer-folders-view")?.outerHTML.slice(0, 6000));
  console.log("VSCODE-EXPLORER-HTML " + JSON.stringify(html));
  await item("sync.rs");
  await shot("05-terminal-sync");
} finally {
  await browser.close();
  server.kill();
}
