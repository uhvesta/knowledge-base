//! Printing results as text or JSON.

use std::io::Write;

use serde::Serialize;

use crate::run::CliError;

pub(crate) fn json<T: Serialize + ?Sized>(value: &T) {
    let mut out = std::io::stdout().lock();
    // A closed pipe (such as `kb ls | head`) isn't an error worth reporting.
    let _ = serde_json::to_writer_pretty(&mut out, value);
    let _ = writeln!(out);
}

pub(crate) fn line(text: impl std::fmt::Display) {
    let _ = writeln!(std::io::stdout().lock(), "{text}");
}

/// Prints an error to stderr: `{"error": {...}}` with --json, else a line.
pub(crate) fn error(err: &CliError, as_json: bool) {
    let mut out = std::io::stderr().lock();
    if as_json {
        let body = serde_json::json!({ "error": {
            "code": err.code(),
            "message": err.to_string(),
            "candidates": err.candidates(),
        }});
        let _ = serde_json::to_writer_pretty(&mut out, &body);
        let _ = writeln!(out);
    } else {
        let _ = writeln!(out, "kb: {err}");
    }
}
