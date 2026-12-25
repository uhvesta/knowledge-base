fn main() {
    let root = std::env::args().nth(1).unwrap();
    let list = std::process::Command::new("git")
        .args(["-C", &root, "ls-files"])
        .output()
        .unwrap();
    let files: Vec<(String, String)> = String::from_utf8_lossy(&list.stdout)
        .lines()
        .filter(|p| rb_names::reads(p) || p.ends_with("Cargo.toml"))
        .filter_map(|p| Some((p.to_string(), std::fs::read_to_string(format!("{root}/{p}")).ok()?)))
        .collect();
    let t = std::time::Instant::now();
    let index = rb_names::Index::new(files);
    eprintln!("index {:?}", t.elapsed());
    let paths: Vec<String> = index.paths().map(String::from).collect();
    let mut out = String::new();
    for p in &paths {
        for n in index.names(p) {
            let to: Vec<String> = n
                .answer
                .to
                .iter()
                .map(|&d| {
                    let q = index.place(d);
                    format!("{}:{}:{}:{}", q.path, q.line, q.col, q.kind.as_str())
                })
                .collect();
            out += &format!(
                "{p}\t{}\t{}\t{}\t{}{}\t{}\n",
                n.line,
                n.col,
                n.len,
                if n.answer.guess { "g" } else { "" },
                if n.answer.outside { "o" } else { "" },
                to.join("|")
            );
        }
    }
    eprintln!("names {:?}", t.elapsed());
    print!("{out}");
}
