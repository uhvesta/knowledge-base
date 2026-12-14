//! The browser's backend: the vault through `kb serve`'s JSON API, which
//! reads the app's screens the way the desktop app does.

use std::sync::Arc;

use kb_core::SearchHit;
use kb_core::ops::Op;
use serde::de::DeserializeOwned;

use crate::backend::{Backend, Detail, Library, Reply, Revision, Version};

/// What came back from the server: its status and body.
pub struct Response {
    pub status: u16,
    pub body: String,
}

/// Sends requests to `kb serve`: `fetch` in the browser, the server's own
/// router in tests. Paths start at `/api/`; the browser's cookie carries
/// the token.
pub trait Transport: Send + Sync + 'static {
    fn get(&self, path: String) -> Reply<Response>;
    fn post(&self, path: String, body: String) -> Reply<Response>;
}

#[derive(Clone)]
pub struct RemoteBackend {
    transport: Arc<dyn Transport>,
}

impl RemoteBackend {
    pub fn new(transport: impl Transport) -> RemoteBackend {
        RemoteBackend {
            transport: Arc::new(transport),
        }
    }

    fn get<T: DeserializeOwned + 'static>(&self, path: String) -> Reply<T> {
        let reply = self.transport.get(path);
        Box::pin(async move { read(reply.await?) })
    }
}

/// The body as `T`, or the server's message when it refused.
fn read<T: DeserializeOwned>(response: Response) -> Result<T, String> {
    if (200..300).contains(&response.status) {
        return serde_json::from_str(&response.body).map_err(|e| {
            format!("the server's answer didn't read as expected: {e}. Is kb serve the same version as this page?")
        });
    }
    let message = serde_json::from_str::<serde_json::Value>(&response.body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_string));
    Err(match (response.status, message) {
        (_, Some(message)) => message,
        (401, None) => "the server wants its token: open the link kb serve printed.".into(),
        (status, None) => format!("the server answered {status}. Check that kb serve is still running."),
    })
}

/// `text` as it goes in a query string.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

impl Backend for RemoteBackend {
    fn library(&self) -> Reply<Library> {
        self.get("/api/screens/library".into())
    }

    fn detail(&self, note: String) -> Reply<Detail> {
        self.get(format!("/api/screens/detail?note={}", encode(&note)))
    }

    fn search(&self, query: String) -> Reply<Vec<SearchHit>> {
        self.get(format!("/api/screens/search?q={}", encode(&query)))
    }

    fn apply(&self, op: Op) -> Reply<()> {
        let body = serde_json::to_string(&op);
        let transport = self.transport.clone();
        Box::pin(async move {
            let body = body.map_err(|e| format!("couldn't write the change: {e}"))?;
            read::<serde_json::Value>(transport.post("/api/op".into(), body).await?).map(|_| ())
        })
    }

    fn revisions(&self, note: String) -> Reply<Vec<Revision>> {
        self.get(format!("/api/screens/revisions?note={}", encode(&note)))
    }

    fn version(&self, note: String, commit: String) -> Reply<Version> {
        self.get(format!(
            "/api/screens/version?note={}&at={}",
            encode(&note),
            encode(&commit)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Response, encode, read};

    #[test]
    fn queries_are_encoded() {
        assert_eq!(encode("Sync engine/design?&"), "Sync%20engine%2Fdesign%3F%26");
        assert_eq!(encode("café"), "caf%C3%A9");
    }

    #[test]
    fn a_refusal_reads_as_the_servers_message() {
        let refused = Response {
            status: 404,
            body: r#"{"error":{"code":"not_found","message":"no note matches `x`."}}"#.into(),
        };
        assert_eq!(read::<()>(refused).unwrap_err(), "no note matches `x`.");
        let bare = Response {
            status: 401,
            body: String::new(),
        };
        assert!(read::<()>(bare).unwrap_err().contains("token"));
    }
}
