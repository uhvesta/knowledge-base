//! `kb serve` as a process: it prints a working link and guards the API.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

use serde_json::Value;

fn kb(dir: &std::path::Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kb"));
    cmd.current_dir(dir)
        .env("HOSTNAME", "test")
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
