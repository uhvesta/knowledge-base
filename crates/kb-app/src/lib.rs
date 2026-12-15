//! Knowledge Base's app: one GPUI window over a vault, with its state kept
//! in a tca-rust store.

pub mod assets;
pub mod backend;
pub mod diff;
pub mod edits;
#[doc(hidden)]
pub mod fixture;
pub mod fonts;
pub mod format;
pub mod graph;
#[cfg(not(target_family = "wasm"))]
pub mod launch;
#[cfg(not(target_family = "wasm"))]
pub mod local;
pub mod markdown;
pub mod model;
pub mod remote;
pub mod syntax;
pub mod theme;
pub mod ui;
#[cfg(not(target_family = "wasm"))]
pub mod watch;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

static MAC_KEYS: AtomicBool = AtomicBool::new(cfg!(target_os = "macos"));

/// Whether shortcuts use ⌘ rather than Ctrl. On the desktop that's macOS;
/// in the browser the page decides from the visitor's system, before the
/// keys are bound.
pub fn mac_keys() -> bool {
    MAC_KEYS.load(Ordering::Relaxed)
}

pub fn use_mac_keys(mac: bool) {
    MAC_KEYS.store(mac, Ordering::Relaxed);
}

/// Starts the futures the app's store runs its effects as: on a tokio
/// runtime on the desktop, on the browser's event loop on the web.
pub type Spawner = Arc<dyn Fn(tca::BoxFuture<()>) + Send + Sync>;

/// Runs effects on `runtime`.
#[cfg(not(target_family = "wasm"))]
pub fn spawn_on(runtime: &tokio::runtime::Handle) -> Spawner {
    let runtime = runtime.clone();
    Arc::new(move |future| {
        runtime.spawn(future);
    })
}
