//! The `rb web` Workbase starts for itself: `rb web --port 0 --no-open
//! --lifeline --json`, which picks a free port, says it, and stops when
//! Workbase does, since Workbase holds its input open.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

pub struct Host {
    child: Child,
    pub url: String,
}

impl Host {
    /// Starts `rb web` with `rb`, or the `rb` on `PATH` or in Homebrew's
    /// folders. The editor rb web
    /// draws in the browser isn't needed here, so an rb built without it
    /// serves its earlier page, whose API is the same.
    pub fn start(rb: Option<PathBuf>) -> Result<Host, String> {
        let program = rb
            .or_else(|| wb_core::program::find("rb"))
            .unwrap_or_else(|| PathBuf::from("rb"));
        match Self::run(&program, false) {
            Err(message) if message.contains("without the new editor") => Self::run(&program, true),
            other => other,
        }
    }

    fn run(program: &PathBuf, classic: bool) -> Result<Host, String> {
        let mut command = Command::new(program);
        command.args(["web", "--port", "0", "--no-open", "--lifeline", "--json"]);
        if classic {
            command.arg("--classic");
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                format!(
                    "Couldn't start `{} web` ({e}). Install rb (`brew install uhvesta/tap/rb`), or start Workbase \
                     with --rb-url for an rb web that's already running, or --no-reviews.",
                    program.display()
                )
            })?;
        let stdout = child.stdout.take().ok_or("rb web's output wasn't there.")?;
        let mut first = String::new();
        let _ = BufReader::new(stdout).read_line(&mut first);
        let said: serde_json::Value = serde_json::from_str(first.trim()).unwrap_or_default();
        match said["port"].as_u64() {
            Some(port) => Ok(Host {
                child,
                url: format!("http://127.0.0.1:{port}"),
            }),
            None => {
                let mut error = String::new();
                if let Some(stderr) = child.stderr.take() {
                    let _ = BufReader::new(stderr).read_line(&mut error);
                }
                let _ = child.kill();
                Err(format!(
                    "rb web didn't start: {}",
                    error.trim().trim_start_matches("rb: ")
                ))
            }
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
