//! Which file an import means: `./sync` in TypeScript, `app.sync` in Python,
//! `example.com/shop/sync` in Go.

use std::collections::HashMap;

use crate::model::Lang;
use crate::{clean, join};

/// The endings TypeScript and JavaScript leave out, the likeliest first.
const ENDINGS: [&str; 10] = ["ts", "tsx", "d.ts", "js", "jsx", "mts", "cts", "mjs", "cjs", "d.mts"];

/// What says how to find files besides the files themselves.
pub fn is_manifest(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    matches!(name, "Cargo.toml" | "package.json" | "go.mod" | "jsconfig.json")
        || (name.starts_with("tsconfig") && name.ends_with(".json"))
}

#[derive(Default)]
pub struct Places {
    /// tsconfig's `paths`: where it is, what an import starts with, what it
    /// ends with, and what those become.
    aliases: Vec<(String, String, String, Vec<String>)>,
    /// tsconfig's `baseUrl`.
    bases: Vec<String>,
    /// The checkout's own packages: the name, the folder, the first files.
    packages: Vec<(String, String, Vec<String>)>,
    /// go.mod's module, and its folder.
    modules: Vec<(String, String)>,
    /// Go's packages: the files of each folder.
    pub folders: HashMap<String, Vec<u32>>,
    /// Python's modules by their last name.
    python: HashMap<String, Vec<String>>,
}

pub fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// JSON with comments and trailing commas, as a tsconfig has them.
fn json(text: &str) -> Option<serde_json::Value> {
    if let Ok(value) = serde_json::from_str(text) {
        return Some(value);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' if quoted => {
                out.push(c);
                out.extend(chars.next());
                continue;
            }
            '"' => quoted = !quoted,
            '/' if !quoted && chars.peek() == Some(&'/') => {
                while chars.peek().is_some_and(|&c| c != '\n') {
                    chars.next();
                }
                continue;
            }
            '/' if !quoted && chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                continue;
            }
            '}' | ']' if !quoted => {
                let kept = out.trim_end().len();
                if out[..kept].ends_with(',') {
                    out.truncate(kept - 1);
                }
            }
            _ => {}
        }
        out.push(c);
    }
    serde_json::from_str(&out).ok()
}

impl Places {
    pub fn new<'a>(manifests: &[(String, String)], paths: impl Iterator<Item = &'a str>) -> Places {
        let mut places = Places::default();
        for (path, text) in manifests {
            let dir = folder(path);
            let name = path.rsplit('/').next().unwrap_or(path);
            match name {
                "go.mod" => {
                    let module = text
                        .lines()
                        .find_map(|l| l.trim().strip_prefix("module"))
                        .map(|m| m.trim().trim_matches('"').to_string());
                    if let Some(module) = module {
                        places.modules.push((module, dir.into()));
                    }
                }
                "Cargo.toml" => {}
                "package.json" => places.package(dir, text),
                _ => places.config(dir, text),
            }
        }
        // The nearest config to a file comes first when there are several.
        places
            .aliases
            .sort_by_key(|a| std::cmp::Reverse((a.0.len(), a.1.len())));
        places.modules.sort_by_key(|m| std::cmp::Reverse(m.0.len()));
        for (i, path) in paths.enumerate() {
            match Lang::of(path) {
                Some(Lang::Go) => places.folders.entry(folder(path).into()).or_default().push(i as u32),
                Some(Lang::Python) => {
                    let stem = path.trim_end_matches("i").trim_end_matches(".py");
                    let module = stem.strip_suffix("/__init__").unwrap_or(stem);
                    let last = module.rsplit('/').next().unwrap_or(module);
                    places.python.entry(last.into()).or_default().push(module.into());
                }
                _ => {}
            }
        }
        places
    }

    fn package(&mut self, dir: &str, text: &str) {
        let Some(doc) = json(text) else { return };
        let Some(name) = doc["name"].as_str() else { return };
        let mut first = Vec::new();
        for key in ["source", "types", "typings", "module", "main"] {
            first.extend(doc[key].as_str().map(|p| clean(&join(dir, p))));
        }
        // `exports` can be one file, or say one for each way it's brought in.
        fn all(value: &serde_json::Value, out: &mut Vec<String>) {
            match value {
                serde_json::Value::String(s) => out.push(s.clone()),
                serde_json::Value::Object(o) => o.values().for_each(|v| all(v, out)),
                _ => {}
            }
        }
        let mut exports = Vec::new();
        all(doc["exports"].get(".").unwrap_or(&doc["exports"]), &mut exports);
        first.extend(exports.iter().take(8).map(|p| clean(&join(dir, p))));
        self.packages.push((name.into(), dir.into(), first));
    }

    fn config(&mut self, dir: &str, text: &str) {
        let Some(doc) = json(text) else { return };
        let options = &doc["compilerOptions"];
        let base = options["baseUrl"].as_str().map(|b| clean(&join(dir, b)));
        if let Some(paths) = options["paths"].as_object() {
            let from = base.clone().unwrap_or_else(|| dir.into());
            for (key, to) in paths {
                let (start, end) = key.split_once('*').unwrap_or((key, ""));
                let to = to
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| t.as_str())
                    .map(|t| clean(&join(&from, t)))
                    .collect();
                self.aliases.push((dir.into(), start.into(), end.into(), to));
            }
        }
        self.bases.extend(base);
    }

    /// The file `spec` means in the file `from`.
    pub fn find(&self, by_path: &HashMap<String, u32>, from: &str, spec: &str) -> Option<u32> {
        match Lang::of(from)? {
            Lang::Web => self.web(by_path, from, spec),
            Lang::Python => self.python(by_path, from, spec),
            Lang::Go => self.go(spec),
            Lang::Rust => None,
        }
    }

    fn web(&self, by_path: &HashMap<String, u32>, from: &str, spec: &str) -> Option<u32> {
        let file = |path: &str| -> Option<u32> {
            // `./sync.js` is written for `sync.ts`.
            let written = path.rsplit_once('.').filter(|(_, e)| ENDINGS.contains(e));
            if let Some((stem, ext)) = written {
                let source = match ext {
                    "js" | "jsx" => &["ts", "tsx"][..],
                    "mjs" => &["mts"],
                    "cjs" => &["cts"],
                    _ => &[],
                };
                if let Some(&f) = source.iter().find_map(|e| by_path.get(&format!("{stem}.{e}"))) {
                    return Some(f);
                }
            }
            if let Some(&f) = by_path.get(path) {
                return Some(f);
            }
            ENDINGS
                .iter()
                .find_map(|e| by_path.get(&format!("{path}.{e}")))
                .or_else(|| {
                    ENDINGS
                        .iter()
                        .find_map(|e| by_path.get(&join(path, &format!("index.{e}"))))
                })
                .copied()
        };
        if spec.starts_with('.') {
            return file(&clean(&join(folder(from), spec)));
        }
        let near = |dir: &str| dir.is_empty() || from.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'));
        for (dir, start, end, to) in &self.aliases {
            let Some(middle) = spec
                .strip_prefix(start.as_str())
                .and_then(|s| s.strip_suffix(end.as_str()))
            else {
                continue;
            };
            if near(dir)
                && let Some(f) = to.iter().find_map(|t| file(&t.replacen('*', middle, 1)))
            {
                return Some(f);
            }
        }
        for (name, dir, first) in &self.packages {
            let Some(rest) = spec.strip_prefix(name.as_str()) else {
                continue;
            };
            let found = match rest.strip_prefix('/') {
                Some(rest) => file(&join(dir, rest)).or_else(|| file(&join(dir, &format!("src/{rest}")))),
                None if rest.is_empty() => first
                    .iter()
                    .find_map(|p| file(p))
                    .or_else(|| file(&join(dir, "src/index")))
                    .or_else(|| file(&join(dir, "index"))),
                None => None,
            };
            if found.is_some() {
                return found;
            }
        }
        self.bases.iter().filter(|b| near(b)).find_map(|b| file(&join(b, spec)))
    }

    fn python(&self, by_path: &HashMap<String, u32>, from: &str, spec: &str) -> Option<u32> {
        let module = |path: &str| {
            [".py", "/__init__.py", ".pyi", "/__init__.pyi"]
                .iter()
                .find_map(|end| by_path.get(&format!("{path}{end}")))
                .copied()
        };
        let rest = spec.trim_start_matches('.');
        let dots = spec.len() - rest.len();
        if dots > 0 {
            let mut dir = folder(from);
            for _ in 1..dots {
                dir = folder(dir);
            }
            let path = join(dir, &rest.replace('.', "/"));
            return match path.is_empty() {
                true => by_path.get("__init__.py").copied(),
                false => module(&path),
            };
        }
        let path = rest.replace('.', "/");
        let last = path.rsplit('/').next()?;
        // Whatever folder it's run from, the nearest is likeliest.
        let shared = |other: &str| from.bytes().zip(other.bytes()).take_while(|(a, b)| a == b).count();
        self.python
            .get(last)?
            .iter()
            .filter(|m| {
                // `import logging` isn't the `logging` in a package: that's
                // `app.logging`.
                m.strip_suffix(path.as_str()).is_some_and(|dir| {
                    dir.is_empty() || dir.ends_with('/') && !by_path.contains_key(&format!("{dir}__init__.py"))
                })
            })
            .max_by_key(|m| (shared(m), std::cmp::Reverse(m.len())))
            .and_then(|m| module(m))
    }

    fn go(&self, spec: &str) -> Option<u32> {
        self.modules.iter().find_map(|(module, dir)| {
            // Go's own library is written without its module's name.
            let rest = if module == "std" {
                spec
            } else {
                let rest = spec.strip_prefix(module.as_str())?;
                rest.strip_prefix('/').or_else(|| rest.is_empty().then_some(""))?
            };
            self.folders.get(&clean(&join(dir, rest)))?.first().copied()
        })
    }
}
