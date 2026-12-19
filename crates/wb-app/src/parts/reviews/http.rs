//! `rb web` over HTTP from the desktop: rb-app's [`Transport`] with a plain
//! HTTP client, and rb web's change events as review names.

use std::io::{BufRead, BufReader};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use kb_app::backend::Reply;
use kb_app::remote::{Response, Transport};

/// Requests to the `rb web` at `base`, such as `http://127.0.0.1:7420`.
#[derive(Clone)]
pub struct Http {
    base: String,
    agent: ureq::Agent,
}

impl Http {
    pub fn new(base: impl Into<String>) -> Http {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .new_agent();
        Http {
            base: base.into().trim_end_matches('/').to_string(),
            agent,
        }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    fn run(
        &self,
        call: impl FnOnce(&ureq::Agent, String) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> + Send + 'static,
        path: String,
    ) -> Reply<Response> {
        let agent = self.agent.clone();
        let url = format!("{}{path}", self.base);
        Box::pin(async move {
            let work = move || -> Result<Response, String> {
                let mut response =
                    call(&agent, url).map_err(|e| format!("Couldn't reach rb web: {e}. Is it still running?"))?;
                let status = response.status().as_u16();
                let body = response
                    .body_mut()
                    .with_config()
                    .limit(256 << 20)
                    .read_to_vec()
                    .map_err(|e| format!("rb web's answer broke off: {e}"))?;
                Ok(Response { status, body })
            };
            match tokio::runtime::Handle::try_current() {
                Ok(_) => tokio::task::spawn_blocking(work).await.map_err(|e| e.to_string())?,
                Err(_) => work(),
            }
        })
    }

    /// Sends each review rb web says changed, until `stop` is set or
    /// `changes` is dropped. Reconnects when rb web goes away and back.
    pub fn listen(&self, changes: tokio::sync::mpsc::UnboundedSender<String>) -> Arc<AtomicBool> {
        let stop = Arc::new(AtomicBool::new(false));
        let url = format!("{}/api/events", self.base);
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent();
        let stopped = stop.clone();
        std::thread::Builder::new()
            .name("rb-web-events".into())
            .spawn(move || {
                while !stopped.load(Ordering::Relaxed) && !changes.is_closed() {
                    if let Ok(mut response) = agent.get(&url).call()
                        && response.status() == 200
                    {
                        let reader = BufReader::new(response.body_mut().as_reader());
                        for line in reader.lines() {
                            let Ok(line) = line else { break };
                            if stopped.load(Ordering::Relaxed) {
                                return;
                            }
                            if let Some(review) = line
                                .strip_prefix("data:")
                                .and_then(|d| serde_json::from_str::<serde_json::Value>(d.trim()).ok())
                                .and_then(|v| v["review"].as_str().map(String::from))
                                && changes.send(review).is_err()
                            {
                                return;
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            })
            .ok();
        stop
    }
}

impl Transport for Http {
    fn get(&self, path: String) -> Reply<Response> {
        self.run(|agent, url| agent.get(&url).call(), path)
    }

    fn post(&self, path: String, body: Vec<u8>, content_type: &'static str) -> Reply<Response> {
        self.run(
            move |agent, url| agent.post(&url).header("Content-Type", content_type).send(&body[..]),
            path,
        )
    }
}
