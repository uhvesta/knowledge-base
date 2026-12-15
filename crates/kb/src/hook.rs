//! `kb hook stop`: Claude Code's Stop hook, which keeps the Knowledge Base
//! current. When the agent read a note this turn (`kb show`, `kb resume`)
//! and is about to finish without having written anything back, the hook
//! stops it once and asks it to update the notes it used.
//!
//! Claude Code passes the hook a JSON object on stdin with the session's
//! transcript path. The transcript is JSON lines; the hook looks at the
//! Bash commands the agent ran since the person's last message.

use serde_json::Value;

/// Commands that read one note, named by their first argument.
const READS: [&str; 2] = ["show", "resume"];

/// Commands that change the vault. Their read-only subcommands (`todo ls`,
/// `comments ls`, …) don't count.
const WRITES: &[&str] = &[
    "new",
    "note",
    "status",
    "archive",
    "unarchive",
    "compact",
    "uncompact",
    "fold",
    "unfold",
    "tag",
    "todo",
    "link",
    "unlink",
    "move-links",
    "attach",
    "detach",
    "move",
    "meta",
    "rename",
    "delete",
    "restore",
    "undo",
    "shelve",
    "handoff",
    "due",
    "comments",
    "sync",
];

/// Subcommands that only read, under a command that can write.
const LOOKS: [&str; 4] = ["ls", "list", "show", "status"];

/// Global options that take a value, so the word after them isn't the
/// command.
const VALUED: [&str; 3] = ["--agent", "--vault", "--at"];

/// The Stop hook's answer for the JSON Claude Code passed it: the JSON to
/// print to block the stop, or nothing to let it go.
pub fn stop(input: &str) -> Option<String> {
    let input: Value = serde_json::from_str(input).ok()?;
    // Claude Code sets this when the agent is already going on because of a
    // Stop hook; asking again would never let it finish.
    if input.get("stop_hook_active").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let path = input.get("transcript_path")?.as_str()?;
    let transcript = std::fs::read_to_string(path).ok()?;
    let notes = unrecorded(&transcript)?;
    let reason = format!(
        "You used the Knowledge Base this turn ({}) and haven't written back to it. \
         Before you finish, update the notes you used with what you did, decided or learned: \
         `kb note append <note> --section \"<heading>\" --body -`, `kb todo done`, `kb status set`, \
         `kb link`, or `kb new` for something that deserves its own note. \
         If there's truly nothing new to record, say so in one line and finish.",
        notes.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", ")
    );
    Some(serde_json::json!({ "decision": "block", "reason": reason }).to_string())
}

/// The notes the agent read since the person last wrote, if it wrote
/// nothing to the vault in that time.
pub fn unrecorded(transcript: &str) -> Option<Vec<String>> {
    let mut read: Vec<String> = Vec::new();
    let mut wrote = false;
    for line in transcript.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if is_prompt(&entry) {
            read.clear();
            wrote = false;
            continue;
        }
        for command in bash_commands(&entry) {
            for call in kb_calls(&command) {
                match call {
                    Call::Read(note) => {
                        if !read.iter().any(|n| n.eq_ignore_ascii_case(&note)) {
                            read.push(note);
                        }
                    }
                    Call::Write => wrote = true,
                }
            }
        }
    }
    (!read.is_empty() && !wrote).then_some(read)
}

/// Whether a transcript entry is a message the person typed, which starts
/// a new turn.
fn is_prompt(entry: &Value) -> bool {
    if entry.get("type").and_then(Value::as_str) != Some("user") {
        return false;
    }
    if entry.get("isMeta").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    match entry.pointer("/message/content") {
        Some(Value::String(text)) => !text.trim().is_empty(),
        Some(Value::Array(items)) => {
            items
                .iter()
                .any(|i| i.get("type").and_then(Value::as_str) == Some("text"))
                && !items
                    .iter()
                    .any(|i| i.get("type").and_then(Value::as_str) == Some("tool_result"))
        }
        _ => false,
    }
}

/// The shell commands an assistant entry ran through its Bash tool.
fn bash_commands(entry: &Value) -> Vec<String> {
    if entry.get("type").and_then(Value::as_str) != Some("assistant") {
        return Vec::new();
    }
    let Some(Value::Array(items)) = entry.pointer("/message/content") else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|i| i.get("type").and_then(Value::as_str) == Some("tool_use"))
        .filter(|i| i.get("name").and_then(Value::as_str) == Some("Bash"))
        .filter_map(|i| i.pointer("/input/command").and_then(Value::as_str))
        .map(str::to_string)
        .collect()
}

#[derive(Debug, PartialEq)]
enum Call {
    Read(String),
    Write,
}

/// The kb commands in a shell command line, as reads and writes.
fn kb_calls(command: &str) -> Vec<Call> {
    let mut calls = Vec::new();
    for words in commands(command) {
        let Some(start) = words.iter().position(|w| w == "kb" || w.ends_with("/kb")) else {
            continue;
        };
        let mut rest = words[start + 1..].iter();
        let mut args: Vec<&str> = Vec::new();
        let mut dry = false;
        while let Some(word) = rest.next() {
            if VALUED.contains(&word.as_str()) {
                rest.next();
            } else if word == "--dry-run" {
                dry = true;
            } else if !word.starts_with('-') {
                args.push(word);
            }
        }
        let Some((name, after)) = args.split_first() else {
            continue;
        };
        if READS.contains(name) {
            if let Some(note) = after.first() {
                calls.push(Call::Read(note.to_string()));
            }
        } else if WRITES.contains(name) && !dry {
            let looks = matches!(*name, "todo" | "comments" | "tag" | "note")
                && after.first().is_none_or(|sub| LOOKS.contains(sub));
            if !looks {
                calls.push(Call::Write);
            }
        }
    }
    calls
}

/// Splits a shell command line into its simple commands, each as words,
/// with quotes taken off. Good enough to find kb's arguments; not a shell.
fn commands(line: &str) -> Vec<Vec<String>> {
    let mut all: Vec<Vec<String>> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = line.chars().peekable();
    let end_word = |word: &mut String, in_word: &mut bool, words: &mut Vec<String>| {
        if *in_word {
            words.push(std::mem::take(word));
            *in_word = false;
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                    word.push(c);
                }
            }
            '"' => {
                in_word = true;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => {
                            if let Some(next) = chars.next() {
                                word.push(next);
                            }
                        }
                        c => word.push(c),
                    }
                }
            }
            '\\' => {
                if let Some(next) = chars.next()
                    && next != '\n'
                {
                    in_word = true;
                    word.push(next);
                }
            }
            ';' | '&' | '|' | '\n' | '(' | ')' | '`' => {
                end_word(&mut word, &mut in_word, &mut words);
                if !words.is_empty() {
                    all.push(std::mem::take(&mut words));
                }
            }
            c if c.is_whitespace() => end_word(&mut word, &mut in_word, &mut words),
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    end_word(&mut word, &mut in_word, &mut words);
    if !words.is_empty() {
        all.push(words);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(text: &str) -> String {
        serde_json::json!({ "type": "user", "message": { "role": "user", "content": text } }).to_string()
    }

    fn bash(command: &str) -> String {
        serde_json::json!({
            "type": "assistant",
            "message": { "role": "assistant", "content": [
                { "type": "tool_use", "id": "t", "name": "Bash", "input": { "command": command } }
            ] }
        })
        .to_string()
    }

    fn result() -> String {
        serde_json::json!({
            "type": "user",
            "message": { "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": "t", "content": "ok" }
            ] }
        })
        .to_string()
    }

    #[test]
    fn splits_command_lines_into_words() {
        assert_eq!(
            commands(r#"cd x && kb show "Sync engine" --json; echo 'a b'|wc"#),
            vec![
                vec!["cd", "x"],
                vec!["kb", "show", "Sync engine", "--json"],
                vec!["echo", "a b"],
                vec!["wc"],
            ]
        );
    }

    #[test]
    fn tells_reads_from_writes() {
        assert_eq!(
            kb_calls("kb --vault ~/kb show Plan --json"),
            vec![Call::Read("Plan".into())]
        );
        assert_eq!(
            kb_calls("kb resume 'Sync engine'"),
            vec![Call::Read("Sync engine".into())]
        );
        assert_eq!(kb_calls("kb show --at 1a2b Plan"), vec![Call::Read("Plan".into())]);
        assert_eq!(
            kb_calls("kb note append Plan --section Progress --body 'Shipped it'"),
            vec![Call::Write]
        );
        assert_eq!(kb_calls("kb todo done Plan 1"), vec![Call::Write]);
        assert_eq!(kb_calls("kb todo ls Plan"), vec![]);
        assert_eq!(kb_calls("kb --dry-run status set Plan done"), vec![]);
        assert_eq!(kb_calls("kb find sync && kb ls --status active"), vec![]);
        assert_eq!(kb_calls("~/.cargo/bin/kb new 'Later' --json"), vec![Call::Write]);
        assert_eq!(kb_calls("echo kb"), vec![]);
    }

    #[test]
    fn asks_only_when_this_turn_read_a_note_and_wrote_nothing() {
        let read = [prompt("fix the bug"), bash("kb show Plan --json"), result()].join("\n");
        assert_eq!(unrecorded(&read), Some(vec!["Plan".to_string()]));

        let wrote = [
            read.clone(),
            bash("kb --agent claude note append Plan --section Progress --body -"),
            result(),
        ]
        .join("\n");
        assert_eq!(unrecorded(&wrote), None);

        // A new message from the person starts over.
        let later = [wrote.clone(), prompt("thanks"), bash("git status"), result()].join("\n");
        assert_eq!(unrecorded(&later), None);
        let again = [later, bash("kb resume Plan"), result()].join("\n");
        assert_eq!(unrecorded(&again), Some(vec!["Plan".to_string()]));

        // No kb at all, nothing to ask.
        let none = [prompt("hi"), bash("ls"), result()].join("\n");
        assert_eq!(unrecorded(&none), None);
    }

    #[test]
    fn never_asks_twice_in_a_row() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        std::fs::write(&path, [prompt("go"), bash("kb show Plan"), result()].join("\n")).unwrap();
        let input =
            |active: bool| serde_json::json!({ "transcript_path": path, "stop_hook_active": active }).to_string();
        let blocked: Value = serde_json::from_str(&stop(&input(false)).unwrap()).unwrap();
        assert_eq!(blocked["decision"], "block");
        assert!(blocked["reason"].as_str().unwrap().contains("\"Plan\""));
        assert_eq!(stop(&input(true)), None);
    }
}
