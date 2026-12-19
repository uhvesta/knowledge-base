//! `workbase`: Knowledge Base's notes and rb's reviews in one window, with
//! Copilot beside them.

// A window, not a console, on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use gpui_kit::*;
use wb_app::part::Part;

/// Knowledge Base's notes and rb's reviews in one window, with a coding
/// agent beside them that can search and write the notes and comment on the
/// reviews. The agent is GitHub Copilot, through the Copilot CLI you have
/// installed and signed in to.
#[derive(Parser, Clone)]
#[command(name = "workbase", version)]
struct Args {
    /// The Knowledge Base vault: a folder. With none, KB_VAULT, the vault
    /// this folder is in, or the one Knowledge Base had open last.
    vault: Option<PathBuf>,
    /// The agent: copilot, or offline, which has no model and only calls
    /// tools when a message says `/tool NAME {json}`.
    #[arg(long, env = "WORKBASE_AGENT")]
    agent: Option<String>,
    /// The model to ask the agent for.
    #[arg(long, env = "WORKBASE_MODEL")]
    model: Option<String>,
    /// The folder the agent works in. The current folder if left out.
    #[arg(long)]
    workdir: Option<PathBuf>,
    /// An rb web that's already running, such as http://127.0.0.1:7420.
    /// Without it, Workbase starts its own.
    #[arg(long, env = "WORKBASE_RB_URL")]
    rb_url: Option<String>,
    /// The rb program, when it isn't `rb` on PATH.
    #[arg(long, env = "WORKBASE_RB")]
    rb: Option<PathBuf>,
    /// Leave the notes out.
    #[arg(long)]
    no_notes: bool,
    /// Leave the reviews out.
    #[arg(long)]
    no_reviews: bool,
    /// A sample vault and review, to look around without your own.
    #[arg(long)]
    demo: bool,
    /// Check that the agent starts (for Copilot: that its CLI is found and
    /// signed in) and that rb web does, print what's ready, and quit.
    #[arg(long)]
    check: bool,
}

actions!(workbase_app, [Quit]);

#[cfg(feature = "notes")]
fn person() -> String {
    ["USER", "USERNAME"]
        .iter()
        .find_map(|key| std::env::var(key).ok())
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "me".into())
}

fn main() {
    let args = Args::parse();
    let agent = args.agent.clone().unwrap_or_else(|| {
        if args.demo {
            "offline"
        } else {
            wb_app::harness::default_name()
        }
        .to_string()
    });
    let harness = match wb_app::harness::pick(&agent) {
        Ok(harness) => harness,
        Err(message) => {
            eprintln!("workbase: {message}");
            std::process::exit(2);
        }
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("workbase")
        .build()
        .expect("couldn't start the app's background threads");
    let handle = runtime.handle().clone();
    let _enter = runtime.enter();
    if args.check {
        std::process::exit(runtime.block_on(check(&args, harness.clone())));
    }
    let demo = args
        .demo
        .then(|| tempdir().expect("couldn't make a folder for the demo vault"));
    let workdir = args
        .workdir
        .clone()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(std::env::temp_dir);

    gpui_kit::application()
        .with_assets(kb_app::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            wb_app::init(cx);
            cx.bind_keys([KeyBinding::new(
                if cfg!(target_os = "macos") { "cmd-q" } else { "ctrl-q" },
                Quit,
                None,
            )]);
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.set_menus([Menu::new("Workbase").items([MenuItem::action("Quit Workbase", Quit)])]);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1480.), px(900.)),
                    cx,
                ))),
                window_min_size: Some(size(px(900.), px(520.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Workbase".into()),
                    ..Default::default()
                }),
                app_id: Some("dev.knowledge-base.workbase".into()),
                ..Default::default()
            };
            let spawn = kb_app::spawn_on(&handle);
            let handle = handle.clone();
            let name = harness.name();
            let harness = harness.clone();
            let workdir = workdir.clone();
            let demo = demo.clone();
            let args = Arc::new(Args { ..args.clone() });
            gpui_kit::open_window(options, cx, move |window, cx| {
                let args = &*args;
                let mut parts: Vec<Box<dyn Part>> = vec![];
                notes(args, demo.as_ref(), &name, &handle, &spawn, window, cx, &mut parts);
                reviews(args, &name, &spawn, window, cx, &mut parts);
                let agent = wb_app::Agent {
                    harness: harness.clone(),
                    model: args.model.clone(),
                    cwd: workdir.clone(),
                };
                let workbase = cx.new(|cx| wb_app::workbase(parts, agent, spawn.clone(), window, cx));
                cx.new(|cx| gpui_kit::base::Root::new(workbase, window, cx))
            })
            .detach_and_log_err(cx);
        });
    drop(runtime);
}

#[cfg(feature = "notes")]
#[allow(clippy::too_many_arguments)]
fn notes(
    args: &Args,
    demo: Option<&PathBuf>,
    agent: &str,
    handle: &tokio::runtime::Handle,
    spawn: &kb_app::Spawner,
    window: &mut Window,
    cx: &mut App,
    parts: &mut Vec<Box<dyn Part>>,
) {
    if args.no_notes {
        return;
    }
    let root = match demo {
        Some(folder) => {
            let root = folder.join("vault");
            std::fs::create_dir_all(&root).ok();
            kb_app::fixture::fill(&root);
            Some(root)
        }
        None => kb_app::launch::pick(
            args.vault.clone(),
            std::env::var_os("KB_VAULT").map(PathBuf::from),
            std::env::current_dir().ok(),
        ),
    };
    let Some(root) = root else {
        eprintln!("workbase: no vault to open; name its folder, or set KB_VAULT. The notes are left out.");
        return;
    };
    let root = match kb_app::launch::open_or_make(&root, kb_core::Actor::Human(person())) {
        Ok(root) => root,
        Err(message) => {
            eprintln!("workbase: {message}. The notes are left out.");
            return;
        }
    };
    kb_app::launch::remember(&root);
    let part = wb_app::parts::notes::open(
        root,
        kb_core::Actor::Human(person()),
        agent,
        handle,
        spawn.clone(),
        window,
        cx,
    );
    parts.push(Box::new(part));
}

#[cfg(not(feature = "notes"))]
#[allow(clippy::too_many_arguments)]
fn notes(
    _: &Args,
    _: Option<&PathBuf>,
    _: &str,
    _: &tokio::runtime::Handle,
    _: &kb_app::Spawner,
    _: &mut Window,
    _: &mut App,
    _: &mut Vec<Box<dyn Part>>,
) {
}

#[cfg(feature = "reviews")]
fn reviews(
    args: &Args,
    agent: &str,
    spawn: &kb_app::Spawner,
    window: &mut Window,
    cx: &mut App,
    parts: &mut Vec<Box<dyn Part>>,
) {
    use wb_app::parts::reviews::{self, host::Host, http::Http};
    if args.no_reviews {
        return;
    }
    if args.demo {
        let fake: Arc<dyn kb_app::remote::Transport> = Arc::new(rb_app::fixture::Fake::new());
        parts.push(Box::new(reviews::open(
            fake,
            None,
            agent.to_string(),
            spawn.clone(),
            window,
            cx,
        )));
        return;
    }
    let (url, host) = match &args.rb_url {
        Some(url) => (url.clone(), None),
        None => match Host::start(args.rb.clone()) {
            Ok(host) => (host.url.clone(), Some(host)),
            Err(message) => {
                eprintln!("workbase: {message} The reviews are left out.");
                return;
            }
        },
    };
    let http = Http::new(url);
    let (sender, changes) = tokio::sync::mpsc::unbounded_channel();
    let stop = http.listen(sender);
    // rb web stops with the window, and so does listening to it.
    let keep: Box<dyn std::any::Any> = Box::new((host, Stop(stop)));
    let transport: Arc<dyn kb_app::remote::Transport> = Arc::new(http);
    parts.push(Box::new(reviews::open(
        transport,
        Some((keep, changes)),
        agent.to_string(),
        spawn.clone(),
        window,
        cx,
    )));
}

#[cfg(feature = "reviews")]
struct Stop(Arc<std::sync::atomic::AtomicBool>);

#[cfg(feature = "reviews")]
impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(not(feature = "reviews"))]
fn reviews(_: &Args, _: &str, _: &kb_app::Spawner, _: &mut Window, _: &mut App, _: &mut Vec<Box<dyn Part>>) {}

/// `--check`: starts the agent and rb web, says how each went.
async fn check(args: &Args, harness: Arc<dyn wb_core::Harness>) -> i32 {
    let mut failed = false;
    let (events, _heard) = tokio::sync::mpsc::unbounded_channel();
    let setup = wb_core::Setup {
        cwd: std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir()),
        instructions: String::new(),
        tools: wb_core::Toolbox::new(),
        model: args.model.clone(),
        events,
        approver: Arc::new(wb_core::DenyAll),
    };
    match tokio::time::timeout(std::time::Duration::from_secs(60), harness.start(setup)).await {
        Ok(Ok(conversation)) => {
            println!("Agent: {} is ready.", harness.name());
            conversation.close().await;
        }
        Ok(Err(message)) => {
            failed = true;
            println!("Agent: {message}");
        }
        Err(_) => {
            failed = true;
            println!("Agent: {} didn't answer in a minute.", harness.name());
        }
    }
    #[cfg(feature = "reviews")]
    if !args.no_reviews && args.rb_url.is_none() {
        match wb_app::parts::reviews::host::Host::start(args.rb.clone()) {
            Ok(host) => println!("Reviews: rb web started at {}.", host.url),
            Err(message) => {
                failed = true;
                println!("Reviews: {message}");
            }
        }
    }
    i32::from(failed)
}

/// A folder for the demo vault, removed as the app ends.
fn tempdir() -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("workbase-demo-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}
