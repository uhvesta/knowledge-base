//! The web app's files: built into `kb` at release time, read from a
//! folder while developing, or a short placeholder page when neither.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use axum::body::Bytes;

include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));

#[derive(Debug, Clone)]
pub enum WebAssets {
    /// Files from a folder, read on each request (`kb serve --web-dir`).
    Dir(PathBuf),
    /// Files built into the binary from `KB_WEB_DIST`.
    Embedded,
}

impl WebAssets {
    /// The bundle built into this binary, if it was built with one.
    pub fn embedded() -> Option<WebAssets> {
        (!EMBEDDED.is_empty()).then_some(WebAssets::Embedded)
    }

    /// Looks up a file by its URL path; `""` is `index.html`. A build may
    /// keep a large file only gzipped, as `name.gz`: it goes out as is to a
    /// browser that takes gzip, and unpacked to anything else.
    pub fn get(&self, path: &str, takes_gzip: bool) -> Option<Asset> {
        let path = if path.is_empty() { "index.html" } else { path };
        let mime = mime(path);
        if let Some(bytes) = self.file(path) {
            return Some(Asset {
                bytes,
                mime,
                gzipped: false,
            });
        }
        if let Some(packed) = self.file(&format!("{path}.gz")) {
            if takes_gzip {
                return Some(Asset {
                    bytes: packed,
                    mime,
                    gzipped: true,
                });
            }
            let mut bytes = Vec::new();
            flate2::read::GzDecoder::new(&packed[..]).read_to_end(&mut bytes).ok()?;
            return Some(Asset {
                bytes: Bytes::from(bytes),
                mime,
                gzipped: false,
            });
        }
        (path == "index.html").then(|| Asset {
            bytes: Bytes::from_static(PLACEHOLDER.as_bytes()),
            mime: "text/html; charset=utf-8",
            gzipped: false,
        })
    }

    fn file(&self, path: &str) -> Option<Bytes> {
        match self {
            WebAssets::Embedded => EMBEDDED
                .iter()
                .find(|(name, _)| *name == path)
                .map(|(_, data)| Bytes::from_static(data)),
            WebAssets::Dir(root) => {
                let relative = Path::new(path);
                // Only plain names inside the folder: no `..`, no absolute paths.
                if !relative.components().all(|c| matches!(c, Component::Normal(_))) {
                    return None;
                }
                std::fs::read(root.join(relative)).ok().map(Bytes::from)
            }
        }
    }
}

/// One of the web app's files, ready to send.
pub struct Asset {
    pub bytes: Bytes,
    pub mime: &'static str,
    /// The bytes are gzipped: send `Content-Encoding: gzip`.
    pub gzipped: bool,
}

fn mime(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, ext)| ext) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    }
}

const PLACEHOLDER: &str = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>Knowledge Base</title>
<style>body{font:15px/1.5 -apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif;max-width:36rem;margin:15vh auto;padding:0 1.5rem;color:#1d1d1f}
@media(prefers-color-scheme:dark){body{background:#1c1c1e;color:#f5f5f7}}code{font-size:13px}</style></head>
<body><h1>Knowledge Base</h1>
<p>The server and its API are running, but this copy of <code>kb</code> was built without the web app.</p>
<p>Release builds include it. From a checkout, build it with <code>scripts/build-web.sh</code> and pass <code>kb serve --web-dir target/web</code>.</p>
</body></html>"#;
