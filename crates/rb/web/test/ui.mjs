// The rb web page in a real Chrome: a review of a small project with a
// change, a new file and a deleted one, and a comment from an agent.
// Saves a screenshot of each step in $OUT.
//
//   RB=target/debug/rb CHROME=/usr/bin/google-chrome OUT=target/rb-web node crates/rb/web/test/ui.mjs

import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync, unlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import assert from "node:assert/strict";
import puppeteer from "puppeteer-core";

const rb = resolve(process.env.RB || "target/debug/rb");
const chrome = process.env.CHROME || "/usr/bin/google-chrome";
const out = resolve(process.env.OUT || "target/rb-web");
mkdirSync(out, { recursive: true });

const root = mkdtempSync(join(tmpdir(), "rb-web-ui-"));
const env = {
  ...process.env,
  HOME: join(root, "home"),
  RB_HOME: join(root, "rb"),
  RB_GITHUB_API: "off",
  GIT_CONFIG_NOSYSTEM: "1",
  GIT_CONFIG_GLOBAL: join(root, "home/.gitconfig"),
  GIT_AUTHOR_NAME: "Ada",
  GIT_AUTHOR_EMAIL: "ada@example.com",
  GIT_COMMITTER_NAME: "Ada",
  GIT_COMMITTER_EMAIL: "ada@example.com",
};
mkdirSync(env.HOME, { recursive: true });
const repo = join(root, "widgets");
const git = (...args) => execFileSync("git", args, { cwd: repo, env, stdio: "pipe" });
const run = (...args) => execFileSync(rb, args, { cwd: repo, env, encoding: "utf8" });
const write = (path, text) => {
  mkdirSync(dirname(join(repo, path)), { recursive: true });
  writeFileSync(join(repo, path), text);
};

const server = (extra) => `use std::net::TcpListener;

/// Serves the widgets API.
pub struct Server {
    listener: TcpListener,
    workers: usize,
}

impl Server {
    pub fn bind(addr: &str) -> std::io::Result<Server> {
        let listener = TcpListener::bind(addr)?;
        Ok(Server { listener, workers: 4 })
    }

    pub fn workers(mut self, n: usize) -> Server {
        self.workers = n;
        self
    }
${extra}
    pub fn run(self) {
        for stream in self.listener.incoming() {
            let Ok(stream) = stream else { continue };
            crate::handle(stream);
        }
    }
}
`;

mkdirSync(repo, { recursive: true });
git("init", "-q", "-b", "main");
write("Cargo.toml", '[package]\nname = "widgets"\nversion = "0.1.0"\nedition = "2024"\n');
write("README.md", "# Widgets\n\nA small API for widgets.\n");
write("src/lib.rs", "mod server;\nmod legacy;\n\npub fn handle(_: std::net::TcpStream) {}\n");
write("src/server.rs", server(""));
write("src/legacy.rs", "// The old way of serving widgets.\npub fn serve() {\n    todo!()\n}\n");
write("docs/guide.md", "# Guide\n\nStart the server with `Server::bind`.\n");
git("add", "-A");
git("commit", "-q", "-m", "main");
git("checkout", "-q", "-b", "auth");
write("src/lib.rs", "mod auth;\nmod server;\n\npub fn handle(_: std::net::TcpStream) {}\n");
write(
  "src/server.rs",
  server(`
    /// Turns away requests without a token.
    pub fn require_token(self, token: &str) -> Server {
        crate::auth::require(token);
        self
    }
`).replace("workers: 4", "workers: 8"),
);
write("src/auth.rs", "/// Checks a request's token.\npub fn require(token: &str) {\n    assert!(!token.is_empty(), \"a token is needed\");\n}\n");
unlinkSync(join(repo, "src/legacy.rs"));
git("add", "-A");
git("commit", "-q", "-m", "auth");
run("local", "--base", "main");
run("comment", "src/server.rs:11", "--as", "Claude Code", "Eight workers matches the box this runs on; four left requests queued under load.");

const web = spawn(rb, ["web", "--classic", "--port", "0", "--no-open", "--json"], { cwd: root, env, stdio: ["pipe", "pipe", "inherit"] });
const ready = await new Promise((done, fail) => {
  let text = "";
  web.stdout.on("data", (d) => {
    text += d;
    if (text.includes("\n")) done(JSON.parse(text.split("\n")[0]));
  });
  web.on("exit", (code) => fail(new Error(`rb web exited with ${code}`)));
});

const browser = await puppeteer.launch({
  executablePath: chrome,
  headless: true,
  args: ["--no-sandbox", "--font-render-hinting=none"],
});
const errors = [];
let step = 0;
try {
  const page = await browser.newPage();
  await page.setViewport({ width: 1440, height: 860, deviceScaleFactor: 2 });
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.emulateMediaFeatures([{ name: "prefers-color-scheme", value: "dark" }]);
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  const shot = async (name) => {
    await new Promise((r) => setTimeout(r, 400));
    step++;
    await page.screenshot({ path: join(out, `${String(step).padStart(2, "0")}-${name}.png`) });
  };
  const texts = (selector) => page.$$eval(selector, (nodes) => nodes.map((n) => n.textContent.trim()));

  await page.goto(ready.url, { waitUntil: "load" });
  assert.ok(!page.url().includes("t="), "the token is taken out of the address");

  // The tree shows every file, the changed ones marked, the deleted one too.
  await page.waitForSelector("#tree .row.file.deleted");
  assert.deepEqual(await texts("#tree .row.file.modified .name"), ["lib.rs", "server.rs"]);
  assert.deepEqual(await texts("#tree .row.file.added .name"), ["auth.rs"]);
  assert.deepEqual(await texts("#tree .row.file.deleted .name"), ["legacy.rs"]);
  assert.match(await page.$eval("#counts", (n) => n.textContent), /2 changed.*1 new.*1 deleted/);
  await page.waitForFunction(() => document.querySelector("#live-text").textContent.startsWith("Live"));

  // The agent's comment sits under its line in the inline diff.
  await page.evaluate(() => [...document.querySelectorAll("#tree .row.file")].find((r) => r.textContent.includes("server.rs")).click());
  await page.waitForSelector(".rb-card .rb-who");
  assert.equal(await page.$eval(".rb-card .rb-who", (n) => n.textContent), "Claude Code");
  await shot("inline-diff-with-a-comment");

  // A reply from the page reaches rb.
  // Real clicks, so the card has to be on top where it shows.
  const reply = await page.evaluateHandle(() => [...document.querySelectorAll(".rb-card button")].find((b) => b.textContent === "Reply"));
  await page.evaluate(() => {
    window.__events = [];
    const name = (t) => (t && t.closest ? (t.tagName + "." + String(t.className).slice(0, 40)) : String(t));
    for (const type of ["pointerdown", "mousedown", "pointerup", "mouseup", "click"]) {
      window.addEventListener(type, (e) => window.__events.push(type + " " + name(e.target)), true);
    }
  });
  const replyBox = await reply.boundingBox();
  const at = await page.evaluate((x, y) => {
    const t = document.elementFromPoint(x, y);
    return t ? t.tagName + "." + t.className + " '" + t.textContent.slice(0, 20) + "'" : "nothing";
  }, replyBox.x + replyBox.width / 2, replyBox.y + replyBox.height / 2);
  await reply.click();
  try {
    await page.waitForSelector(".rb-compose textarea", { timeout: 5000 });
  } catch (err) {
    console.error("Reply at", replyBox, "is under", at, "and the click went:", await page.evaluate(() => window.__events));
    await page.screenshot({ path: join(out, "00-reply-missed.png") });
    throw err;
  }
  await page.waitForFunction(() => document.activeElement?.matches(".rb-compose textarea"));
  await page.keyboard.type("Good call. Keep it configurable.");
  await page.keyboard.down("Control");
  await page.keyboard.press("Enter");
  await page.keyboard.up("Control");
  await page.waitForSelector(".rb-reply");
  const listed = JSON.parse(run("comments", "--json"));
  assert.equal(listed.comments[0].replies[0].body, "Good call. Keep it configurable.");
  assert.equal(listed.comments[0].replies[0].author, "Ada");

  // c comments on the line the cursor is on.
  const lines = await page.$$(".monaco-diff-editor .editor.modified .view-line");
  const box = await lines[2].boundingBox();
  await page.mouse.click(box.x + 40, box.y + box.height / 2);
  await page.keyboard.press("c");
  await page.waitForSelector(".rb-compose textarea");
  await page.waitForFunction(() => document.activeElement?.matches(".rb-compose textarea"));
  await page.keyboard.type("Should this be public?");
  // The new card can still be settling into the editor's view zone, and
  // the editor may draw it again meanwhile: then take the new one.
  for (let tries = 0; ; tries++) {
    try {
      const go = await page.waitForSelector(".rb-compose button.go", { visible: true });
      await go.evaluate((b) => b.scrollIntoView({ block: "center" }));
      await page.waitForFunction((b) => {
        const r = b.getBoundingClientRect();
        return r.width > 0 && document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)?.closest("button.go") === b;
      }, { timeout: 5000 }, go);
      await go.click();
      break;
    } catch (err) {
      if (tries >= 5 || !/detached|Timeout|timeout/.test(String(err))) throw err;
    }
  }
  await page.waitForFunction(() => document.querySelectorAll(".rb-card:not(.rb-compose)").length === 2 && !document.querySelector(".rb-compose"));
  const mine = JSON.parse(run("comments", "--json")).comments.find((c) => c.body === "Should this be public?");
  assert.equal(mine.author, "Ada");
  assert.equal(mine.path, "src/server.rs");

  // An agent's comment made while the page is open shows up by itself.
  run("comment", "src/server.rs:22", "--as", "Claude Code", "This panics on an empty token; the caller should get a 401 instead.");
  await page.waitForFunction(() => document.querySelectorAll(".rb-card:not(.rb-compose)").length === 3, { timeout: 15000 });
  await shot("a-new-comment-arrives-live");

  // Copy comments as prompt puts what `rb pull` prints on the clipboard.
  await page.browserContext().overridePermissions(new URL(ready.url).origin, ["clipboard-read", "clipboard-write", "clipboard-sanitized-write"]);
  await page.waitForFunction(() => document.querySelector("#pull").textContent === "Copy 3 comments as prompt");
  await page.click("#pull");
  await page.waitForFunction(() => document.querySelector("#toast").textContent.startsWith("Copied 3 comments as a prompt"));
  const copied = await page.evaluate(() => navigator.clipboard.readText());
  assert.equal(copied.trimEnd(), run("pull").trimEnd());
  assert.match(copied, /resolve it with a short reason/);
  await shot("comments-copied-as-a-prompt");

  await page.click('[data-mode="split"]');
  await page.waitForSelector(".monaco-diff-editor.side-by-side");
  await shot("split-diff");

  // A deleted file still opens, struck through in its tab.
  await page.evaluate(() => [...document.querySelectorAll("#tree .row.file")].find((r) => r.textContent.includes("legacy.rs")).click());
  await page.waitForSelector("#tabs .tab.deleted.active");
  // With nothing on the other side, it shows once, every line red, and no
  // empty line marked as added.
  await page.waitForFunction(() => document.querySelectorAll("#plain .rb-whole-deleted").length > 0);
  assert.equal(await page.$eval("#diff", (n) => getComputedStyle(n).display), "none");
  // The four lines of the file, and not the empty one after its last newline.
  assert.equal(await page.$$eval("#plain .rb-whole-deleted", (n) => n.length), 4);
  await shot("a-deleted-file");

  // A new file the same way, every line green.
  await page.evaluate(() => [...document.querySelectorAll("#tree .row.file")].find((r) => r.textContent.includes("auth.rs")).click());
  await page.waitForSelector("#tabs .tab.added.active");
  await page.waitForFunction(() => document.querySelectorAll("#plain .rb-whole-added").length >= 1);
  assert.equal(await page.$$eval("#plain .rb-whole-deleted", (n) => n.length), 0);
  await shot("a-new-file-in-split");

  await page.click('[data-mode="file"]');
  await page.evaluate(() => [...document.querySelectorAll("#tree .row.file")].find((r) => r.textContent.includes("auth.rs")).click());
  await page.waitForSelector("#tabs .tab.added.active");
  await shot("file-view-of-a-new-file");
  await page.click('[data-mode="inline"]');

  // Go to file, with Ctrl P.
  await page.keyboard.down("Control");
  await page.keyboard.press("p");
  await page.keyboard.up("Control");
  await page.waitForSelector("#palette:not([hidden])");
  await page.type("#palette-input", "guide");
  assert.equal(await page.$eval("#palette-list button span", (n) => n.textContent), "guide.md");
  await shot("go-to-file");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelector("#tabs .tab.active")?.title === "docs/guide.md");

  // Clear colors marks every change as seen, with an Undo.
  await page.click("#clear");
  await page.waitForSelector("#toast:not([hidden])");
  await page.waitForFunction(() => !document.querySelector("#tree .row.file.modified, #tree .row.file.added, #tree .row.file.deleted"));
  assert.equal(JSON.parse(run("status", "--json")).files.length, 0);
  await shot("cleared");
  await page.evaluate(() => [...document.querySelectorAll("#toast button")].find((b) => /undo/i.test(b.textContent)).click());
  await page.waitForSelector("#tree .row.file.modified");
  assert.equal(JSON.parse(run("status", "--json")).files.length, 4);

  // The same page in a light theme.
  await page.emulateMediaFeatures([{ name: "prefers-color-scheme", value: "light" }]);
  await page.reload({ waitUntil: "load" });
  await page.waitForSelector("#tree .row.file");
  await page.evaluate(() => [...document.querySelectorAll("#tree .row.file")].find((r) => r.textContent.includes("server.rs")).click());
  await page.waitForSelector(".rb-card");
  await shot("light");

  assert.deepEqual(errors, [], "the page logged errors");
  console.log(`ok: ${step} screens in ${out}`);
} finally {
  await browser.close();
  web.kill();
  rmSync(root, { recursive: true, force: true });
}
