//! `kb serve`: starts the web server for a vault and prints its link, in
//! the terminal or in the background.
//!
//! One server runs per vault. It holds `.kb/cache/server.lock` while it
//! runs, so a second one refuses to start, and writes `server.json` beside
//! it with its link and process, which `kb serve status` and `stop` read.
//! `stop` asks it to stop by making `server.stop`, which works the same on
//! every system; the server checks for it twice a second.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kb_server::{Options, WebAssets};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::cli::{ServeArgs, ServeCmd, ServeCommand};
use crate::output;

/// How long `start` waits for the server to listen, and `stop` for it to go.
const WAIT: Duration = Duration::from_secs(20);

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

    #[error("kb serve is already running for this vault{}. `kb serve stop` stops it.", .url.as_deref().map(|u| format!(", at {u}")).unwrap_or_default())]
    Running { url: Option<String> },

    #[error("couldn't use {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("the server didn't start{}", if .log.is_empty() { ".".to_string() } else { format!(". Its log says:\n{}", .log) })]
    DidNotStart { log: String },

    #[error("the server (process {pid}) didn't stop within {} seconds.", WAIT.as_secs())]
    DidNotStop { pid: u32 },
}

/// What a running server writes to `.kb/cache/server.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Running {
    pid: u32,
    url: String,
    address: SocketAddr,
    user: String,
    background: bool,
    started: String,
    version: String,
}

/// The files a vault's server keeps in `.kb/cache`.
struct Files {
    cache: PathBuf,
}

impl Files {
    fn new(vault: &Path) -> Files {
        Files {
            cache: vault.join(".kb").join("cache"),
        }
    }
    fn lock(&self) -> PathBuf {
        self.cache.join("server.lock")
    }
    fn state(&self) -> PathBuf {
        self.cache.join("server.json")
    }
    fn stop(&self) -> PathBuf {
        self.cache.join("server.stop")
    }
    fn log(&self) -> PathBuf {
        self.cache.join("server.log")
    }

    fn io(path: PathBuf) -> impl FnOnce(std::io::Error) -> ServeError {
        move |source| ServeError::Io { path, source }
    }

    /// Takes the lock that says a server is running, or says which one is.
    fn claim(&self) -> Result<File, ServeError> {
        std::fs::create_dir_all(&self.cache).map_err(Self::io(self.cache.clone()))?;
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(self.lock())
            .map_err(Self::io(self.lock()))?;
        // `status` and `stop` hold the lock for a moment to see whether it's
        // free, so try a few times before saying a server is running.
        for _ in 0..10 {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(50)),
                Err(std::fs::TryLockError::Error(e)) if e.kind() == std::io::ErrorKind::Unsupported => return Ok(file),
                Err(std::fs::TryLockError::Error(e)) => return Err(Self::io(self.lock())(e)),
            }
        }
        Err(ServeError::Running {
            url: self.running().map(|r| r.url),
        })
    }

    /// Whether a server holds the lock now.
    fn is_running(&self) -> bool {
        let Ok(file) = OpenOptions::new().read(true).write(true).open(self.lock()) else {
            return false;
        };
        matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock))
    }

    /// The running server's link and process, if one is running.
    fn running(&self) -> Option<Running> {
        if !self.is_running() {
            return None;
        }
        self.read_state()
    }

    /// What the last server to listen wrote, running or not.
    fn read_state(&self) -> Option<Running> {
        let text = std::fs::read_to_string(self.state()).ok()?;
        serde_json::from_str(&text).ok()
    }

    fn write_state(&self, running: &Running) -> Result<(), ServeError> {
        let path = self.state();
        let text = serde_json::to_string_pretty(running).unwrap_or_default();
        let mut file = private(&path).map_err(Self::io(path.clone()))?;
        std::io::Write::write_all(&mut file, text.as_bytes()).map_err(Self::io(path))
    }

    fn clear(&self) {
        let _ = std::fs::remove_file(self.state());
        let _ = std::fs::remove_file(self.stop());
    }
}

pub(crate) fn command(vault: &Path, serve: &ServeCmd, json: bool) -> Result<(), ServeError> {
    let vault = vault.canonicalize().unwrap_or_else(|_| vault.to_path_buf());
    let vault = vault.as_path();
    match &serve.command {
        None if serve.args.background => start(vault, &serve.args, json),
        None => run(vault, &serve.args, json),
        Some(ServeCommand::Start(args)) => start(vault, args, json),
        Some(ServeCommand::Stop) => stop(vault, json),
        Some(ServeCommand::Status) => status(vault, json),
        Some(ServeCommand::Logs { lines, follow }) => logs(vault, *lines, *follow),
    }
}

/// Runs the server here until Ctrl+C, `kb serve stop` or, in the
/// background, the system shutting it down.
fn run(vault: &Path, args: &ServeArgs, json: bool) -> Result<(), ServeError> {
    let ip = host(args)?;
    let files = Files::new(vault);
    let _claim = files.claim()?;
    // A stop asked of an earlier server mustn't stop this one.
    let _ = std::fs::remove_file(files.stop());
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
    let open = args.open && !args.detached;
    let detached = args.detached;
    let options = Options {
        vault: vault.into(),
        addr,
        token: token.clone(),
        user: user.clone(),
        web,
        cli: Some(crate::remote::handler()),
    };
    let state_files = Files::new(vault);
    let ready = move |bound: SocketAddr| {
        let url = link(bound, &token);
        let _ = state_files.write_state(&Running {
            pid: std::process::id(),
            url: url.clone(),
            address: bound,
            user: user.clone(),
            background: detached,
            started: kb_core::clock::now().to_string(),
            version: env!("CARGO_PKG_VERSION").into(),
        });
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
            if detached {
                output::line("Running in the background. `kb serve stop` stops it.");
            } else {
                output::line("Press Ctrl+C to stop.");
            }
        }
        if open {
            open_in_browser(&url);
        }
    };
    let runtime = tokio::runtime::Runtime::new().map_err(ServeError::Runtime)?;
    let result = runtime.block_on(kb_server::serve(options, ready, stopped(files.stop(), detached)));
    files.clear();
    result?;
    Ok(())
}

/// Resolves when the server should stop: Ctrl+C, `kb serve stop`, or a
/// request to terminate. A background server ignores the terminal closing.
async fn stopped(stop_file: PathBuf, detached: bool) {
    let asked = async move {
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        loop {
            tick.tick().await;
            if stop_file.exists() {
                break;
            }
        }
    };
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate()).ok();
        let mut hangup = if detached {
            signal(SignalKind::hangup()).ok()
        } else {
            None
        };
        let terminated = async {
            match terminate.as_mut() {
                Some(s) => {
                    s.recv().await;
                }
                None => std::future::pending::<()>().await,
            }
        };
        let ignore_hangups = async {
            if let Some(s) = hangup.as_mut() {
                while s.recv().await.is_some() {}
            }
            std::future::pending::<()>().await
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = asked => {}
            _ = terminated => {}
            _ = ignore_hangups => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = detached;
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = asked => {}
        }
    }
}

/// Starts the server as its own process, waits until it listens, prints its
/// link and returns, leaving it running.
fn start(vault: &Path, args: &ServeArgs, json: bool) -> Result<(), ServeError> {
    host(args)?;
    let files = Files::new(vault);
    // Say so now, rather than after starting a process that can't run.
    drop(files.claim()?);
    let _ = std::fs::remove_file(files.state());
    let log_path = files.log();
    let log = private(&log_path).map_err(Files::io(log_path.clone()))?;
    let log_err = log.try_clone().map_err(Files::io(log_path.clone()))?;
    let exe = std::env::current_exe().map_err(Files::io(PathBuf::from("kb")))?;
    let mut command = std::process::Command::new(exe);
    command
        .arg("--vault")
        .arg(vault)
        .args(["serve", "--detached", "--port", &args.port.to_string()])
        .current_dir(vault)
        .stdin(std::process::Stdio::null())
        .stdout(log)
        .stderr(log_err);
    if let Some(host) = &args.host {
        command.args(["--host", host]);
    }
    if let Some(user) = &args.user {
        command.args(["--user", user]);
    }
    if let Some(dir) = &args.web_dir {
        command.arg("--web-dir").arg(dir);
    }
    // The token goes through the environment so it isn't in `ps`.
    let token = match &args.token {
        Some(token) if !token.trim().is_empty() => token.trim().to_string(),
        _ => random_token()?,
    };
    command.env("KB_SERVE_TOKEN", &token).env_remove("KB_VAULT");
    detach(&mut command);
    let mut child = command.spawn().map_err(Files::io(PathBuf::from("kb")))?;
    let pid = child.id();
    let begun = Instant::now();
    let running = loop {
        if let Ok(Some(_)) = child.try_wait() {
            return Err(ServeError::DidNotStart {
                log: tail(&log_path, 20).trim_end().to_string(),
            });
        }
        // Reads the file alone: checking the lock here would hold it for a
        // moment, just as the server tries to take it.
        if let Some(running) = files.read_state().filter(|r| r.pid == pid) {
            break running;
        }
        if begun.elapsed() > WAIT {
            let _ = child.kill();
            return Err(ServeError::DidNotStart {
                log: tail(&log_path, 20).trim_end().to_string(),
            });
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if json {
        output::json(&json!({
            "url": running.url,
            "address": running.address,
            "token": token,
            "user": running.user,
            "pid": running.pid,
            "log": log_path,
            "vault": vault,
        }));
    } else {
        output::line(format_args!(
            "Serving {} in the background (process {pid})",
            vault.display()
        ));
        output::line(format_args!("Open {}", running.url));
        if !running.address.ip().is_loopback() {
            output::line(
                "Other computers can reach this server. Share the link only with people who may change the vault.",
            );
        }
        output::line("`kb serve status` shows it again, `kb serve logs` shows its log and `kb serve stop` stops it.");
    }
    if args.open {
        open_in_browser(&running.url);
    }
    Ok(())
}

/// Makes or empties a file only its owner can read: the server's link and
/// log hold its access token.
fn private(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    #[cfg(unix)]
    {
        // The mode above only applies to a new file.
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(file)
}

/// Keeps the server running when the terminal that started it closes.
fn detach(command: &mut std::process::Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own process group, so the terminal's hangup and Ctrl+C don't reach it.
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
}

fn stop(vault: &Path, json: bool) -> Result<(), ServeError> {
    let files = Files::new(vault);
    if !files.is_running() {
        if json {
            output::json(&json!({ "stopped": false, "running": false }));
        } else {
            output::line("kb serve isn't running for this vault.");
        }
        return Ok(());
    }
    let pid = files.running().map(|r| r.pid).unwrap_or_default();
    std::fs::write(files.stop(), "").map_err(Files::io(files.stop()))?;
    let begun = Instant::now();
    while files.is_running() {
        if begun.elapsed() > WAIT {
            let _ = std::fs::remove_file(files.stop());
            return Err(ServeError::DidNotStop { pid });
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    files.clear();
    if json {
        output::json(&json!({ "stopped": true, "pid": pid }));
    } else {
        output::line(format_args!("Stopped kb serve (process {pid})."));
    }
    Ok(())
}

fn status(vault: &Path, json: bool) -> Result<(), ServeError> {
    let files = Files::new(vault);
    let running = files.running();
    if json {
        output::json(&json!({
            "running": running.is_some() || files.is_running(),
            "server": running,
            "log": files.log().is_file().then(|| files.log()),
            "vault": vault,
        }));
        return Ok(());
    }
    match running {
        Some(r) => {
            let how = if r.background {
                "in the background"
            } else {
                "in a terminal"
            };
            output::line(format_args!(
                "kb serve is running {how} (process {}), since {}",
                r.pid, r.started
            ));
            output::line(format_args!("Open {}", r.url));
            if r.background {
                output::line(format_args!("Log: {}", files.log().display()));
            }
        }
        None if files.is_running() => output::line("kb serve is running for this vault."),
        None => output::line("kb serve isn't running for this vault. `kb serve start` starts it in the background."),
    }
    Ok(())
}

fn logs(vault: &Path, lines: usize, follow: bool) -> Result<(), ServeError> {
    let path = Files::new(vault).log();
    if !path.is_file() {
        output::line("No log yet. `kb serve start` writes one.");
        return Ok(());
    }
    print!("{}", tail(&path, lines));
    if !follow {
        return Ok(());
    }
    let mut file = File::open(&path).map_err(Files::io(path.clone()))?;
    let mut at = file.seek(SeekFrom::End(0)).map_err(Files::io(path.clone()))?;
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if len < at {
            // A new server started a new log.
            file = File::open(&path).map_err(Files::io(path.clone()))?;
            at = 0;
        }
        file.seek(SeekFrom::Start(at)).map_err(Files::io(path.clone()))?;
        let mut new = String::new();
        let read = file.read_to_string(&mut new).unwrap_or(0);
        if read > 0 {
            print!("{new}");
            at += read as u64;
        }
    }
}

/// The last `n` lines of a file.
fn tail(path: &Path, n: usize) -> String {
    let Ok(file) = File::open(path) else {
        return String::new();
    };
    let lines: Vec<String> = BufReader::new(file).lines().map_while(Result::ok).collect();
    let start = lines.len().saturating_sub(n);
    lines[start..].iter().map(|l| format!("{l}\n")).collect()
}

fn host(args: &ServeArgs) -> Result<IpAddr, ServeError> {
    match &args.host {
        Some(host) => host.parse().map_err(|_| ServeError::BadHost(host.clone())),
        None => Ok(IpAddr::V4(Ipv4Addr::LOCALHOST)),
    }
}

fn link(bound: SocketAddr, token: &str) -> String {
    // Port 0 picks a free port, so the link uses the one we got.
    let shown = if bound.ip().is_unspecified() {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        bound.ip()
    };
    format!("http://{}/?token={token}", SocketAddr::new(shown, bound.port()))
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

/// The vault's server, started in the background if it isn't running:
/// where it listens and its token. `kb ssh` shares it with another computer.
pub(crate) fn ensure_running(vault: &Path) -> Result<(SocketAddr, String), ServeError> {
    let vault = vault.canonicalize().unwrap_or_else(|_| vault.to_path_buf());
    let files = Files::new(&vault);
    if files.running().is_none() {
        let args = ServeArgs {
            background: true,
            detached: false,
            port: 7420,
            host: None,
            token: None,
            user: None,
            web_dir: None,
            open: false,
        };
        // Its link has the token in it; kb ssh says what it did instead.
        let (started, _) = output::catch(|| start(&vault, &args, false));
        started?;
    }
    let running = files.running().ok_or(ServeError::DidNotStart { log: String::new() })?;
    let token = running
        .url
        .split_once("token=")
        .map(|(_, t)| t.split('&').next().unwrap_or_default().to_string())
        .unwrap_or_default();
    Ok((running.address, token))
}
