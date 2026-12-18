//! What GitHub says about a pull request: its title, description and the
//! branch it goes into. rb works without it, against the repository's default
//! branch, when GitHub can't be asked.

use std::time::Duration;

use serde_json::Value;

pub struct Pull {
    pub title: String,
    /// The branch it would merge into.
    pub base: String,
    /// Its own branch.
    pub head: String,
    pub url: String,
    /// The description, in Markdown.
    pub body: Option<String>,
    /// Who opened it, by GitHub login.
    pub author: Option<String>,
}

/// Asks GitHub's API, with a token from GITHUB_TOKEN, GH_TOKEN or the gh
/// command when there is one. `RB_GITHUB_API=off` skips it.
pub fn pull(repo: &str, number: u64) -> Option<Pull> {
    let api = std::env::var("RB_GITHUB_API").unwrap_or_else(|_| "https://api.github.com".into());
    if api == "off" || api.is_empty() {
        return None;
    }
    let agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .new_agent();
    let url = format!("{}/repos/{repo}/pulls/{number}", api.trim_end_matches('/'));
    let mut request = agent
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "review-base")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(token) = token() {
        request = request.header("Authorization", &format!("Bearer {token}"));
    }
    let text = request.call().ok()?.into_body().read_to_string().ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let field = |pointer: &str| value.pointer(pointer).and_then(Value::as_str).map(str::to_string);
    Some(Pull {
        title: field("/title")?,
        base: field("/base/ref")?,
        head: field("/head/ref").unwrap_or_default(),
        url: field("/html_url").unwrap_or_else(|| format!("https://github.com/{repo}/pull/{number}")),
        body: field("/body"),
        author: field("/user/login"),
    })
}

fn token() -> Option<String> {
    for name in ["GITHUB_TOKEN", "GH_TOKEN"] {
        if let Ok(token) = std::env::var(name)
            && !token.trim().is_empty()
        {
            return Some(token.trim().to_string());
        }
    }
    let out = std::process::Command::new("gh")
        .args(["auth", "token"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !token.is_empty()).then_some(token)
}
