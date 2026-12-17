//! `rb web --full`: the whole of VS Code in the browser, with rb's
//! extension, for when rb web's light page isn't enough. It runs
//! openvscode-server, the open-source VS Code server, which rb downloads
//! once into its own folder, checks against the checksum below, and keeps
//! beside the rb extension of the same version as rb.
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

    let port = match TcpListener::bind(("127.0.0.1", wanted)) {
        Ok(listener) => listener.local_addr().map_err(|e| Error::new(e.to_string()))?.port(),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            return Err(Error::new(format!(
                "Port {wanted} is in use here. --port picks another."
            )));
        }
        Err(e) => return Err(Error::new(format!("Couldn't listen on 127.0.0.1:{wanted}: {e}"))),
    };

    let server = server(&home)?;
    let data = home.join("data");
    let extensions = home.join("extensions");
    extension(&server, &data, &extensions)?;
    settings(&data)?;

    let log_path = home.join("server.log");
    let log = std::fs::File::create(&log_path)
        .map_err(|e| Error::new(format!("Couldn't write {}: {e}", log_path.display())))?;
    let mut child = Command::new(&server)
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
        .arg(&folder)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| Error::new(e.to_string()))?)
        .stderr(log)
        .spawn()
        .map_err(|e| Error::new(format!("Couldn't start {}: {e}", server.display())))?;
    let started = Instant::now();
    while !answers(port) {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(Error::new(format!(
                "openvscode-server stopped ({status}) before it was ready. What it said is in {}.",
                log_path.display()
            )));
        }
        if started.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            return Err(Error::new(format!(
                "openvscode-server didn't start within a minute. What it said is in {}.",
                log_path.display()
            )));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = std::fs::write(&running, json!({ "port": port, "pid": child.id() }).to_string());

    let url = address(port, &token, &folder);
    if options.json {
        println!("{}", json!({ "port": port, "url": url, "full": true }));
    } else {
        println!(
            "rb web --full: VS Code {VERSION} with rb's extension, on 127.0.0.1:{port}, for this computer only.\n\n\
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
    if options.lifeline {
        // The far end of `rb web --ssh` closes stdin when it stops.
        let pid = child.id();
        let running = running.clone();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                if line.is_err() {
                    break;
                }
            }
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
        Some(status) if !status.success() => Err(Error::new(format!(
            "openvscode-server stopped ({status}). What it said is in {}.",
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

/// openvscode-server's own command, downloaded and checked the first time.
fn server(home: &Path) -> Result<PathBuf, Error> {
    if !cfg!(target_os = "linux") {
        return Err(Error::new(
            "rb web --full runs openvscode-server, which is only built for Linux. From here, \
             `rb web --full --ssh HOST` runs it on a Linux computer and forwards it to this one; \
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
        return Ok(bin);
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
    crate::install::download(&url, &partial, 512 << 20)?;
    let got = sha256(&partial)?;
    if got != sum {
        let _ = std::fs::remove_file(&partial);
        return Err(Error::new(format!(
            "The download of {url} isn't the file rb expects: its SHA-256 is {got}, not {sum}. \
             rb didn't use it. Try again; if it keeps happening, tell rb's maintainers."
        )));
    }
    std::fs::create_dir_all(&unpacked).map_err(|e| Error::new(e.to_string()))?;
    let untar = Command::new("tar")
        .arg("-xzf")
        .arg(&partial)
        .arg("-C")
        .arg(&unpacked)
        .args(["--strip-components", "1"])
        .stdin(Stdio::null())
        .status()
        .map_err(|e| Error::new(format!("Couldn't run tar: {e}")))?;
    let _ = std::fs::remove_file(&partial);
    if !untar.success() || !unpacked.join("bin/openvscode-server").is_file() {
        let _ = std::fs::remove_dir_all(&unpacked);
        return Err(Error::new(format!("Couldn't unpack {file_name}.")));
    }
    std::fs::rename(&unpacked, &dir).map_err(|e| Error::new(format!("Couldn't move it into place: {e}")))?;
    Ok(bin)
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
fn extension(server: &Path, data: &Path, extensions: &Path) -> Result<(), Error> {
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
    let out = Command::new(server)
        .arg("--install-extension")
        .arg(&vsix)
        .arg("--force")
        .arg("--server-data-dir")
        .arg(data)
        .arg("--extensions-dir")
        .arg(extensions)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::new(format!("Couldn't run {}: {e}", server.display())))?;
    let _ = std::fs::remove_dir_all(&temp);
    if !out.status.success() {
        return Err(Error::new(format!(
            "openvscode-server couldn't install rb's extension: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let _ = std::fs::write(&marker, version);
    Ok(())
}

/// Settings for the server's machine: the extension finds this rb,
/// nothing reports to anyone, and the window holds only the folder tree
/// and the files. Others already there are kept.
fn settings(data: &Path) -> Result<(), Error> {
    let dir = data.join("data/Machine");
    std::fs::create_dir_all(&dir).map_err(|e| Error::new(e.to_string()))?;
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
