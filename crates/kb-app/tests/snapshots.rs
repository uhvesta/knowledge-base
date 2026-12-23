//! Snapshot tests: the app's screens, driven end to end with clicks, keys
//! and typing, rendered offscreen and compared with the reference images in
//! `tests/snapshots/`. The desktop app reads the vault directly. The web
//! app's run goes through `kb serve`'s API as the browser build does.
//!
//! Every run writes what it rendered to `target/snapshots/`, and a
//! `<name>.diff.png` beside any screen that changed, with the changed pixels
//! in red. To accept the new look, run
//! `KB_UPDATE_SNAPSHOTS=1 cargo test -p knowledge-base-app --test snapshots`
//! and commit the images.
//!
//! Linux only: the references are drawn with Inter and DejaVu Sans Mono by
//! the wgpu renderer (Mesa's lavapipe on CI), and other systems draw text a
//! little differently.

#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, HeadlessAppContext, Role, Window, point, px, size};
use http_body_util::BodyExt;
use image::{Rgba, RgbaImage};
use kb_app::backend::{Backend, Reply};
use kb_app::local::LocalBackend;
use kb_app::remote::{RemoteBackend, Response, Transport};
use kb_app::ui::{self, Workspace};
use kb_core::Actor;
use kb_server::{Options, WebAssets};
use tower::ServiceExt;

/// A channel may differ by this much before a pixel counts as changed.
const CHANNEL_TOLERANCE: u8 = 40;
/// A screen may have this many changed pixels and still match.
const PIXEL_TOLERANCE: usize = 60;
const TOKEN: &str = "snapshot-token-0123456789";

fn references() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")
}

fn output() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots")
}

/// Compares a rendered screen with its reference, or replaces the reference.
struct Snapshots {
    update: bool,
    failures: Vec<String>,
}

impl Snapshots {
    fn new() -> Snapshots {
        std::fs::create_dir_all(output()).unwrap();
        std::fs::create_dir_all(references()).unwrap();
        Snapshots {
            update: std::env::var_os("KB_UPDATE_SNAPSHOTS").is_some(),
            failures: Vec::new(),
        }
    }

    fn check(&mut self, name: &str, image: RgbaImage) {
        image.save(output().join(format!("{name}.png"))).unwrap();
        let reference = references().join(format!("{name}.png"));
        if self.update {
            save_small(&image, &reference);
            return;
        }
        let Ok(expected) = image::open(&reference) else {
            self.failures
                .push(format!("{name}: no reference image, run with KB_UPDATE_SNAPSHOTS=1"));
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
        let (mut left, mut top, mut right, mut bottom) = (u32::MAX, u32::MAX, 0, 0);
        for (x, y, now) in image.enumerate_pixels() {
            let was = expected.get_pixel(x, y);
            let far = now.0.iter().zip(was.0).any(|(a, b)| a.abs_diff(b) > CHANNEL_TOLERANCE);
            if far {
                changed += 1;
                (left, top) = (left.min(x), top.min(y));
                (right, bottom) = (right.max(x), bottom.max(y));
                diff.put_pixel(x, y, Rgba([230, 30, 30, 255]));
            } else {
                let [r, g, b, _] = now.0;
                let grey = ((u16::from(r) + u16::from(g) + u16::from(b)) / 3) as u8;
                diff.put_pixel(x, y, Rgba([grey, grey, grey, 60]));
            }
        }
        if changed > PIXEL_TOLERANCE {
            diff.save(output().join(format!("{name}.diff.png"))).unwrap();
            // Where on the screen, in the window's own points, so a failure
            // on CI says which part changed without the pictures.
            let scale = image.width() / 1280;
            self.failures.push(format!(
                "{name}: {changed} pixels changed, within x {}..{} and y {}..{}",
                left / scale,
                right / scale + 1,
                top / scale,
                bottom / scale + 1
            ));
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

/// `fetch`, as the web build makes it, answered by the server's router.
struct Fetch {
    router: Router,
}

impl Fetch {
    fn send(&self, request: axum::http::request::Builder, body: Body) -> Reply<Response> {
        let request = request
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(body)
            .unwrap();
        let router = self.router.clone();
        Box::pin(async move {
            let Ok(response) = router.oneshot(request).await;
            let status = response.status().as_u16();
            let body = response.into_body().collect().await.map_err(|e| e.to_string())?;
            Ok(Response {
                status,
                body: body.to_bytes().to_vec(),
            })
        })
    }
}

impl Transport for Fetch {
    fn get(&self, path: String) -> Reply<Response> {
        self.send(Request::get(path), Body::empty())
    }

    fn post(&self, path: String, body: Vec<u8>, content_type: &'static str) -> Reply<Response> {
        self.send(
            Request::post(path).header(header::CONTENT_TYPE, content_type),
            Body::from(body),
        )
    }
}

struct Screen<'a> {
    cx: &'a mut HeadlessAppContext,
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    prefix: &'static str,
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
            assert!(
                Instant::now() < deadline,
                "{}: timed out waiting for {what}",
                self.prefix
            );
            std::thread::sleep(Duration::from_millis(10));
            // Timers in the window, such as the palette's pause before it
            // searches, run on the test's clock: it keeps time with the wait.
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

    fn act_with<T>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                act(window, cx)
            })
            .unwrap()
    }

    /// Sends an action to the app, as a button would.
    fn send(&mut self, action: kb_app::model::Action) {
        let workspace = self.workspace.clone();
        self.cx.update(|cx| workspace.update(cx, |w, cx| w.send(action, cx)));
    }

    fn click(&mut self, id: &'static str) {
        self.act(|window, cx| window.click(id, cx));
    }

    fn shoot(&mut self, snapshots: &mut Snapshots, name: &str) {
        // Let anything still settling (the caret, a fade) finish first.
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx
                .update_window(self.window, |_, window, cx| window.render_frame(cx))
                .unwrap();
        }
        let image = self.cx.capture_screenshot(self.window).expect("offscreen rendering");
        snapshots.check(&format!("{}-{name}", self.prefix), image);
    }
}

/// Draws text only with the fonts in `fonts/`, not the system's: the
/// same font at another version draws its glyphs a little differently, and
/// that would change every screen with text on it.
fn pin_fonts() {
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let output = output();
    std::fs::create_dir_all(&output).unwrap();
    let config = output.join("fonts.conf");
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
    // SAFETY: set before the app, or any thread that reads the environment,
    // starts; this test is the only one in its binary.
    unsafe { std::env::set_var("FONTCONFIG_FILE", &config) };
}

/// Commits take their email from the user's git config, and the email is
/// part of every commit id the history screen shows. An empty home keeps the
/// ids the same on every machine.
fn pin_git_config() {
    let home = output().join("home");
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: as in `pin_fonts`, before anything else starts.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_CONFIG_HOME", &home);
    }
}

fn context() -> HeadlessAppContext {
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(kb_app::assets::Assets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        ui::init(cx);
    });
    cx
}

fn open(
    cx: &mut HeadlessAppContext,
    backend: Arc<dyn Backend>,
    runtime: &tokio::runtime::Runtime,
) -> (AnyWindowHandle, Entity<Workspace>) {
    let handle = runtime.handle().clone();
    let mut opened = None;
    let window = cx
        .open_window(size(px(1280.), px(800.)), |window, cx| {
            let workspace = cx.new(|cx| Workspace::new(backend, kb_app::spawn_on(&handle), window, cx));
            opened = Some(workspace.clone());
            cx.new(|cx| gpui_kit::base::Root::new(cx.new(|cx| ui::Shell::new(workspace, cx)), window, cx))
        })
        .expect("open an offscreen window")
        .into();
    (window, opened.expect("the workspace"))
}

/// Agents' changes at each age the sidebar marks differently. Every change
/// the fixture made happened at the frozen "now", so its log is moved eight
/// days back, out of the sidebar's week, and changes from earlier today go
/// after it: just now, 25 minutes and 5 hours ago, and one an agent made
/// that jeff changed again since. The log is committed, as the CLI would
/// have left it.
fn age_agent_changes(root: &Path) {
    let vault = kb_core::Vault::open(root, Actor::Human("jeff".into())).unwrap();
    let agent = Actor::Agent {
        name: "claude-code".into(),
        machine: "laptop".into(),
    };
    let now = kb_core::clock::now();
    let log = root.join(format!(".kb/events/{}.jsonl", now.strftime("%Y-%m")));
    let mut events: Vec<kb_core::Event> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for event in &mut events {
        event.at = now - jiff::SignedDuration::from_hours(8 * 24);
    }
    for (title, mins, who) in [
        ("Sync engine design", 2, &agent),
        ("Conflict resolution spike", 4, &agent),
        ("kb CLI", 40, &agent),
        ("kb CLI", 25, &agent),
        ("tca-rs", 5 * 60, &agent),
        ("Event log", 50, &agent),
        ("Event log", 30, &Actor::Human("jeff".into())),
    ] {
        events.push(kb_core::Event {
            at: now - jiff::SignedDuration::from_mins(mins),
            actor: who.clone(),
            note: vault.resolve(title).unwrap().summary.id,
            kind: kb_core::EventKind::Edited { title: title.into() },
        });
    }
    let lines: String = events
        .iter()
        .map(|event| serde_json::to_string(event).unwrap() + "\n")
        .collect();
    std::fs::write(&log, lines).unwrap();
    vault.commit_outside_changes("Earlier changes by agents").unwrap();
}

/// The walk through the app that both runs take, shooting each screen.
fn walk(screen: &mut Screen, snapshots: &mut Snapshots, full: bool) {
    screen.until("the note", |window, _| {
        window
            .try_find("note-title")
            .and_then(|t| t.label().map(|l| l == "Sync engine design"))
            .unwrap_or(false)
            && window.try_find("backlink-0").is_some()
    });
    screen.shoot(snapshots, "note");

    // The notes agents changed this week, each with how many changes since
    // you looked, the Status section folded so every one is in view, and
    // the oldest's tooltip.
    screen.click("section-status");
    let mut mark = None;
    screen.until("the marks", |window, _| {
        let row = window
            .find_all_by_role(Role::TreeItem)
            .into_iter()
            .find(|row| row.label() == Some("tca-rs"));
        mark = row.and_then(|row| {
            let id = format!("{:?}", row.path().last()?);
            let id = id.split("note-").nth(1)?.split('"').next()?.to_string();
            Some(format!("agent-change-{id}"))
        });
        mark.is_some()
    });
    let mark = mark.unwrap();
    screen.act(|window, cx| window.hover(mark.clone(), cx));
    // The tooltip opens after a pause.
    for _ in 0..3 {
        screen.cx.advance_clock(Duration::from_millis(400));
        screen.cx.run_until_parked();
    }
    screen.shoot(snapshots, "sidebar-agent-changes");
    screen.act(|window, cx| window.hover("note-title", cx));

    // A folded top-level note counts its notes' changes beside its own
    // count of notes.
    let mut projects = None;
    screen.until("the Projects row", |window, _| {
        let row = window
            .find_all_by_role(Role::TreeItem)
            .into_iter()
            .find(|row| row.label() == Some("Projects"));
        projects = row.and_then(|row| {
            let id = format!("{:?}", row.path().last()?);
            Some(id.split("note-").nth(1)?.split('"').next()?.to_string())
        });
        projects.is_some()
    });
    let projects = projects.unwrap();
    let toggle = format!("toggle-{projects}");
    let badge = format!("agent-change-{projects}");
    screen.act(|window, cx| window.click(toggle.clone(), cx));
    screen.until("the folded count", |window, _| window.try_find(badge.clone()).is_some());
    screen.shoot(snapshots, "sidebar-agent-changes-folded");
    screen.act(|window, cx| window.click(toggle.clone(), cx));
    screen.until("the notes again", |window, _| window.try_find(badge.clone()).is_none());
    screen.click("section-status");
    screen.until("the statuses again", |window, _| {
        window.try_find("scope-todo").is_some()
    });

    // Compacting a selection puts a pill in its place, and clicking the
    // pill opens it in place.
    let section = kb_app::fixture::SYNC_ENGINE
        .split("## Open questions")
        .next()
        .and_then(|before| before.split_once("## Commit flow"))
        .map(|(_, rest)| format!("## Commit flow{}", rest.trim_end()))
        .unwrap();
    screen.send(kb_app::model::Action::Apply(kb_core::ops::Op::Compact {
        note: "Sync engine design".into(),
        summary: Some("Commit flow".into()),
        text: Some(section),
        occurrence: None,
        lines: None,
        span: None,
        body: None,
    }));
    let mut pill = None;
    screen.until("the pill", |window, _| {
        pill = window
            .find_all_by_role(Role::Button)
            .into_iter()
            .filter_map(|e| e.path().last().cloned())
            .find(|id| format!("{id:?}").contains("\"pill-"));
        pill.is_some()
    });
    let pill = pill.unwrap();
    screen.shoot(snapshots, "note-compacted");
    screen.act(|window, cx| window.click(pill.clone(), cx));
    screen.until("the pill to open", |window, _| {
        window
            .try_find(pill.clone())
            .is_some_and(|p| p.expanded() == Some(true))
    });
    screen.shoot(snapshots, "note-compacted-open");
    screen.act(|window, cx| window.click(pill.clone(), cx));
    screen.until("the pill to close", |window, _| {
        window
            .try_find(pill.clone())
            .is_some_and(|p| p.expanded() == Some(false))
    });
    // Compacting the whole note takes that pill inside a new one; both open
    // in place, one inside the other.
    screen.click("compact-note");
    let mut outer = None;
    screen.until("the pill for everything", |window, _| {
        outer = window
            .find_all_by_role(Role::Button)
            .into_iter()
            .filter_map(|e| e.path().last().cloned())
            .find(|id| format!("{id:?}").contains("\"pill-") && *id != pill);
        outer.is_some() && window.try_find(pill.clone()).is_none()
    });
    let outer = outer.unwrap();
    screen.act(|window, cx| window.click(outer.clone(), cx));
    screen.until("the earlier pill inside", |window, _| {
        window.try_find(pill.clone()).is_some()
    });
    // It's at the end of everything compacted, below the fold.
    screen.act(|window, cx| {
        window.scroll(
            "note-scroll",
            gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-2000.))),
            cx,
        )
    });
    screen.until("the earlier pill in view", |window, _| {
        window.try_find(pill.clone()).is_some_and(|p| p.visible())
    });
    screen.act(|window, cx| window.click(pill.clone(), cx));
    screen.until("the earlier pill open", |window, _| {
        window
            .try_find(pill.clone())
            .is_some_and(|p| p.expanded() == Some(true))
    });
    screen.shoot(snapshots, "note-compacted-nested");
    // The note goes back to how it was before either compacting.
    screen.send(kb_app::model::Action::Apply(kb_core::ops::Op::Restore {
        note: "Sync engine design".into(),
        at: "HEAD~2".into(),
    }));
    screen.until("the section back in the note", |window, _| {
        window.try_find(pill.clone()).is_none() && window.try_find("compact-note").is_some()
    });

    screen.click("copy-button");
    screen.until("the copy menu", |window, _| window.try_find("copy-menu").is_some());
    screen.shoot(snapshots, "copy-menu");
    screen.act(|window, cx| window.press("escape", cx));
    screen.until("the copy menu to close", |window, _| {
        window.try_find("copy-menu").is_none()
    });

    screen.click("status-button");
    screen.until("the status menu", |window, _| window.try_find("status-menu").is_some());
    screen.shoot(snapshots, "status-menu");
    screen.act(|window, cx| window.press("escape", cx));
    screen.until("the status menu to close", |window, _| {
        window.try_find("status-menu").is_none()
    });

    // In Source preview a click opens a block's markdown where it was drawn.
    screen.click("view-preview");
    screen.act(|window, cx| window.click("block-2", cx));
    screen.until("the block's field", |window, _| {
        window.try_find("block-editor").is_some()
    });
    screen.shoot(snapshots, "edit-block");
    screen.act(|window, cx| window.press("escape", cx));
    screen.until("the field to close", |window, _| {
        window.try_find("block-editor").is_none()
    });
    screen.click("view-rendered");

    screen.click("search");
    screen.act(|window, cx| window.input("sync", cx));
    screen.until("results", |window, _| {
        window.try_find(("palette-row", 2usize)).is_some()
    });
    screen.shoot(snapshots, "palette");
    screen.act(|window, cx| window.press("escape", cx));

    // The commands run past a page: Page Down scrolls to the ninth, and
    // the pointer, once it moves, picks the row under it.
    screen.click("search");
    screen.act(|window, cx| window.input(">", cx));
    screen.until("the commands", |window, _| window.try_find("palette-count").is_some());
    screen.act(|window, cx| window.press("pagedown", cx));
    screen.until("the ninth command", |window, _| {
        window
            .try_find(("palette-row", 8usize))
            .is_some_and(|r| r.selected() == Some(true))
    });
    screen.shoot(snapshots, "palette-scrolled");
    screen.act(|window, cx| window.hover(("palette-row", 5usize), cx));
    screen.until("the hovered command", |window, _| {
        window
            .try_find(("palette-row", 5usize))
            .is_some_and(|r| r.selected() == Some(true))
    });
    screen.shoot(snapshots, "palette-hover");
    screen.act(|window, cx| window.press("escape", cx));

    screen.click("show-comments");
    screen.until("the comments", |window, _| {
        window.try_find("comments").is_some() && window.try_find("show-resolved").is_some()
    });
    screen.shoot(snapshots, "comments");
    if full {
        screen.act(|window, cx| {
            let text = window.find("text-1").bounds();
            let line = text.origin.y + px(12.);
            window.drag(
                point(text.origin.x + px(4.), line),
                point(text.origin.x + px(330.), line),
                cx,
            )
        });
        screen.until("the selection's toolbar", |window, _| {
            window.try_find("selection-comment").is_some()
        });
        screen.shoot(snapshots, "comment-selection");
        screen.click("selection-comment");
        screen.act(|window, cx| window.input("Is this per vault or per note?", cx));
        screen.until("a new comment", |window, _| window.try_find("new-comment").is_some());
        screen.shoot(snapshots, "comment-new");
        screen.click("cancel-comment");

        // A selection runs across paragraphs, headings and code.
        screen.act(|window, cx| {
            let first = window.find("text-1").bounds();
            let heading = window.find("text-6").bounds();
            window.drag(
                point(first.origin.x + px(1.), first.origin.y + px(12.)),
                point(heading.origin.x + px(90.), heading.center().y),
                cx,
            )
        });
        screen.until("the selection's toolbar", |window, _| {
            window.try_find("selection-compact").is_some()
        });
        screen.shoot(snapshots, "selection-blocks");
        screen.act(|window, cx| {
            let text = window.find("text-1").bounds();
            let at = point(text.origin.x + px(4.), text.origin.y + px(12.));
            window.drag(at, at, cx)
        });
        screen.until("the selection to go", |window, _| {
            window.try_find("selection-compact").is_none()
        });

        // A heading folds the section under it out of sight, and the note
        // stays as it is.
        screen.act(|window, cx| window.hover("text-2", cx));
        screen.until("the chevron", |window, _| {
            window.try_find("fold-heading-2").is_some_and(|c| c.visible())
        });
        screen.click("fold-heading-2");
        screen.until("the fold", |window, _| window.try_find("flowchart-3").is_none());
        screen.shoot(snapshots, "heading-folded");
        screen.click("fold-heading-2");
        screen.until("the section again", |window, _| {
            window.try_find("flowchart-3").is_some()
        });
    }
    screen.click("show-comments");

    screen.click("view-source");
    screen.until("the source", |window, _| window.try_find("source").is_some());
    screen.shoot(snapshots, "source");
    screen.click("view-rendered");

    screen.click("open-history");
    screen.until("the history", |window, _| {
        window.try_find(("diff-line", 1usize)).is_some()
    });
    screen.shoot(snapshots, "history");
    if full {
        screen.click("mode-side");
        screen.until("side by side", |window, _| {
            window.try_find(("diff-pair", 1usize)).is_some()
        });
        screen.shoot(snapshots, "history-side-by-side");
        screen.click("mode-unified");
    }

    screen.click("show-graph");
    screen.until("the graph", |window, _| window.try_find("graph-card").is_some());
    screen.shoot(snapshots, "graph");
    if full {
        screen.click("filter-tag");
        screen.until("the tags", |window, _| window.try_find("filter-tag-menu").is_some());
        screen.shoot(snapshots, "graph-tags");
        screen.act(|window, cx| {
            let architecture = (0..20usize)
                .find(|i| {
                    window
                        .try_find(("filter-tag-choice", *i))
                        .is_some_and(|c| c.label().is_some_and(|l| l == "#architecture"))
                })
                .expect("an #architecture choice");
            window.click(("filter-tag-choice", architecture), cx)
        });
        screen.until("the tagged graph", |window, _| {
            window.try_find("filter-tag-menu").is_none()
        });
        screen.shoot(snapshots, "graph-architecture");
    }

    screen.click("scope-all");
    screen.until("the board", |window, _| window.try_find("board").is_some());
    screen.shoot(snapshots, "board");

    screen.click("layout-table");
    screen.until("the table", |window, _| window.try_find("board-table").is_some());
    screen.shoot(snapshots, "table");

    // The same notes as their tree, with each branch's progress and the
    // agents' changes counted beside the fold arrows.
    screen.click("layout-outline");
    screen.until("the outline", |window, _| window.try_find("outline").is_some());
    screen.shoot(snapshots, "outline");
    screen.click("layout-board");
    screen.until("the board again", |window, _| window.try_find("outline").is_none());

    // A note with files attached: a diff, a screenshot and a log.
    screen.click("search");
    screen.act(|window, cx| window.input("Conflict resolution", cx));
    screen.until("the spike", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .and_then(|r| r.label().map(|l| l.contains("Conflict resolution spike")))
            .unwrap_or(false)
    });
    screen.act(|window, cx| window.press("enter", cx));
    screen.until("the attachments", |window, _| {
        window.try_find("figure-frontmatter-merge.diff").is_some()
            && window.try_find("picture-conflict-banner.png").is_some()
            && window.try_find("attachment-2").is_some()
    });
    screen.shoot(snapshots, "attachments");
    if full {
        screen.click("diff-split-frontmatter-merge.diff");
        screen.click("attachment-1");
        screen.until("the split diff", |window, _| {
            window
                .try_find("attachment-1")
                .is_some_and(|row| row.selected() == Some(true))
                && window.try_find("remove-attachment-1").is_some()
        });
        screen.shoot(snapshots, "attachments-split");
    }

    // A web link: "Add URL…" reads a pull request by repo and number, and
    // the inspector lists it with a button to open it.
    screen.click("add-url");
    screen.until("the URL picker", |window, _| window.try_find("palette-pick").is_some());
    screen.act(|window, cx| window.input("https://github.com/uhvesta/knowledge-base/pull/151", cx));
    screen.until("the pull request", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .is_some_and(|r| r.label() == Some("uhvesta/knowledge-base #151"))
    });
    screen.shoot(snapshots, "attach-url");
    screen.act(|window, cx| window.press("enter", cx));
    screen.until("the new link", |window, _| {
        window.try_find("palette").is_none()
            && window
                .try_find("attachment-4")
                .is_some_and(|r| r.label() == Some("uhvesta/knowledge-base #151"))
    });
    screen.click("attachment-4");
    screen.until("the link's buttons", |window, _| {
        window.try_find("open-attachment-4").is_some()
    });
    screen.shoot(snapshots, "attachment-link");
    screen.click("remove-attachment-4");
    screen.until("the link to go", |window, _| window.try_find("attachment-4").is_none());

    // The tree and free links: the parent and a labelled link, picked from
    // the inspector.
    screen.click("change-parent");
    screen.until("the parent picker", |window, _| {
        window.try_find("palette-pick").is_some()
    });
    screen.act(|window, cx| window.input("proj", cx));
    screen.until("Projects", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .is_some_and(|r| r.label() == Some("Projects"))
    });
    screen.shoot(snapshots, "pick-parent");
    screen.act(|window, cx| window.press("escape", cx));
    screen.until("the picker to close", |window, _| {
        window.try_find("palette-pick").is_none()
    });
    if full {
        screen.click("add-link");
        screen.until("the link picker", |window, _| window.try_find("palette-pick").is_some());
        screen.act(|window, cx| window.input("depends on: git", cx));
        screen.until("Git primer", |window, _| {
            window
                .try_find(("palette-row", 0usize))
                .is_some_and(|r| r.label() == Some("Git primer"))
        });
        screen.shoot(snapshots, "pick-link");
        screen.act(|window, cx| window.press("enter", cx));
        screen.until("the new link", |window, _| {
            window.try_find("palette-pick").is_none()
                && (0..6usize).any(|n| {
                    window
                        .try_find(gpui_kit::SharedString::from(format!("link-{n}")))
                        .is_some_and(|l| l.label() == Some("depends on · Git primer"))
                })
        });
        screen.click("show-graph");
        screen.until("the graph", |window, _| window.try_find("graph-card").is_some());
        // Every tag again, around the spike.
        screen.click("filter-tag");
        screen.until("the tags", |window, _| window.try_find("filter-tag-menu").is_some());
        screen.act(|window, cx| {
            let any = (0..20usize)
                .find(|i| {
                    window
                        .try_find(("filter-tag-choice", *i))
                        .is_some_and(|c| c.label().is_some_and(|l| !l.starts_with('#')))
                })
                .expect("a choice for every tag");
            window.click(("filter-tag-choice", any), cx)
        });
        screen.until("the menu to close", |window, _| {
            window.try_find("filter-tag-menu").is_none()
        });
        screen.click("graph-local");
        screen.until("the local graph", |window, _| {
            window
                .try_find("graph-count")
                .is_some_and(|c| c.label().is_some_and(|l| !l.starts_with("15 of")))
        });
        screen.shoot(snapshots, "graph-labelled-links");
    }

    // The pull request the fix went up in, as a diff to review, from the
    // vault's cache: highlighted by each file's language.
    screen.click("search");
    screen.act(|window, cx| window.input("Conflict resolution", cx));
    screen.until("the spike", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .and_then(|r| r.label().map(|l| l.contains("Conflict resolution spike")))
            .unwrap_or(false)
    });
    screen.act(|window, cx| window.press("enter", cx));
    screen.until("the pull request", |window, _| {
        window.try_find("attachment-3").is_some()
    });
    screen.click("attachment-3");
    screen.until("its review button", |window, _| {
        window.try_find("review-attachment-3").is_some()
    });
    screen.click("review-attachment-3");
    screen.until("the pull request's diff", |window, _| {
        gutter(window, "Modified", 21).is_some() && gutter(window, "Modified", 45).is_some()
    });
    screen.shoot(snapshots, "review");
    if full {
        // Lines picked on the new side start a comment, shown under them.
        let (from, to) = gutter_points(screen, 22, 23);
        screen.act(|window, cx| window.drag(from, to, cx));
        let add = screen.act_with(|window, _| {
            (0..200usize)
                .flat_map(|ix| window.find_all(("add-annotation", ix)))
                .filter(|e| e.label() == Some("Add annotation to line 23"))
                .min_by_key(|e| f32::from((e.bounds().center().y - to.y).abs()) as i64)
                .map(|e| e.bounds().center())
                .expect("the add button")
        });
        screen.act(|window, cx| window.drag(add, add, cx));
        screen.until("the new comment", |window, _| {
            window.try_find("comment-input").is_some()
        });
        screen.act(|window, cx| {
            window.input("Whose order wins when both sides add items?", cx);
            window.press("enter", cx);
        });
        let workspace = screen.workspace.clone();
        screen.until("the inline thread", |window, cx| {
            let id = workspace.read(cx).read(|state| {
                state
                    .open_detail()
                    .and_then(|d| d.threads.iter().find(|t| t.code.is_some()))
                    .map(|t| t.id.clone())
            });
            window.try_find("comment-input").is_none()
                && id.is_some_and(|id| {
                    window
                        .try_find(gpui_kit::SharedString::from(format!("inline-thread-{id}")))
                        .is_some()
                })
        });
        screen.shoot(snapshots, "review-comment");
        screen.click("review-split");
        screen.until("the split diff", |window, _| {
            window
                .try_find("review-split")
                .is_some_and(|b| b.selected() == Some(true))
                && gutter(window, "Original", 41).is_some()
        });
        screen.shoot(snapshots, "review-split");

        // Edits made in the app, one of them undone and edited over: the
        // history shows them as a tree, beside the versions.
        open_note(screen, "Sync engine design");
        screen.click("view-preview");
        screen.until("source preview", |window, _| window.try_find("note-end").is_some());
        let undo = if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" };
        tick(screen, "push interval");
        let first = tick(screen, "Merge frontmatter") - 1;
        screen.act(|window, cx| window.press(undo, cx));
        let workspace = screen.workspace.clone();
        screen.until("the undo", |_, cx| {
            workspace.read(cx).read(|s| {
                tree(s).is_some_and(|t| {
                    t.current == first && s.open_detail().is_some_and(|d| d.source == t.nodes[first].text)
                })
            })
        });
        let last = tick(screen, "gitoxide");
        screen.click("show-history");
        screen.until("the edits", |window, _| {
            window.try_find(("edit", last)).is_some() && window.try_find(("diff-line", 1usize)).is_some()
        });
        screen.shoot(snapshots, "history-edits");

        // The note's to-do list sits at the top of the note.
        open_note(screen, "Sync engine design");
        screen.click("view-rendered");
        screen.click("add-todo");
        screen.until("the to-do field", |window, _| window.try_find("todo-input").is_some());
        screen.act(|window, cx| {
            window.input("Write the migration", cx);
            window.press("enter", cx);
        });
        screen.until("the to-do", |window, _| window.try_find("todo-0").is_some());
        screen.act(|window, cx| {
            window.input("Ask about battery", cx);
            window.press("enter", cx);
        });
        screen.until("the second to-do", |window, _| window.try_find("todo-1").is_some());
        screen.click("todo-0");
        screen.until("the tick", |window, _| window.find("todo-0").checked() == Some(true));
        screen.shoot(snapshots, "todo-top");

        // Finished ones squash into one pill at the top of the list.
        screen.click("compact-todos");
        screen.until("the pill", |window, _| {
            window.try_find("compact-todos").is_none() && window.try_find("todo-1").is_none()
        });
        screen.shoot(snapshots, "todo-compacted");
    }
}

/// Opens a note by its title from the palette.
fn open_note(screen: &mut Screen, title: &'static str) {
    screen.click("search");
    screen.act(|window, cx| window.input(title, cx));
    screen.until("the note in the palette", |window, _| {
        window
            .try_find(("palette-row", 0usize))
            .and_then(|r| r.label().map(|l| l.contains(title)))
            .unwrap_or(false)
    });
    screen.act(|window, cx| window.press("enter", cx));
    screen.until("the note", |window, _| {
        window.try_find("note-title").is_some_and(|t| t.label() == Some(title))
    });
}

/// The open note's edit tree.
fn tree(state: &kb_app::model::State) -> Option<&kb_app::edits::EditTree> {
    state.edits.get(&state.open_detail()?.view.note.id)
}

/// Ticks the task with these words in source preview, and waits for the
/// edit tree to take the edit: its node's index.
fn tick(screen: &mut Screen, words: &str) -> usize {
    let workspace = screen.workspace.clone();
    let node = screen
        .cx
        .update(|cx| workspace.read(cx).read(|s| tree(s).map_or(0, |t| t.nodes.len())));
    screen.act(|window, cx| {
        let task = (0..200usize)
            .map(|line| gpui_kit::SharedString::from(format!("task-{line}")))
            .find(|id| {
                window
                    .try_find(id.clone())
                    .and_then(|t| t.label().map(|l| l.contains(words)))
                    .unwrap_or(false)
            })
            .expect("the task");
        window.click(task, cx)
    });
    screen.until("the edit", |_, cx| {
        workspace.read(cx).read(|s| {
            tree(s)
                .is_some_and(|t| t.current == node && s.open_detail().is_some_and(|d| d.source == t.nodes[node].text))
        })
    });
    node
}

/// The line-number cell of `line` on one side of the review's diff.
fn gutter(window: &Window, side: &str, line: usize) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
    let wanted = format!("Select {side} line {line}");
    (0..300usize)
        .flat_map(|ix| window.find_all(("line", ix)))
        .find(|e| e.label() == Some(wanted.as_str()))
        .map(|e| e.bounds())
}

fn gutter_points(
    screen: &mut Screen,
    from: usize,
    to: usize,
) -> (gpui_kit::Point<gpui_kit::Pixels>, gpui_kit::Point<gpui_kit::Pixels>) {
    screen.act_with(|window, _| {
        (
            gutter(window, "Modified", from).unwrap().center(),
            gutter(window, "Modified", to).unwrap().center(),
        )
    })
}

/// Gives the notes fixed file times a second apart, in the order they were
/// written, so each card's "Edited" line and the order of recent notes are the
/// same every run.
fn settle(root: &Path) {
    fn notes(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            if path.is_dir() {
                notes(&path, out);
            } else if path.extension().is_some_and(|e| e == "md") {
                out.push(path);
            }
        }
    }
    let mut found = Vec::new();
    notes(root, &mut found);
    let mut found: Vec<_> = found
        .into_iter()
        .map(|p| (std::fs::metadata(&p).unwrap().modified().unwrap(), p))
        .collect();
    found.sort();
    let start = std::time::SystemTime::from(kb_core::clock::now());
    for (i, (_, path)) in found.iter().enumerate() {
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(start + std::time::Duration::from_secs(i as u64))
            .unwrap();
    }
}

/// Writes a reference image with the PNG encoder's best compression, since the
/// references live in the repository.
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

/// The Memory sheet over two vaults, one of them pushed to a remote, with
/// two agents on the computer: its menus, and what turning history on asks.
fn memory(cx: &mut HeadlessAppContext, snapshots: &mut Snapshots, runtime: &tokio::runtime::Runtime) {
    use kb_app::model::Action;
    use kb_core::global::{Global, Location};
    use kb_core::layers::Layer;

    let folder = tempfile::tempdir().unwrap();
    let home = folder.path().canonicalize().unwrap();
    let (notes, work) = (home.join("Notes"), home.join("Documents").join("Work"));
    let jeff = || Actor::Human("jeff".into());
    for root in [&notes, &work] {
        std::fs::create_dir_all(root).unwrap();
        kb_core::Vault::init(root, jeff()).unwrap();
    }
    let remote = std::process::Command::new("git")
        .args(["remote", "add", "origin", "git@github.com:acme/work-notes.git"])
        .current_dir(&work)
        .status()
        .unwrap();
    assert!(remote.success());
    let vault = kb_core::Vault::open(&notes, jeff()).unwrap();
    vault
        .create(kb_core::NewNote {
            title: "Ideas".into(),
            ..Default::default()
        })
        .unwrap();
    for tool in [".claude", ".codex", ".copilot"] {
        std::fs::create_dir(home.join(tool)).unwrap();
    }
    let agents = kb_core::skills::Home {
        dir: home.clone(),
        commands: Some(Vec::new()),
    };
    kb_core::skills::install_at(
        &agents,
        &[kb_core::skills::Agent::Claude, kb_core::skills::Agent::Codex],
        false,
        false,
    )
    .unwrap();
    // As Claude Code writes it once the plugin is on.
    std::fs::write(
        home.join(".claude/plugins/installed_plugins.json"),
        r#"{"plugins": {"knowledge-base@knowledge-base": []}}"#,
    )
    .unwrap();
    // And Codex once it's added.
    std::fs::write(
        home.join(".codex/config.toml"),
        "[plugins.\"knowledge-base@knowledge-base\"]\nenabled = true\n",
    )
    .unwrap();
    let store = home.join("store");
    {
        let global = Global::in_dir(&store).unwrap();
        global.add(&notes, Some("Notes")).unwrap();
        global.add(&work, Some("Work")).unwrap();
        global.set_default(Some("Notes")).unwrap();
        let here = Location::Folder { root: notes.clone() };
        global.switch(&here, Layer::Lessons, true).unwrap();
        let to = Location::Folder { root: work.clone() };
        global.save_to(Some(&home.join("work")), Some(&to)).unwrap();
    }
    let backend = Arc::new(
        LocalBackend::new(notes, jeff())
            .with_store(store)
            .with_skills_home(agents),
    );
    let (window, workspace) = open(cx, backend, runtime);
    let mut screen = Screen {
        cx,
        window,
        workspace,
        prefix: "desktop",
    };
    screen.until("the note", |window, _| window.try_find("note-title").is_some());
    screen.send(Action::OpenPalette);
    screen.send(Action::PaletteQuery(">memory".into()));
    screen.until("the commands", |window, _| window.try_find("palette").is_some());
    screen.shoot(snapshots, "memory-palette");
    screen.send(Action::ClosePalette);

    screen.send(Action::OpenMemory(false));
    screen.until("the switches", |window, _| window.try_find("memory-history").is_some());
    screen.shoot(snapshots, "memory");

    // Turning history on says where the records stay, or go.
    screen.click("memory-history");
    screen.until("the question", |window, _| window.try_find("memory-turn-on").is_some());
    screen.shoot(snapshots, "memory-turn-on");
    screen.click("memory-confirm");
    screen.until("history on", |window, _| {
        window
            .try_find("memory-history-state")
            .is_some_and(|s| s.label() != Some("Off"))
    });
    screen.click("memory-speak");
    screen.until("speaking up on", |window, _| {
        window
            .try_find("memory-speak-state")
            .is_some_and(|s| s.label() == Some("On"))
    });
    screen.click("memory-folder-0");
    screen.until("the vaults", |window, _| window.try_find("memory-menu").is_some());
    screen.shoot(snapshots, "memory-save-to");
    screen.act(|window, cx| window.press("escape", cx));
    screen.until("the menu shut", |window, _| window.try_find("memory-menu").is_none());

    screen.click("memory-vault");
    screen.until("the vaults", |window, _| window.try_find("memory-vault-1").is_some());
    screen.click("memory-vault-1");
    screen.until("the other vault", |window, _| {
        window
            .try_find("memory-history-state")
            .is_some_and(|s| s.label() == Some("Off"))
    });
    screen.click("memory-history");
    screen.until("the question", |window, _| window.try_find("memory-where").is_some());
    screen.shoot(snapshots, "memory-turn-on-remote");
    // Escape answers no, then closes the sheet.
    screen.act(|window, cx| window.press("escape", cx));
    screen.until("the sheet", |window, _| window.try_find("memory-done").is_some());
    screen.act(|window, cx| window.press("escape", cx));
    screen.until("the note alone", |window, _| window.try_find("memory").is_none());
}

#[test]
fn screens_match_their_snapshots() {
    pin_fonts();
    pin_git_config();
    // The fixture's commits, ids and "Today 09:53" are the same every run.
    kb_core::clock::freeze("2026-12-14T09:53:00Z".parse().unwrap());
    let mut snapshots = Snapshots::new();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();

    // The desktop app, on the vault's files.
    {
        let folder = tempfile::tempdir().unwrap();
        let vault = folder.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        kb_app::fixture::fill(&vault);
        age_agent_changes(&vault);
        settle(&vault);
        let mut cx = context();
        let backend = Arc::new(LocalBackend::new(vault, Actor::Human("jeff".into())));
        let (window, workspace) = open(&mut cx, backend, &runtime);
        let mut screen = Screen {
            cx: &mut cx,
            window,
            workspace: workspace.clone(),
            prefix: "desktop",
        };
        walk(&mut screen, &mut snapshots, true);

        // A file that can't be read is named above the notes, which stay.
        std::fs::write(
            folder.path().join("vault/standup.md"),
            "---\ntitle: Standup: notes for Tuesday\n---\n",
        )
        .unwrap();
        workspace.update(&mut *screen.cx, |w, cx| w.send(kb_app::model::Action::VaultChanged, cx));
        screen.until("the unreadable note", |window, _| {
            window.try_find("unreadable").is_some()
        });
        screen.shoot(&mut snapshots, "unreadable");

        let welcome: AnyWindowHandle = cx
            .open_window(size(px(560.), px(400.)), |window, cx| {
                let welcome = cx.new(|_| ui::welcome::Welcome::new(Actor::Human("jeff".into()), |_, _, _| {}));
                cx.new(|cx| gpui_kit::base::Root::new(welcome, window, cx))
            })
            .unwrap()
            .into();
        let mut screen = Screen {
            cx: &mut cx,
            window: welcome,
            workspace: workspace.clone(),
            prefix: "desktop",
        };
        screen.shoot(&mut snapshots, "welcome");

        // The same window once this computer knows some vaults, as from
        // File › Open Vault. The folders are under the home folder, so
        // they read the same on any machine.
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/home/jeff".into()));
        let known = vec![
            ("notes".to_string(), home.join("Notes")),
            ("work".to_string(), home.join("Documents").join("work")),
            ("homelab".to_string(), home.join("src").join("homelab").join("docs")),
        ];
        let welcome: AnyWindowHandle = cx
            .open_window(size(px(560.), px(560.)), |window, cx| {
                let welcome =
                    cx.new(|_| ui::welcome::Welcome::new(Actor::Human("jeff".into()), |_, _, _| {}).with_vaults(known));
                cx.new(|cx| gpui_kit::base::Root::new(welcome, window, cx))
            })
            .unwrap()
            .into();
        let mut screen = Screen {
            cx: &mut cx,
            window: welcome,
            workspace,
            prefix: "desktop",
        };
        screen.shoot(&mut snapshots, "welcome-vaults");
    }

    // The web app, through kb serve's API.
    {
        let folder = tempfile::tempdir().unwrap();
        let vault = folder.path().join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        kb_app::fixture::fill(&vault);
        age_agent_changes(&vault);
        settle(&vault);
        let router = {
            let _inside = runtime.enter();
            kb_server::app(&Options {
                vault: vault.clone(),
                addr: "127.0.0.1:0".parse().unwrap(),
                token: TOKEN.into(),
                user: "jeff".into(),
                web: WebAssets::Dir(PathBuf::from("/nonexistent")),
                cli: None,
            })
            .unwrap()
        };
        let mut cx = context();
        let backend = Arc::new(RemoteBackend::new(Fetch { router }));
        let (window, workspace) = open(&mut cx, backend, &runtime);
        let mut screen = Screen {
            cx: &mut cx,
            window,
            workspace,
            prefix: "web",
        };
        walk(&mut screen, &mut snapshots, false);
    }

    // Last, since a note it makes would move the ids the screens above show.
    memory(&mut context(), &mut snapshots, &runtime);
    snapshots.finish();
}
