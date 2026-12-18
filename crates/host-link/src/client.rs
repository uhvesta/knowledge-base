//! The remote side's calls to the host, with its token.

use std::io::Read;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::{Error, Remote, Tool};

/// A host, and how to reach it.
pub struct Client {
    pub tool: Tool,
    pub remote: Remote,
    agent: ureq::Agent,
}

impl Client {
    pub fn new(tool: Tool, remote: Remote) -> Client {
        let agent = ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .timeout_connect(Some(Duration::from_secs(10)))
            // Errors come back as JSON with a message; read them as answers.
            .http_status_as_error(false)
            .build()
            .new_agent();
        Client { tool, remote, agent }
    }

    pub fn get<R: DeserializeOwned>(&self, path: &str) -> Result<R, Error> {
        let mut request = self.agent.get(format!("{}{path}", self.remote.url));
        if let Some(token) = &self.remote.token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        self.read(request.call().map_err(|e| self.unreachable(e))?)
    }

    pub fn post<R: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<R, Error> {
        let body = serde_json::to_vec(body).map_err(|e| self.failed(e))?;
        let mut request = self
            .agent
            .post(format!("{}{path}", self.remote.url))
            .header("Content-Type", "application/json");
        if let Some(token) = &self.remote.token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        self.read(request.send(&body[..]).map_err(|e| self.unreachable(e))?)
    }

    fn read<R: DeserializeOwned>(&self, response: ureq::http::Response<ureq::Body>) -> Result<R, Error> {
        let status = response.status().as_u16();
        let mut body = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(512 * 1024 * 1024)
            .read_to_end(&mut body)
            .map_err(|e| self.failed(e))?;
        if (200..300).contains(&status) {
            return serde_json::from_slice(&body).map_err(|e| {
                self.failed(format!(
                    "its answer didn't read as expected ({e}). Is the host running {} {}?",
                    self.tool.name, self.tool.version
                ))
            });
        }
        let value: Option<serde_json::Value> = serde_json::from_slice(&body).ok();
        let message = value.as_ref().and_then(|v| {
            v["error"]["message"]
                .as_str()
                .or_else(|| v["error"].as_str())
                .map(str::to_string)
        });
        Err(Error::new(match (status, message) {
            (401, _) => format!(
                "The host at {} wants its token. On the host, `{} remote token` prints it; here, `{} remote set {} --token -` takes it.",
                self.remote.url, self.tool.name, self.tool.name, self.remote.url
            ),
            (404, None) => format!(
                "{} doesn't answer remote commands. Is it {} {} or later?",
                self.remote.url, self.tool.name, self.tool.version
            ),
            (_, Some(message)) => message,
            (status, None) => format!("{} answered {status}.", self.remote.url),
        }))
    }

    fn unreachable(&self, e: ureq::Error) -> Error {
        Error::new(format!(
            "Couldn't reach the host at {}: {e}. Is `{}` running there, and the SSH connection that forwards port {} open?",
            self.remote.url,
            self.tool.server,
            self.remote.url.rsplit(':').next().unwrap_or("its port")
        ))
    }

    fn failed(&self, e: impl std::fmt::Display) -> Error {
        Error::new(format!("Talking to the host at {} failed: {e}", self.remote.url))
    }
}
