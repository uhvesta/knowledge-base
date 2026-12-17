//! `rb web --full`: the whole of VS Code in the browser, with rb's
//! extension, for when rb web's light page isn't enough. On Linux it runs
//! openvscode-server, the open-source VS Code server; on a Mac, which
//! openvscode-server isn't built for, Coder's code-server, the same VS Code
//! with Node in the box. rb downloads it once into its own folder, checks
//! it against the checksum below, and keeps it beside the rb extension of
//! the same version as rb.
//!
//! code-server has only a password for a lock, so there it listens on a
//! socket only its owner can open, and rb answers on the port in front of
//! it, letting in only the browser that brings the token.
//!
//! It listens on 127.0.0.1 only. Unlike rb web it always wants a token:
//! VS Code has a terminal, so a web page in the same browser mustn't be
//! able to reach it. The token stays the same from run to run, and once a
//! browser has opened the address with it, VS Code keeps it in a cookie, so
//! the plain address works there after that.

use std::io::{BufRead, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::Error;
use crate::store::Store;
use crate::web::{self, Options};

pub const DEFAULT_PORT: u16 = 7421;

/// The openvscode-server release rb runs.
const VERSION: &str = "1.109.5";

/// Its builds, by the architecture Rust names, with the SHA-256 of each
/// as downloaded from the release on GitHub. There are only Linux builds.
const BUILDS: [(&str, &str, &str); 3] = [
    (
        "x86_64",
        "linux-x64",
        "b433bf4f0227321a7014d8460d10a8f958adc0f45aa79bd889e84e65e8f88363",
    ),
    (
        "aarch64",
        "linux-arm64",
        "36d9c14036489b63de84ebace837fcacf7e60e669a0dc715802c5443684ea4dc",
    ),
    (
        "arm",
        "linux-armhf",
        "f84ac0dcea0bdeac07e172e58903b38bc5ef0ac94b0bf2ab2ce4eca325ab98bb",
    ),
];

const RELEASES: &str = "https://github.com/gitpod-io/openvscode-server/releases/download";

/// The code-server release rb runs on a Mac.
const CODE_SERVER: &str = "4.151.0";

/// Its Mac builds, as above. Each carries its own Node.
const MAC_BUILDS: [(&str, &str, &str); 2] = [
    (
        "aarch64",
        "macos-arm64",
        "8c52d4e66586bd2ba4c5d29ebd013d9a6a6f0e66f4d7ce65f56c9d09aa78cdc5",
    ),
    (
        "x86_64",
        "macos-amd64",
        "91fd50e7cc3671f37975b97d4ae47fd91d8e5a4a65fcc4a8c6b15dfa6b8457f8",
    ),
];

const CODE_SERVER_RELEASES: &str = "https://github.com/coder/code-server/releases/download";

/// The VS Code server rb runs, and how it's started.
struct Server {
    bin: PathBuf,
    /// code-server, behind rb's own port; otherwise openvscode-server.
    code_server: bool,
}

impl Server {
    fn name(&self) -> &'static str {
        if self.code_server {
            "code-server"
        } else {
            "openvscode-server"
        }
    }
}

pub fn run(options: &Options) -> Result<(), Error> {
    let store = Store::open()?;
    let home = store.home.join("openvscode");
    let folder = match web::review_folder(&store, options.path.as_deref())? {
        Some(folder) => folder,
        None => std::env::current_dir().map_err(|e| Error::new(e.to_string()))?,
    };
    std::fs::create_dir_all(&home).map_err(|e| Error::new(format!("Couldn't make {}: {e}", home.display())))?;
    let token = token(&home)?;

    let wanted = options.port;
    let running = home.join("running.json");
    // `rb web --full` again, with one already running, opens its page.
    if let Ok(text) = std::fs::read_to_string(&running)
        && let Ok(seen) = serde_json::from_str::<Value>(&text)
        && seen["port"]
            .as_u64()
            .is_some_and(|p| wanted == 0 || p == u64::from(wanted))
        && let Some(port) = seen["port"].as_u64().and_then(|p| u16::try_from(p).ok())
        && answers(port)
    {
        let url = address(port, &token, &folder);
        if options.json {
            println!("{}", json!({ "port": port, "url": url, "running": true, "full": true }));
        } else {
            println!("VS Code is already running here: {url}");
        }
        if options.open {
            web::open_page(&url, options.json);
        }
        return Ok(());
    }

    let listener = match TcpListener::bind(("127.0.0.1", wanted)) {
        Ok(listener) => listener,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            return Err(Error::new(format!(
                "Port {wanted} is in use here. --port picks another."
            )));
        }
        Err(e) => return Err(Error::new(format!("Couldn't listen on 127.0.0.1:{wanted}: {e}"))),
    };

    let port = listener.local_addr().map_err(|e| Error::new(e.to_string()))?.port();
    let mut listener = Some(listener);
    let server = server(&home)?;
    let data = home.join("data");
    let extensions = home.join("extensions");
    extension(&server, &data, &extensions)?;
    settings(&server, &data)?;

    let log_path = home.join("server.log");
    let log = std::fs::File::create(&log_path)
        .map_err(|e| Error::new(format!("Couldn't write {}: {e}", log_path.display())))?;
    let socket = home.join("server.sock");
    let mut command = Command::new(&server.bin);
    if server.code_server {
        let _ = std::fs::remove_file(&socket);
        command
            .args(["--auth", "none", "--socket"])
            .arg(&socket)
            .args(["--socket-mode", "600", "--user-data-dir"])
            .arg(&data)
            .arg("--extensions-dir")
            .arg(&extensions)
            .args([
                "--disable-telemetry",
                "--disable-update-check",
                "--disable-getting-started-override",
                "--ignore-last-opened",
            ])
            .arg(&folder);
    } else {
        // openvscode-server takes the port itself.
        drop(listener.take());
        command
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--connection-token-file",
            ])
            .arg(home.join("token"))
            .arg("--server-data-dir")
            .arg(&data)
            .arg("--extensions-dir")
            .arg(&extensions)
            .arg("--default-folder")
            .arg(&folder);
    }
    let name = server.name();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| Error::new(e.to_string()))?)
        .stderr(log)
        .spawn()
        .map_err(|e| Error::new(format!("Couldn't start {}: {e}", server.bin.display())))?;
    let started = Instant::now();
    let ready = || {
        if server.code_server {
            socket_answers(&socket)
        } else {
            answers(port)
        }
    };
    while !ready() {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(Error::new(format!(
                "{name} stopped ({status}) before it was ready. What it said is in {}.",
                log_path.display()
            )));
        }
        if started.elapsed() > Duration::from_secs(90) {
            let _ = child.kill();
            return Err(Error::new(format!(
                "{name} didn't start within a minute and a half. What it said is in {}.",
                log_path.display()
            )));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    #[cfg(unix)]
    if let Some(listener) = listener.take() {
        let gate = Gate {
            token: token.clone(),
            port,
            socket: socket.clone(),
        };
        std::thread::spawn(move || gate.serve(listener));
    }
    let _ = std::fs::write(&running, json!({ "port": port, "pid": child.id() }).to_string());

    let url = address(port, &token, &folder);
    if options.json {
        println!("{}", json!({ "port": port, "url": url, "full": true }));
    } else {
        println!(
            "rb web --full: VS Code ({name}) with rb's extension, on 127.0.0.1:{port}, for this computer only.\n\n\
             Open {url}\n\n\
             After the first visit the browser keeps the token, and http://localhost:{port}/ is enough.\n\
             Ctrl-C stops it."
        );
        if std::env::var_os("SSH_CONNECTION").is_some() && web::cmux().is_none() {
            println!(
                "\nYou're on this computer over SSH. From your own computer, `rb web --full --ssh HOST`\n\
                 starts this and forwards it for you."
            );
        }
    }
    let _ = std::io::stdout().flush();
    // Set once rb stops the server itself, so its ending isn't a failure.
    let stopping = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    if options.lifeline {
        // The far end of `rb web --ssh` closes stdin when it stops.
        let pid = child.id();
        let running = running.clone();
        let stopping = stopping.clone();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                if line.is_err() {
                    break;
                }
            }
            stopping.store(true, std::sync::atomic::Ordering::SeqCst);
            stop(pid);
            let _ = std::fs::remove_file(running);
            std::process::exit(0);
        });
    }
    if options.open {
        web::open_page(&url, options.json);
    }
    let status = child.wait().ok();
    let _ = std::fs::remove_file(&running);
    match status {
        _ if stopping.load(std::sync::atomic::Ordering::SeqCst) => Ok(()),
        Some(status) if !status.success() => Err(Error::new(format!(
            "{name} stopped ({status}). What it said is in {}.",
            log_path.display()
        ))),
        _ => Ok(()),
    }
}

fn stop(pid: u32) {
    let _ = Command::new("kill")
        .arg(pid.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// The page, with the token, at the review's folder.
fn address(port: u16, token: &str, folder: &Path) -> String {
    format!(
        "http://127.0.0.1:{port}/?tkn={token}&folder={}",
        web::encode(&folder.to_string_lossy())
    )
}

/// The token, made once and kept, so an open page and the browser's
/// cookie carry on from one run to the next.
fn token(home: &Path) -> Result<String, Error> {
    let file = home.join("token");
    if let Ok(kept) = std::fs::read_to_string(&file) {
        let kept = kept.trim();
        if kept.len() >= 32 && kept.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Ok(kept.to_string());
        }
    }
    let token = web::token()?;
    write_private(&file, &token)?;
    Ok(token)
}

fn write_private(file: &Path, text: &str) -> Result<(), Error> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(file)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .map_err(|e| Error::new(format!("Couldn't write {}: {e}", file.display())))
}

/// Whether something answers HTTP on this port.
fn answers(port: u16) -> bool {
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_secs(1)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    if write!(
        stream,
        "GET /version HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .is_err()
    {
        return false;
    }
    let mut answer = [0u8; 5];
    stream.read_exact(&mut answer).is_ok() && &answer == b"HTTP/"
}

/// The server's own command, downloaded and checked the first time:
/// code-server on a Mac, openvscode-server on Linux.
fn server(home: &Path) -> Result<Server, Error> {
    // For rb's own tests: code-server on Linux too.
    if cfg!(target_os = "macos") || std::env::var("RB_FULL_SERVER").is_ok_and(|v| v == "code-server") {
        return code_server(home);
    }
    if !cfg!(target_os = "linux") {
        return Err(Error::new(
            "rb web --full runs VS Code's server, which is built for Linux and macOS. From here, \
             `rb web --full --ssh HOST` runs it on one of those and forwards it to this computer; \
             `rb install vscode` adds rb to the VS Code on this computer.",
        ));
    }
    let arch = std::env::consts::ARCH;
    let Some((_, name, sum)) = BUILDS.iter().find(|(a, _, _)| *a == arch) else {
        return Err(Error::new(format!(
            "openvscode-server has no build for {arch}, so rb web --full can't run here."
        )));
    };
    let dir = home.join(format!("{VERSION}-{name}"));
    let bin = dir.join("bin/openvscode-server");
    if bin.is_file() {
        return Ok(Server {
            bin,
            code_server: false,
        });
    }
    // For rb's own tests: another place to download from, and its sum.
    let releases = std::env::var("RB_OPENVSCODE_RELEASES").unwrap_or_else(|_| RELEASES.into());
    let sum = std::env::var("RB_OPENVSCODE_SHA256").unwrap_or_else(|_| sum.to_string());
    let file_name = format!("openvscode-server-v{VERSION}-{name}.tar.gz");
    let url = format!(
        "{}/openvscode-server-v{VERSION}/{file_name}",
        releases.trim_end_matches('/')
    );
    let partial = home.join(format!("{file_name}.part"));
    let unpacked = home.join(format!("{VERSION}-{name}.part"));
    let _ = std::fs::remove_file(&partial);
    let _ = std::fs::remove_dir_all(&unpacked);
    eprintln!("rb: VS Code for the browser (openvscode-server {VERSION}, about 75 MB) is downloaded once.");
    fetch(&url, &partial, &sum, &unpacked)?;
    if !unpacked.join("bin/openvscode-server").is_file() {
        let _ = std::fs::remove_dir_all(&unpacked);
        return Err(Error::new(format!("Couldn't unpack {file_name}.")));
    }
    std::fs::rename(&unpacked, &dir).map_err(|e| Error::new(format!("Couldn't move it into place: {e}")))?;
    Ok(Server {
        bin,
        code_server: false,
    })
}

/// code-server, which carries VS Code and its own Node, for a Mac.
fn code_server(home: &Path) -> Result<Server, Error> {
    let arch = std::env::consts::ARCH;
    let given = std::env::var("RB_CODE_SERVER_SHA256").ok();
    let os = if cfg!(target_os = "macos") { "macos" } else { "linux" };
    let build = MAC_BUILDS
        .iter()
        .find(|(a, _, _)| *a == arch)
        .map(|(_, n, s)| (n.to_string(), s.to_string()));
    let (name, sum) = match (os, build, given) {
        ("macos", Some((name, sum)), given) => (name, given.unwrap_or(sum)),
        ("linux", _, Some(sum)) => (
            format!("linux-{}", if arch == "aarch64" { "arm64" } else { "amd64" }),
            sum,
        ),
        _ => {
            return Err(Error::new(format!(
                "code-server has no build for {arch} here, so rb web --full can't run on this computer."
            )));
        }
    };
    let dir = home.join(format!("code-server-{CODE_SERVER}-{name}"));
    let bin = dir.join("bin/code-server");
    if bin.is_file() {
        return Ok(Server { bin, code_server: true });
    }
    let releases = std::env::var("RB_CODE_SERVER_RELEASES").unwrap_or_else(|_| CODE_SERVER_RELEASES.into());
    let file_name = format!("code-server-{CODE_SERVER}-{name}.tar.gz");
    let url = format!("{}/v{CODE_SERVER}/{file_name}", releases.trim_end_matches('/'));
    let partial = home.join(format!("{file_name}.part"));
    let unpacked = home.join(format!("code-server-{CODE_SERVER}-{name}.part"));
    eprintln!("rb: VS Code for the browser (code-server {CODE_SERVER}, about 220 MB) is downloaded once.");
    fetch(&url, &partial, &sum, &unpacked)?;
    if !unpacked.join("bin/code-server").is_file() {
        let _ = std::fs::remove_dir_all(&unpacked);
        return Err(Error::new(format!("Couldn't unpack {file_name}.")));
    }
    std::fs::rename(&unpacked, &dir).map_err(|e| Error::new(format!("Couldn't move it into place: {e}")))?;
    Ok(Server { bin, code_server: true })
}

/// Downloads `url`, checks its SHA-256 and unpacks it into `unpacked`,
/// without its top folder.
fn fetch(url: &str, partial: &Path, sum: &str, unpacked: &Path) -> Result<(), Error> {
    let _ = std::fs::remove_file(partial);
    let _ = std::fs::remove_dir_all(unpacked);
    crate::install::download(url, partial, 768 << 20)?;
    let got = sha256(partial)?;
    if got != sum {
        let _ = std::fs::remove_file(partial);
        return Err(Error::new(format!(
            "The download of {url} isn't the file rb expects: its SHA-256 is {got}, not {sum}. \
             rb didn't use it. Try again; if it keeps happening, tell rb's maintainers."
        )));
    }
    std::fs::create_dir_all(unpacked).map_err(|e| Error::new(e.to_string()))?;
    let untar = Command::new("tar")
        .arg("-xzf")
        .arg(partial)
        .arg("-C")
        .arg(unpacked)
        .args(["--strip-components", "1"])
        .stdin(Stdio::null())
        .status()
        .map_err(|e| Error::new(format!("Couldn't run tar: {e}")))?;
    let _ = std::fs::remove_file(partial);
    if !untar.success() {
        let _ = std::fs::remove_dir_all(unpacked);
        return Err(Error::new(format!("Couldn't unpack {url}.")));
    }
    Ok(())
}

fn sha256(file: &Path) -> Result<String, Error> {
    let mut f = std::fs::File::open(file).map_err(|e| Error::new(format!("Couldn't read {}: {e}", file.display())))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buffer).map_err(|e| Error::new(e.to_string()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// rb's extension in the server, the one from this rb's release, or the
/// .vsix in RB_VSIX for a build of rb that wasn't released.
fn extension(server: &Server, data: &Path, extensions: &Path) -> Result<(), Error> {
    let given = std::env::var_os("RB_VSIX").map(PathBuf::from);
    let version = format!(
        "{}{}",
        env!("CARGO_PKG_VERSION"),
        given.as_ref().map(|g| format!(" {}", g.display())).unwrap_or_default()
    );
    let marker = extensions.join(".rb-version");
    if std::fs::read_to_string(&marker).is_ok_and(|v| v == version) {
        return Ok(());
    }
    std::fs::create_dir_all(extensions).map_err(|e| Error::new(e.to_string()))?;
    let temp = std::env::temp_dir().join(format!("rb-full-{}", std::process::id()));
    let vsix = match given {
        Some(file) => file,
        None => {
            std::fs::create_dir_all(&temp).map_err(|e| Error::new(e.to_string()))?;
            let file = temp.join("review-base.vsix");
            crate::install::download_vsix(&file)
                .map_err(|e| Error::new(format!("{e} RB_VSIX names one for rb web --full.")))?;
            file
        }
    };
    let out = Command::new(&server.bin)
        .arg("--install-extension")
        .arg(&vsix)
        .arg("--force")
        .arg(if server.code_server {
            "--user-data-dir"
        } else {
            "--server-data-dir"
        })
        .arg(data)
        .arg("--extensions-dir")
        .arg(extensions)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::new(format!("Couldn't run {}: {e}", server.bin.display())))?;
    let _ = std::fs::remove_dir_all(&temp);
    if !out.status.success() {
        return Err(Error::new(format!(
            "{} couldn't install rb's extension: {}",
            server.name(),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let _ = std::fs::write(&marker, version);
    Ok(())
}

/// Settings for the server's machine: the extension finds this rb,
/// nothing reports to anyone, and the window holds only the folder tree
/// and the files. Others already there are kept.
fn settings(server: &Server, data: &Path) -> Result<(), Error> {
    if server.code_server {
        // code-server reads both; the browser's window, the User ones.
        settings_in(&data.join("Machine"))?;
        return settings_in(&data.join("User"));
    }
    settings_in(&data.join("data/Machine"))
}

fn settings_in(dir: &Path) -> Result<(), Error> {
    std::fs::create_dir_all(dir).map_err(|e| Error::new(e.to_string()))?;
    let file = dir.join("settings.json");
    let mut value = match std::fs::read_to_string(&file) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(map)) => Value::Object(map),
            // With comments, say: someone's own, so leave it.
            _ => return Ok(()),
        },
        Err(_) => json!({}),
    };
    if let Ok(exe) = std::env::current_exe() {
        value["reviewBase.rbPath"] = json!(exe);
    }
    value["telemetry.telemetryLevel"] = json!("off");
    // Only the folder tree and the files: no chat, no activity bar, no
    // git of VS Code's own (rb's list of files to review stays), and no
    // Restricted Mode banner, though Restricted Mode itself stays on.
    // Anyone's own choice for these is kept.
    for (key, default) in [
        ("chat.disableAIFeatures", json!(true)),
        ("chat.commandCenter.enabled", json!(false)),
        ("workbench.secondarySideBar.defaultVisibility", json!("hidden")),
        ("workbench.activityBar.location", json!("hidden")),
        ("workbench.startupEditor", json!("none")),
        ("workbench.tips.enabled", json!(false)),
        ("security.workspace.trust.banner", json!("never")),
        ("security.workspace.trust.startupPrompt", json!("never")),
        ("git.enabled", json!(false)),
        ("explorer.openEditors.visible", json!(0)),
    ] {
        if value.get(key).is_none() {
            value[key] = default;
        }
    }
    let text = serde_json::to_string_pretty(&value).map_err(|e| Error::new(e.to_string()))?;
    std::fs::write(&file, text).map_err(|e| Error::new(format!("Couldn't write {}: {e}", file.display())))
}

/// Whether code-server answers on its socket.
#[cfg(unix)]
fn socket_answers(socket: &Path) -> bool {
    let Ok(mut stream) = std::os::unix::net::UnixStream::connect(socket) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    if stream
        .write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut answer = [0u8; 5];
    stream.read_exact(&mut answer).is_ok() && &answer == b"HTTP/"
}

#[cfg(not(unix))]
fn socket_answers(_: &Path) -> bool {
    false
}

/// The name of the cookie that carries the token after the first visit.
const COOKIE: &str = "rb-full";

/// rb's door in front of code-server: it lets a browser in once it has
/// brought the token, and passes everything after that through unread.
#[cfg(unix)]
struct Gate {
    token: String,
    port: u16,
    socket: PathBuf,
}

/// What the gate does with a request.
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    /// The token came in the address: keep it in a cookie and drop it
    /// from the address.
    Remember(String),
    Pass,
    Refuse,
}

#[cfg(unix)]
impl Gate {
    fn serve(self, listener: TcpListener) {
        let gate = std::sync::Arc::new(self);
        for stream in listener.incoming().flatten() {
            let gate = gate.clone();
            std::thread::spawn(move || {
                let _ = gate.handle(stream);
            });
        }
    }

    fn handle(&self, mut client: TcpStream) -> std::io::Result<()> {
        let _ = client.set_nodelay(true);
        client.set_read_timeout(Some(Duration::from_secs(30)))?;
        // The request's head, and whatever came after it in the same read.
        let mut head = Vec::new();
        let mut buffer = [0u8; 8192];
        let end = loop {
            let n = client.read(&mut buffer)?;
            if n == 0 {
                return Ok(());
            }
            head.extend_from_slice(&buffer[..n]);
            if let Some(at) = head.windows(4).position(|w| w == b"\r\n\r\n") {
                break at + 4;
            }
            if head.len() > 64 << 10 {
                return answer(&mut client, "431 Request Header Fields Too Large", "");
            }
        };
        let text = String::from_utf8_lossy(&head[..end]).into_owned();
        match verdict(&text, &self.token, self.port) {
            Verdict::Refuse => answer(
                &mut client,
                "403 Forbidden",
                "This is rb web --full. Open the address rb printed, with its token.\n",
            ),
            Verdict::Remember(location) => {
                let response = format!(
                    "HTTP/1.1 302 Found\r\nLocation: {location}\r\nSet-Cookie: {COOKIE}={}; Path=/; HttpOnly; SameSite=Strict\r\n\
                     Cache-Control: no-store\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    self.token
                );
                client.write_all(response.as_bytes())
            }
            Verdict::Pass => {
                client.set_read_timeout(None)?;
                let mut server = std::os::unix::net::UnixStream::connect(&self.socket)?;
                server.write_all(&head)?;
                let mut upstream = server.try_clone()?;
                let mut downstream = client.try_clone()?;
                let up = std::thread::spawn(move || {
                    let _ = std::io::copy(&mut downstream, &mut upstream);
                    let _ = upstream.shutdown(std::net::Shutdown::Write);
                });
                let _ = std::io::copy(&mut server, &mut client);
                let _ = client.shutdown(std::net::Shutdown::Both);
                let _ = up.join();
                Ok(())
            }
        }
    }
}

#[cfg(unix)]
fn answer(client: &mut TcpStream, status: &str, body: &str) -> std::io::Result<()> {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    client.write_all(response.as_bytes())
}

/// Reads a request's head: only this computer's own pages, by the name
/// rb printed, with the token in the address or in the cookie.
fn verdict(head: &str, token: &str, port: u16) -> Verdict {
    let mut lines = head.split("\r\n");
    let Some(target) = lines.next().and_then(|line| line.split(' ').nth(1)) else {
        return Verdict::Refuse;
    };
    let mut host = None;
    let mut cookie_ok = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("host") {
            host = Some(value.to_string());
        } else if name.eq_ignore_ascii_case("cookie") {
            cookie_ok |= value
                .split(';')
                .filter_map(|pair| pair.trim().split_once('='))
                .any(|(k, v)| k == COOKIE && same(v, token));
        }
    }
    // A page elsewhere can't reach this by another name for 127.0.0.1.
    let ours = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !host.is_some_and(|h| ours.contains(&h)) {
        return Verdict::Refuse;
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut given = None;
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .filter(|pair| match pair.strip_prefix("tkn=") {
            Some(value) => {
                given = Some(value);
                false
            }
            None => true,
        })
        .collect();
    match given {
        Some(value) if same(value, token) && path.starts_with('/') => {
            let location = if kept.is_empty() {
                path.to_string()
            } else {
                format!("{path}?{}", kept.join("&"))
            };
            Verdict::Remember(location)
        }
        Some(_) => Verdict::Refuse,
        None if cookie_ok => Verdict::Pass,
        None => Verdict::Refuse,
    }
}

/// Compares in time that doesn't depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "abc123";

    fn head(target: &str, host: &str, cookie: Option<&str>) -> String {
        let cookie = cookie.map(|c| format!("Cookie: {c}\r\n")).unwrap_or_default();
        format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n{cookie}\r\n")
    }

    #[test]
    fn the_token_in_the_address_becomes_a_cookie() {
        assert_eq!(
            verdict(&head("/?tkn=abc123&folder=/a", "127.0.0.1:9", None), T, 9),
            Verdict::Remember("/?folder=/a".into())
        );
        assert_eq!(
            verdict(&head("/?tkn=abc123", "localhost:9", None), T, 9),
            Verdict::Remember("/".into())
        );
    }

    #[test]
    fn only_the_token_lets_anyone_in() {
        assert_eq!(verdict(&head("/", "127.0.0.1:9", None), T, 9), Verdict::Refuse);
        assert_eq!(
            verdict(&head("/?tkn=abc124", "127.0.0.1:9", None), T, 9),
            Verdict::Refuse
        );
        assert_eq!(
            verdict(&head("/", "127.0.0.1:9", Some("rb-full=nope")), T, 9),
            Verdict::Refuse
        );
        assert_eq!(
            verdict(&head("/x", "127.0.0.1:9", Some("a=b; rb-full=abc123")), T, 9),
            Verdict::Pass
        );
    }

    #[test]
    fn another_name_for_this_computer_is_refused() {
        assert_eq!(
            verdict(&head("/", "evil.example:9", Some("rb-full=abc123")), T, 9),
            Verdict::Refuse
        );
        assert_eq!(
            verdict(&head("/", "127.0.0.1:8", Some("rb-full=abc123")), T, 9),
            Verdict::Refuse
        );
    }
}
