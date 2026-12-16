//! `kb serve` as a process: it prints a working link and guards the API.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

use serde_json::Value;

/// The folder kb keeps its list of vaults in: never the real one.
fn home() -> &'static std::path::Path {
    static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    HOME.get_or_init(|| tempfile::tempdir().unwrap()).path()
}

fn kb(dir: &std::path::Path) -> Command {
    let mut cmd = Command::new(std::path::absolute(env!("CARGO_BIN_EXE_kb")).unwrap());
    cmd.current_dir(dir)
        .env("HOSTNAME", "test")
        .env("KB_HOME", home())
        .env_remove("KB_AGENT")
        .env_remove("KB_VAULT")
        .env_remove("KB_SERVE_TOKEN");
    cmd
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn http(addr: &str, request: &str) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

#[test]
fn serve_prints_a_link_that_works() {
    let dir = tempfile::tempdir().unwrap();
    assert!(kb(dir.path()).args(["init"]).output().unwrap().status.success());
    assert!(
        kb(dir.path())
            .args(["new", "First note"])
            .output()
            .unwrap()
            .status
            .success()
    );

    let child = kb(dir.path())
        .args(["serve", "--port", "0", "--json", "--user", "jeff"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut running = Running(child);
    let mut stdout = BufReader::new(running.0.stdout.take().unwrap());
    let mut printed = String::new();
    let started: Value = loop {
        // Blocks until the server prints its link, which it does once listening.
        assert!(
            stdout.read_line(&mut printed).unwrap() > 0,
            "kb serve exited before printing its link"
        );
        if let Ok(value) = serde_json::from_str(&printed) {
            break value;
        }
    };
    let token = started["token"].as_str().unwrap();
    assert!(token.len() >= 32);
    let addr = started["address"].as_str().unwrap();
    assert!(started["url"].as_str().unwrap().ends_with(&format!("?token={token}")));

    let denied = http(addr, "GET /api/info HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
    assert!(denied.starts_with("HTTP/1.1 401"), "{denied}");

    let request =
        format!("GET /api/notes HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n");
    let ok = http(addr, &request);
    assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
    assert!(ok.contains("First note"));
}

#[test]
fn serve_refuses_a_bad_host() {
    let dir = tempfile::tempdir().unwrap();
    assert!(kb(dir.path()).args(["init"]).output().unwrap().status.success());
    let out = kb(dir.path())
        .args(["serve", "--host", "not an address", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(4));
    let error: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["code"], "invalid");
}

#[test]
fn serve_needs_a_vault() {
    let dir = tempfile::tempdir().unwrap();
    let out = kb(dir.path())
        .args(["serve", "--port", "0", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

fn json_of(out: &std::process::Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{e}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

/// Stops the vault's background server even when the test fails.
struct Stop<'a>(&'a std::path::Path);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        let _ = kb(self.0).args(["serve", "stop"]).output();
    }
}

#[test]
fn serve_runs_in_the_background_once_per_vault() {
    let dir = tempfile::tempdir().unwrap();
    assert!(kb(dir.path()).args(["init"]).output().unwrap().status.success());
    assert!(
        kb(dir.path())
            .args(["new", "First note"])
            .output()
            .unwrap()
            .status
            .success()
    );

    let out = kb(dir.path())
        .args(["serve", "start", "--port", "0", "--json"])
        .output()
        .unwrap();
    let _stop = Stop(dir.path());
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let started = json_of(&out);
    let addr = started["address"].as_str().unwrap().to_string();
    let token = started["token"].as_str().unwrap().to_string();

    // It answers, from its own process, after the command that started it returned.
    let request =
        format!("GET /api/notes HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n");
    assert!(http(&addr, &request).contains("First note"));

    let status = json_of(&kb(dir.path()).args(["serve", "status", "--json"]).output().unwrap());
    assert_eq!(status["running"], true);
    assert_eq!(status["server"]["background"], true);
    assert_eq!(status["server"]["pid"], started["pid"]);
    assert_eq!(status["server"]["url"], started["url"]);

    // A second server on the same vault, in the background or not, says
    // where the first one is.
    for args in [
        &["serve", "start", "--port", "0", "--json"][..],
        &["serve", "--port", "0", "--json"],
    ] {
        let again = kb(dir.path()).args(args).output().unwrap();
        assert_eq!(again.status.code(), Some(5), "{args:?}");
        let error: Value = serde_json::from_slice(&again.stderr).unwrap();
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains(started["url"].as_str().unwrap())
        );
    }

    // A change made with the CLI reaches the running server.
    assert!(
        kb(dir.path())
            .args(["new", "Second note"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let begun = std::time::Instant::now();
    while !http(&addr, &request).contains("Second note") {
        assert!(begun.elapsed().as_secs() < 10, "the server never saw the new note");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    let logs = kb(dir.path()).args(["serve", "logs"]).output().unwrap();
    assert!(String::from_utf8_lossy(&logs.stdout).contains("Running in the background"));

    let stopped = json_of(&kb(dir.path()).args(["serve", "stop", "--json"]).output().unwrap());
    assert_eq!(stopped["stopped"], true);
    assert!(TcpStream::connect(&addr).is_err(), "still listening after stop");
    let status = json_of(&kb(dir.path()).args(["serve", "status", "--json"]).output().unwrap());
    assert_eq!(status["running"], false);

    // Once it's stopped, another can start.
    let out = kb(dir.path())
        .args(["serve", "--background", "--port", "0", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}
