//! What the app's Copy menu puts on the clipboard for a note.

/// The scheme of a note's link, `kb://note/<id>`.
pub const LINK_PREFIX: &str = "kb://note/";

/// A link to a note by its id. `kb` and the app take it wherever they take
/// a note's title or id.
pub fn note_link(id: &str) -> String {
    format!("{LINK_PREFIX}{id}")
}

/// The note's id when `query` is a note's link.
pub fn link_id(query: &str) -> Option<&str> {
    query
        .trim()
        .strip_prefix(LINK_PREFIX)
        .map(|id| id.trim_end_matches('/'))
}

/// One line to paste into an agent's chat: the agent runs it with the kb CLI
/// and reads the note, its links and its open comments.
pub fn agent_prompt(title: &str, id: &str) -> String {
    let title = title.replace('"', "'");
    format!(
        "Read my kb note \"{title}\": kb show {id} --json, and its open comments: kb comments list {id} --open --json"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_names_its_note() {
        let link = note_link("01JF8Q3T7M2Z9W4K6R5N1BXC2D");
        assert_eq!(link, "kb://note/01JF8Q3T7M2Z9W4K6R5N1BXC2D");
        assert_eq!(link_id(&link), Some("01JF8Q3T7M2Z9W4K6R5N1BXC2D"));
        assert_eq!(link_id("Sync engine design"), None);
    }

    #[test]
    fn the_agent_line_runs_the_cli() {
        let line = agent_prompt("Say \"hi\"", "01ABC");
        assert_eq!(
            line,
            "Read my kb note \"Say 'hi'\": kb show 01ABC --json, and its open comments: kb comments list 01ABC --open --json"
        );
    }
}
