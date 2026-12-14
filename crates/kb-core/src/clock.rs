//! The time and the ids that changes are stamped with.
//!
//! Normally the computer's clock and random ULIDs. Snapshot tests and
//! screenshots freeze both, so commits, history and the screens that show
//! them come out the same on every run.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};

static FROZEN: OnceLock<Timestamp> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// Stops the clock at `at` for the rest of the process, in UTC, and makes
/// ids count up from it. For tests and screenshots only.
pub fn freeze(at: Timestamp) {
    let _ = FROZEN.set(at);
}

/// Whether [`freeze`] has been called.
pub fn is_frozen() -> bool {
    FROZEN.get().is_some()
}

/// Now.
pub fn now() -> Timestamp {
    FROZEN.get().copied().unwrap_or_else(Timestamp::now)
}

/// Now in the computer's time zone, or in UTC when frozen.
pub fn zoned_now() -> Zoned {
    now().to_zoned(time_zone())
}

/// The computer's time zone, or UTC when frozen.
pub fn time_zone() -> TimeZone {
    if is_frozen() { TimeZone::UTC } else { TimeZone::system() }
}

/// A new ULID: random, or counting up when frozen.
pub fn new_id() -> String {
    match FROZEN.get() {
        Some(at) => {
            let n = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let ms = u64::try_from(at.as_millisecond()).unwrap_or(0) + n;
            ulid::Ulid::from_parts(ms, u128::from(n)).to_string()
        }
        None => ulid::Ulid::new().to_string(),
    }
}
