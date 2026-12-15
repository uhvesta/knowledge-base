//! Printing results as text or JSON.
//!
//! Everything goes through here, so a command run for another computer
//! (see `remote`) can be caught and sent back instead of printed.

use std::cell::RefCell;
use std::io::Write;

use serde::Serialize;

use crate::run::CliError;

/// What a caught command printed.
#[derive(Debug, Default)]
pub(crate) struct Caught {
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

thread_local! {
    static CATCH: RefCell<Option<Caught>> = const { RefCell::new(None) };
}

/// Runs `f`, keeping what it prints instead of printing it.
pub(crate) fn catch<T>(f: impl FnOnce() -> T) -> (T, Caught) {
    CATCH.with(|c| *c.borrow_mut() = Some(Caught::default()));
    let value = f();
    let caught = CATCH.with(|c| c.borrow_mut().take()).unwrap_or_default();
    (value, caught)
}

fn write_out(bytes: &[u8]) {
    let caught = CATCH.with(|c| match c.borrow_mut().as_mut() {
        Some(caught) => {
            caught.stdout.extend_from_slice(bytes);
            true
        }
        None => false,
    });
    if !caught {
        // A closed pipe (such as `kb ls | head`) isn't an error worth reporting.
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(bytes);
        let _ = out.flush();
    }
}

fn write_err(bytes: &[u8]) {
    let caught = CATCH.with(|c| match c.borrow_mut().as_mut() {
        Some(caught) => {
            caught.stderr.extend_from_slice(bytes);
            true
        }
        None => false,
    });
    if !caught {
        let _ = std::io::stderr().lock().write_all(bytes);
    }
}

pub(crate) fn json<T: Serialize + ?Sized>(value: &T) {
    let mut text = serde_json::to_vec_pretty(value).unwrap_or_default();
    text.push(b'\n');
    write_out(&text);
}

pub(crate) fn line(text: impl std::fmt::Display) {
    write_out(format!("{text}\n").as_bytes());
}

/// Text as it is, with no newline added.
pub(crate) fn text(text: impl std::fmt::Display) {
    write_out(text.to_string().as_bytes());
}

/// A file's bytes, as they are.
pub(crate) fn bytes(bytes: &[u8]) {
    write_out(bytes);
}

/// A warning on stderr.
pub(crate) fn warn(text: impl std::fmt::Display) {
    write_err(format!("{text}\n").as_bytes());
}

/// Prints an error to stderr: `{"error": {...}}` with --json, else a line.
pub(crate) fn error(err: &CliError, as_json: bool) {
    if let CliError::Exit(_) = err {
        // Another computer printed it already.
        return;
    }
    if as_json {
        let body = serde_json::json!({ "error": {
            "code": err.code(),
            "message": err.to_string(),
            "candidates": err.candidates(),
        }});
        let mut text = serde_json::to_vec_pretty(&body).unwrap_or_default();
        text.push(b'\n');
        write_err(&text);
    } else {
        write_err(format!("kb: {err}\n").as_bytes());
    }
}
