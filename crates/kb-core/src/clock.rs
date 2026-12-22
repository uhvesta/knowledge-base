//! The time and the ids that changes are stamped with.
//!
//! Normally the computer's clock and random ULIDs. Snapshot tests and
//! screenshots freeze both, so commits, history and the screens that show
//! them come out the same on every run.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use jiff::Zoned;
use jiff::tz::TimeZone;
pub use jiff::{SignedDuration, Timestamp};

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

/// A file's modified time as the screens show it. When frozen, a time
/// set by the screenshots (at most an hour past the frozen now) is kept,
/// and a file written while they're taken, which has the real time, reads
/// as two days after the frozen now, in the order the files were written,
/// so the screens come out the same whatever day they're taken.
pub fn as_shown(at: Timestamp) -> Timestamp {
    static FIRST: OnceLock<Timestamp> = OnceLock::new();
    let Some(frozen) = FROZEN.get().copied() else {
        return at;
    };
    if at <= frozen + jiff::SignedDuration::from_hours(1) {
        return at;
    }
    let first = *FIRST.get_or_init(|| at);
    let since = at
        .duration_since(first)
        .clamp(jiff::SignedDuration::ZERO, jiff::SignedDuration::from_hours(10));
    frozen + jiff::SignedDuration::from_hours(48) + since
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
