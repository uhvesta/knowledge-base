//! Running git. rb keeps no git of its own: every clone, fetch and
//! checkout is the `git` on PATH, so it behaves the way the person's git
//! does, with their credentials and their config.

use std::path::Path;
use std::process::{Command, Stdio};

use crate::Error;

/// Set when nobody is at a terminal, so git fails instead of asking for a
/// password.
pub static NO_PROMPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Runs git in `dir` and returns what it printed, without the last newline.
pub fn run(dir: &Path, args: &[&str]) -> Result<String, Error> {
    let out = output(dir, args)?;
    Ok(String::from_utf8_lossy(&out).trim_end_matches('\n').to_string())
}

/// Runs git in `dir` and returns its output as bytes.
pub fn output(dir: &Path, args: &[&str]) -> Result<Vec<u8>, Error> {
    let out = command(dir, args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::new(format!("Couldn't run git: {e}. rb needs git on PATH.")))?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(Error::new(format!("git {} failed: {said}", args.join(" "))));
    }
    Ok(out.stdout)
}

/// Runs git in `dir` with its progress shown, for the slow steps of a
/// checkout. Its output goes to stderr, so stdout keeps only rb's answer.
pub fn loud(dir: &Path, args: &[&str]) -> Result<(), Error> {
    let status = command(dir, args)
        .stdin(Stdio::null())
        .stdout(Stdio::from(std::io::stderr()))
        .status()
        .map_err(|e| Error::new(format!("Couldn't run git: {e}. rb needs git on PATH.")))?;
    if !status.success() {
        return Err(Error::new(format!("git {} failed.", args.join(" "))));
    }
    Ok(())
}

/// Whether git succeeds, for questions like "does this ref exist".
pub fn ok(dir: &Path, args: &[&str]) -> bool {
    command(dir, args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command.current_dir(dir).args(["-c", "core.quotepath=off"]).args(args);
    // An editor or an agent has no terminal to type a password into.
    if NO_PROMPT.load(std::sync::atomic::Ordering::Relaxed) || std::env::var_os("RB_NO_PROMPT").is_some() {
        command.env("GIT_TERMINAL_PROMPT", "0");
    }
    command
}

/// Splits git's `-z` output into its fields.
pub fn fields(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|b| *b == 0)
        .filter(|f| !f.is_empty())
        .map(|f| String::from_utf8_lossy(f).into_owned())
        .collect()
}
