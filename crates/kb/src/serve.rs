//! `kb serve`: starts the web server for a vault and prints its link.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;

use kb_server::{Options, WebAssets};
use serde_json::json;

use crate::cli::ServeArgs;
use crate::output;

#[derive(Debug, thiserror::Error)]
pub(crate) enum ServeError {
    #[error("`{0}` isn't an IP address to listen on, such as 0.0.0.0 or 192.168.1.20.")]
    BadHost(String),

    #[error("couldn't make an access token: {0}. Pass one with --token.")]
    Token(String),

    #[error("couldn't start the server's runtime: {0}")]
    Runtime(#[source] std::io::Error),

    #[error(transparent)]
    Server(#[from] kb_server::ServeError),
}

pub(crate) fn run(vault: &Path, args: &ServeArgs, json: bool) -> Result<(), ServeError> {
    let ip: IpAddr = match &args.host {
        Some(host) => host.parse().map_err(|_| ServeError::BadHost(host.clone()))?,
        None => IpAddr::V4(Ipv4Addr::LOCALHOST),
    };
    let token = match &args.token {
        Some(token) if !token.trim().is_empty() => token.trim().to_string(),
        _ => random_token()?,
    };
    let user = args.user.clone().or_else(login_name).unwrap_or_else(|| "me".into());
    let web = match &args.web_dir {
        Some(dir) => WebAssets::Dir(dir.clone()),
        None => WebAssets::embedded().unwrap_or_else(|| WebAssets::Dir(vault.join(".kb").join("no-web-build"))),
    };
    let addr = SocketAddr::new(ip, args.port);
    let open = args.open;
    let options = Options {
        vault: vault.into(),
        addr,
        token: token.clone(),
        user: user.clone(),
        web,
    };
    let ready = move |bound: SocketAddr| {
        // Port 0 picks a free port, so the link uses the one we got.
        let shown = if bound.ip().is_unspecified() {
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        } else {
            bound.ip()
        };
        let url = format!("http://{}/?token={token}", SocketAddr::new(shown, bound.port()));
        if json {
            output::json(&json!({ "url": url, "address": bound, "token": token, "user": user, "vault": vault }));
        } else {
            output::line(format_args!("Serving {} as human:{user}", vault.display()));
            output::line(format_args!("Open {url}"));
            if !bound.ip().is_loopback() {
                output::line(
                    "Other computers can reach this server. Share the link only with people who may change the vault.",
                );
            }
            output::line("Press Ctrl+C to stop.");
        }
        if open {
            open_in_browser(&url);
        }
    };
    let runtime = tokio::runtime::Runtime::new().map_err(ServeError::Runtime)?;
    runtime.block_on(kb_server::serve(options, ready, async {
        let _ = tokio::signal::ctrl_c().await;
    }))?;
    Ok(())
}

/// 128 random bits as hex.
fn random_token() -> Result<String, ServeError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| ServeError::Token(e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn login_name() -> Option<String> {
    ["USER", "USERNAME", "LOGNAME"]
        .iter()
        .find_map(|k| std::env::var(k).ok())
        .filter(|u| !u.trim().is_empty())
}

fn open_in_browser(url: &str) {
    let mut command = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    if command.arg(url).spawn().is_err() {
        output::line("Couldn't open a browser; open the link above yourself.");
    }
}
