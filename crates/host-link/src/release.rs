//! The tool's release for another system: `NAME-VERSION-TARGET.tar.gz`
//! from the project's GitHub releases, checked against the release's
//! SHA256SUMS before anything in it is used.

use std::io::Read;
use std::path::PathBuf;

use crate::{Error, Tool};

/// Where releases are published.
pub const RELEASES: &str = "https://github.com/uhvesta/knowledge-base/releases/download";

/// The release target for a system as `uname -sm` prints it.
pub fn target_for(uname: &str) -> Option<&'static str> {
    let mut words = uname.split_whitespace();
    let os = words.next()?.to_ascii_lowercase();
    let arch = words.next()?.to_ascii_lowercase();
    match (os.as_str(), arch.as_str()) {
        ("linux", "x86_64" | "amd64") => Some("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64" | "arm64") => Some("aarch64-unknown-linux-gnu"),
        ("darwin", "arm64" | "aarch64") => Some("aarch64-apple-darwin"),
        ("darwin", "x86_64") => Some("x86_64-apple-darwin"),
        _ => None,
    }
}

/// This computer's own target, in the same words.
pub fn own_target() -> Option<&'static str> {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    target_for(&format!("{os} {}", std::env::consts::ARCH))
}

/// The tool's binary from its release for `target`. `KB_RELEASES` (or the
/// tool's own name for it) points at a copy of the releases instead.
/// Kept in `cache`, so the next computer of that kind needs no download.
pub fn fetch(tool: &Tool, target: &str, cache: Option<PathBuf>) -> Result<Vec<u8>, Error> {
    let var = format!("{}_RELEASES", tool.name.to_ascii_uppercase());
    let base = std::env::var(var).unwrap_or_else(|_| format!("{RELEASES}/v{}", tool.version));
    fetch_from(&base, tool.name, tool.version, target, cache)
}

pub fn fetch_from(
    base: &str,
    name: &str,
    version: &str,
    target: &str,
    cache: Option<PathBuf>,
) -> Result<Vec<u8>, Error> {
    let fail = |detail: String| Error::new(format!("couldn't get {name} {version} for {target}: {detail}"));
    if let Some(bytes) = cache.as_ref().and_then(|c| std::fs::read(c).ok()) {
        return Ok(bytes);
    }
    let archive = format!("{name}-{version}-{target}.tar.gz");
    let agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_connect(Some(std::time::Duration::from_secs(15)))
        .build()
        .new_agent();
    let get = |file: &str| -> Result<Vec<u8>, Error> {
        let url = format!("{}/{file}", base.trim_end_matches('/'));
        let response = agent.get(&url).call().map_err(|e| fail(format!("{url}: {e}")))?;
        let mut bytes = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(200 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|e| fail(format!("{url}: {e}")))?;
        Ok(bytes)
    };
    let sums = String::from_utf8(get("SHA256SUMS")?).map_err(|e| fail(e.to_string()))?;
    let want = sums
        .lines()
        .find_map(|line| {
            let (sum, file) = line.split_once(char::is_whitespace)?;
            (file.trim().trim_start_matches('*') == archive).then(|| sum.trim().to_ascii_lowercase())
        })
        .ok_or_else(|| fail(format!("the release's SHA256SUMS doesn't list {archive}")))?;
    let tarball = get(&archive)?;
    if sha256(&tarball) != want {
        return Err(fail(format!(
            "{archive} doesn't match its checksum, so {name} won't use it"
        )));
    }
    let mut entries = tar::Archive::new(flate2::read::GzDecoder::new(&tarball[..]));
    for entry in entries.entries().map_err(|e| fail(e.to_string()))? {
        let mut entry = entry.map_err(|e| fail(e.to_string()))?;
        let is_it = entry
            .path()
            .ok()
            .and_then(|p| p.file_name().map(|n| n == name))
            .unwrap_or(false);
        if is_it {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).map_err(|e| fail(e.to_string()))?;
            if let Some(cache) = cache {
                if let Some(dir) = cache.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(&cache, &bytes);
            }
            return Ok(bytes);
        }
    }
    Err(fail(format!("{archive} has no {name} in it")))
}

pub fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn picks_the_release_for_each_system() {
        assert_eq!(target_for("Linux x86_64"), Some("x86_64-unknown-linux-gnu"));
        assert_eq!(target_for("Linux aarch64\n"), Some("aarch64-unknown-linux-gnu"));
        assert_eq!(target_for("Darwin arm64"), Some("aarch64-apple-darwin"));
        assert_eq!(target_for("Darwin x86_64"), Some("x86_64-apple-darwin"));
        assert_eq!(target_for("FreeBSD amd64"), None);
        assert!(own_target().is_some());
    }

    /// Serves `files` over HTTP on a port of its own, for a few requests.
    fn serve(files: Vec<(String, Vec<u8>)>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(8) {
                let mut stream = stream.unwrap();
                let mut request = [0u8; 2048];
                let n = stream.read(&mut request).unwrap_or(0);
                let line = String::from_utf8_lossy(&request[..n])
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_string();
                let path = line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_string();
                let found = files.iter().find(|(name, _)| *name == path);
                let (status, body) = match found {
                    Some((_, body)) => ("200 OK", body.clone()),
                    None => ("404 Not Found", Vec::new()),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        format!("http://{addr}")
    }

    fn tarball(name: &str, binary: &[u8]) -> Vec<u8> {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        {
            let mut tar = tar::Builder::new(&mut gz);
            let mut header = tar::Header::new_gnu();
            header.set_size(binary.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            tar.append_data(&mut header, format!("{name}-9.9.9-aarch64-apple-darwin/{name}"), binary)
                .unwrap();
            tar.finish().unwrap();
        }
        gz.finish().unwrap()
    }

    #[test]
    fn gets_another_systems_binary_from_the_release_and_checks_it() {
        for name in ["kb", "rb"] {
            let archive = tarball(name, b"#!a binary for a mac");
            let file = format!("{name}-9.9.9-aarch64-apple-darwin.tar.gz");
            let sums = format!(
                "{}  {file}\n{}  {name}-9.9.9-x86_64-pc-windows-msvc.zip\n",
                sha256(&archive),
                "0".repeat(64)
            );
            let base = serve(vec![
                (file.clone(), archive.clone()),
                ("SHA256SUMS".into(), sums.into_bytes()),
            ]);
            let cache = tempfile::tempdir().unwrap();
            let kept = cache.path().join(name);
            let got = fetch_from(&base, name, "9.9.9", "aarch64-apple-darwin", Some(kept.clone())).unwrap();
            assert_eq!(got, b"#!a binary for a mac");
            // Kept, so the next computer of that kind needs no download.
            assert_eq!(std::fs::read(&kept).unwrap(), got);

            // An archive that doesn't match its checksum is refused.
            let sums = format!("{}  {file}\n", "1".repeat(64));
            let base = serve(vec![(file, archive), ("SHA256SUMS".into(), sums.into_bytes())]);
            let err = fetch_from(&base, name, "9.9.9", "aarch64-apple-darwin", None).unwrap_err();
            assert!(err.to_string().contains("checksum"), "{err}");

            // A release without that system says so.
            let err = fetch_from(&base, name, "9.9.9", "x86_64-apple-darwin", None).unwrap_err();
            assert!(err.to_string().contains("doesn't list"), "{err}");
        }
    }

    /// The real release, over the internet: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn gets_a_published_release() {
        // KB_TEST_RELEASES can point at a copy, where GitHub is out of reach.
        let base = std::env::var("KB_TEST_RELEASES").unwrap_or_else(|_| format!("{RELEASES}/v0.2.11"));
        let kb = fetch_from(&base, "kb", "0.2.11", "aarch64-apple-darwin", None).unwrap();
        // A Mach-O binary for arm64.
        assert_eq!(&kb[..4], &[0xcf, 0xfa, 0xed, 0xfe]);
    }
}
