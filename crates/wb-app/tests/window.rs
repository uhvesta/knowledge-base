//! Workbase end to end: the real window over a real vault on disk and
//! rb-app's review in memory, with an agent, driven with keys and typing.
//! The agent here is the offline harness, which calls a tool when told
//! `/tool NAME {json}`, and a small harness that asks before it acts, so
//! every seam is crossed: a part's tools reached through the harness, the
//! harness asking the person, and what's on screen sent along.
//!
//! The screens are drawn offscreen and compared with `tests/snapshots/`;
//! `WB_UPDATE_SNAPSHOTS=1` accepts new ones. Linux only, like the other
//! apps' snapshots.

#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, HeadlessAppContext, Window, px, size};
use image::{Rgba, RgbaImage};
use kb_core::{Actor, Vault};
use wb_app::agent::model::{Entry, State, Status};
use wb_app::part::Part;
use wb_app::window::Workbase;
use wb_core::{Approval, BoxFuture, Conversation, Event, Harness, Setup};

fn references() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")
}

fn output() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots")
}

/// The offline harness, but a message that says "clean" first asks the
/// person before "running" `rm -rf target`, as Copilot does.
struct Careful {
    asked: Arc<Mutex<Vec<bool>>>,
}

impl Harness for Careful {
    fn name(&self) -> String {
        "Offline".into()
    }

    fn start(&self, setup: Setup) -> BoxFuture<Result<Arc<dyn Conversation>, String>> {
        let asked = self.asked.clone();
        let events = setup.events.clone();
        let approver = setup.approver.clone();
        let inner = wb_core::scripted::Scripted.start(setup);
        Box::pin(async move {
            let inner = inner.await?;
            let conversation: Arc<dyn Conversation> = Arc::new(CarefulTalk {
                inner,
                events,
                approver,
                asked,
            });
            Ok(conversation)
        })
    }
}

struct CarefulTalk {
    inner: Arc<dyn Conversation>,
    events: tokio::sync::mpsc::UnboundedSender<Event>,
    approver: Arc<dyn wb_core::Approver>,
    asked: Arc<Mutex<Vec<bool>>>,
}

impl Conversation for CarefulTalk {
    fn send(&self, text: String) -> BoxFuture<Result<(), String>> {
        if !text.trim_end().ends_with("clean") {
            return self.inner.send(text);
        }
        let (events, approver, asked) = (self.events.clone(), self.approver.clone(), self.asked.clone());
        Box::pin(async move {
            let yes = approver
                .ask(Approval {
                    kind: "shell".into(),
                    summary: "Remove the build folder".into(),
                    detail: "rm -rf target".into(),
                })
                .await;
            asked.lock().unwrap().push(yes);
            let _ = events.send(Event::Message(if yes { "Removed it." } else { "I left it." }.into()));
            let _ = events.send(Event::Idle);
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<()> {
        self.inner.stop()
    }

    fn close(&self) -> BoxFuture<()> {
        self.inner.close()
    }
}

struct Screen<'a> {
    cx: &'a mut HeadlessAppContext,
    window: AnyWindowHandle,
    workbase: Entity<Workbase>,
}

impl Screen<'_> {
    #[track_caller]
    fn until(&mut self, what: &str, mut ready: impl FnMut(&mut Window, &mut App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.cx.run_until_parked();
            let done = self
                .cx
                .update_window(self.window, |_, window, cx| {
                    window.render_frame(cx);
                    ready(window, cx)
                })
                .unwrap();
            if done {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
            self.cx.advance_clock(Duration::from_millis(10));
        }
    }

    fn act(&mut self, act: impl FnOnce(&mut Window, &mut App)) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                act(window, cx);
            })
            .unwrap();
    }

    fn agent<T>(&mut self, read: impl FnOnce(&State) -> T) -> T {
        let workbase = self.workbase.clone();
        self.cx.update(|cx| workbase.read(cx).agent().read(cx).read(read))
    }

    #[track_caller]
    fn until_agent(&mut self, what: &str, ready: impl Fn(&State) -> bool) {
        let workbase = self.workbase.clone();
        self.until(what, |_, cx| workbase.read(cx).agent().read(cx).read(&ready));
    }

    /// Types a message to the agent and sends it.
    fn ask(&mut self, text: &str) {
        let workbase = self.workbase.clone();
        self.act(|window, cx| {
            let agent = workbase.read(cx).agent().clone();
            agent.update(cx, |a, cx| a.focus_field(window, cx));
        });
        let text = text.to_string();
        self.act(move |window, cx| window.input(&text, cx));
        self.act(|window, cx| window.press("enter", cx));
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
            self.cx
                .update_window(self.window, |_, window, cx| window.render_frame(cx))
                .unwrap();
        }
    }

    fn shoot(&mut self, snapshots: &mut Snapshots, name: &str) {
        self.settle();
        let image = self.cx.capture_screenshot(self.window).expect("offscreen rendering");
        snapshots.check(name, image);
    }
}

/// The last tool call's outcome.
fn last_tool(state: &State) -> Option<(String, Option<(bool, String)>)> {
    state.entries.iter().rev().find_map(|e| match e {
        Entry::Tool { name, result, .. } => Some((name.clone(), result.clone())),
        _ => None,
    })
}

fn tool_done(state: &State, tools: usize) -> bool {
    state
        .entries
        .iter()
        .filter(|e| matches!(e, Entry::Tool { result: Some(_), .. }))
        .count()
        >= tools
        && state.status == Status::Ready
}

#[test]
fn notes_reviews_and_the_agent_in_one_window() {
    pin_fonts();
    kb_core::clock::freeze(jiff::Timestamp::from_second(1_765_900_000 + 2 * 3600).unwrap());
    let vault = tempfile::tempdir().unwrap();
    let root = vault.path().join("vault");
    std::fs::create_dir_all(&root).unwrap();
    kb_app::fixture::fill(&root);
    let fake = rb_app::fixture::Fake::new();
    let asked = Arc::new(Mutex::new(vec![]));

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(kb_app::assets::Assets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        kb_app::fonts::register(cx);
        wb_app::init(cx);
    });
    let handle = runtime.handle().clone();
    let mut opened = None;
    let window: AnyWindowHandle = cx
        .open_window(size(px(1480.), px(880.)), |window, cx| {
            let spawn = kb_app::spawn_on(&handle);
            let notes = wb_app::parts::notes::open(
                root.clone(),
                Actor::Human("jeff".into()),
                "Offline",
                &handle,
                spawn.clone(),
                window,
                cx,
            );
            let reviews = wb_app::parts::reviews::open(
                Arc::new(fake.clone()),
                None,
                "Offline".into(),
                spawn.clone(),
                window,
                cx,
            );
            let workspace = notes.workspace(cx);
            let workbench = reviews.workbench().clone();
            let parts: Vec<Box<dyn Part>> = vec![Box::new(notes), Box::new(reviews)];
            let agent = wb_app::Agent {
                harness: Arc::new(Careful { asked: asked.clone() }),
                model: None,
                cwd: root.clone(),
            };
            let workbase = cx.new(|cx| wb_app::workbase(parts, agent, spawn, window, cx));
            opened = Some((workbase.clone(), workspace, workbench));
            cx.new(|cx| gpui_kit::base::Root::new(workbase, window, cx))
        })
        .expect("open an offscreen window")
        .into();
    let (workbase, workspace, workbench) = opened.unwrap();
    let mut screen = Screen {
        cx: &mut cx,
        window,
        workbase: workbase.clone(),
    };
    let mut snapshots = Snapshots::new();

    // Notes first, with a note open; the agent waits for a first message.
    screen.until("the vault", |_, cx| workspace.read(cx).read(|s| s.library.is_some()));
    screen.cx.update(|cx| {
        workspace.update(cx, |w, cx| {
            w.send(kb_app::model::Action::Open("Sync engine design".into()), cx)
        })
    });
    screen.until("the note", |_, cx| workspace.read(cx).read(|s| s.detail.is_some()));
    assert_eq!(screen.agent(|s| s.status.clone()), Status::Off);
    screen.shoot(&mut snapshots, "notes");

    // What's on screen goes along with a message: "this note" is the one open.
    let context = screen.cx.update(|cx| wb_app::context(workbase.read(cx).parts(), cx));
    assert!(context.starts_with("Open note: \"Sync engine design\""), "{context}");

    // The agent reaches the notes through their tools: a search…
    screen.ask(r#"/tool notes_search {"query":"sync"}"#);
    screen.until_agent("the search", |s| tool_done(s, 1));
    let (name, result) = screen.agent(last_tool).unwrap();
    assert_eq!(name, "notes_search");
    let (ok, output) = result.unwrap();
    assert!(ok && output.contains("Sync engine design"), "{output}");

    // …and a new note, written as the agent: a commit with its name.
    screen.ask(r#"/tool notes_create {"title":"Retry decision","body":"Retry each copy three times.","status":"active","parent":"Sync engine design"}"#);
    screen.until_agent("the new note", |s| tool_done(s, 2));
    let (_, result) = screen.agent(last_tool).unwrap();
    assert_eq!(result, Some((true, "Made the note \"Retry decision\".".into())));
    let made = Vault::open(&root, Actor::Cli { machine: "test".into() })
        .unwrap()
        .resolve("Retry decision")
        .unwrap();
    assert_eq!(made.summary.status.as_str(), "active");
    let log = std::process::Command::new("git")
        .args(["log", "-1", "--format=%B"])
        .current_dir(&root)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&log.stdout);
    assert!(log.contains("agent:offline"), "the commit names the agent: {log}");
    screen.until("the sidebar to show it", |_, cx| {
        workspace.read(cx).read(|s| {
            s.library
                .as_ref()
                .is_some_and(|l| l.notes.iter().any(|n| n.summary.title == "Retry decision"))
        })
    });
    screen.shoot(&mut snapshots, "notes-agent");

    // ⌘2 (Ctrl-2 here) picks the reviews; the review open there is the
    // agent's "this review".
    screen.act(|window, cx| window.press("ctrl-2", cx));
    screen.until("the reviews", |_, cx| workbase.read(cx).current() == 1);
    screen.until("the review", |_, cx| workbench.read(cx).read(|s| s.detail.is_some()));
    let context = screen.cx.update(|cx| wb_app::context(workbase.read(cx).parts(), cx));
    assert!(context.contains("Open review: sync-42."), "{context}");

    // The agent comments on the review as itself.
    screen
        .ask(r#"/tool review_comment {"review":"42","path":"src/sync.rs","line":7,"body":"Should `scan` retry too?"}"#);
    screen.until_agent("the comment", |s| tool_done(s, 3));
    let (_, result) = screen.agent(last_tool).unwrap();
    assert!(result.as_ref().is_some_and(|(ok, _)| *ok), "{result:?}");
    assert!(
        fake.calls().iter().any(|c| c == "POST /api/comment"),
        "{:?}",
        fake.calls()
    );
    let read = futures_read(&fake);
    assert!(
        read["comments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["author"] == "Offline" && c["body"] == "Should `scan` retry too?"),
        "{read}"
    );
    screen.shoot(&mut snapshots, "reviews-agent");

    // A step that needs a yes waits on a card until the person answers.
    screen.ask("clean");
    screen.until_agent("the question", |s| !s.asks.is_empty());
    screen.shoot(&mut snapshots, "approval");
    screen.act(|window, cx| window.click("agent-deny-1", cx));
    screen.until_agent("the answer", |s| s.asks.is_empty() && s.status == Status::Ready);
    assert_eq!(asked.lock().unwrap().as_slice(), &[false]);
    let said = screen.agent(|s| s.entries.last().cloned());
    assert_eq!(
        said,
        Some(Entry::Agent {
            text: "I left it.".into(),
            done: true
        })
    );

    // ⌘J hides the agent and gives the part the whole width.
    screen.act(|window, cx| window.press("ctrl-j", cx));
    screen.until("the agent to hide", |_, cx| !workbase.read(cx).agent_open());
    screen.shoot(&mut snapshots, "reviews-alone");

    snapshots.finish();
    drop(vault);
}

/// The fake review's detail, as rb web would answer it.
fn futures_read(fake: &rb_app::fixture::Fake) -> serde_json::Value {
    use kb_app::remote::Transport as _;
    let reply = fake.get("/api/review?r=sync-42".into());
    let response = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(reply)
        .unwrap();
    serde_json::from_slice(&response.body).unwrap()
}

const CHANNEL_TOLERANCE: u8 = 40;
const PIXEL_TOLERANCE: usize = 60;

struct Snapshots {
    update: bool,
    failures: Vec<String>,
}

impl Snapshots {
    fn new() -> Snapshots {
        std::fs::create_dir_all(output()).unwrap();
        std::fs::create_dir_all(references()).unwrap();
        Snapshots {
            update: std::env::var_os("WB_UPDATE_SNAPSHOTS").is_some(),
            failures: Vec::new(),
        }
    }

    fn check(&mut self, name: &str, image: RgbaImage) {
        image.save(output().join(format!("wb-{name}.png"))).unwrap();
        let reference = references().join(format!("{name}.png"));
        if self.update {
            save_small(&image, &reference);
            return;
        }
        let Ok(expected) = image::open(&reference) else {
            self.failures
                .push(format!("{name}: no reference image, run with WB_UPDATE_SNAPSHOTS=1"));
            return;
        };
        let expected = expected.to_rgba8();
        if expected.dimensions() != image.dimensions() {
            self.failures.push(format!(
                "{name}: {:?} now, {:?} in the reference",
                image.dimensions(),
                expected.dimensions()
            ));
            return;
        }
        let mut diff = RgbaImage::new(image.width(), image.height());
        let mut changed = 0;
        for (x, y, now) in image.enumerate_pixels() {
            let was = expected.get_pixel(x, y);
            if now.0.iter().zip(was.0).any(|(a, b)| a.abs_diff(b) > CHANNEL_TOLERANCE) {
                changed += 1;
                diff.put_pixel(x, y, Rgba([230, 30, 30, 255]));
            } else {
                let [r, g, b, _] = now.0;
                let grey = ((u16::from(r) + u16::from(g) + u16::from(b)) / 3) as u8;
                diff.put_pixel(x, y, Rgba([grey, grey, grey, 60]));
            }
        }
        if changed > PIXEL_TOLERANCE {
            diff.save(output().join(format!("wb-{name}.diff.png"))).unwrap();
            self.failures.push(format!("{name}: {changed} pixels changed"));
        }
    }

    fn finish(self) {
        assert!(
            self.failures.is_empty(),
            "screens differ from tests/snapshots/ (see target/snapshots/):\n{}",
            self.failures.join("\n")
        );
    }
}

fn save_small(image: &RgbaImage, path: &Path) {
    use image::ImageEncoder as _;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    PngEncoder::new_with_quality(file, CompressionType::Best, FilterType::Adaptive)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
}

fn pin_fonts() {
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kb-app/fonts");
    let output = output();
    std::fs::create_dir_all(&output).unwrap();
    let config = output.join("wb-fonts.conf");
    std::fs::write(
        &config,
        format!(
            "<?xml version=\"1.0\"?>\n<fontconfig>\n  <dir>{}</dir>\n  \
             <alias><family>sans-serif</family><prefer><family>Inter</family></prefer></alias>\n  \
             <alias><family>monospace</family><prefer><family>DejaVu Sans Mono</family></prefer></alias>\n\
             </fontconfig>\n",
            fonts.display()
        ),
    )
    .unwrap();
    // SAFETY: set before the app or any thread that reads the environment
    // starts; this test is the only one in its binary.
    unsafe { std::env::set_var("FONTCONFIG_FILE", &config) };
}
