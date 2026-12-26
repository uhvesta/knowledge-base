//! What a pull request opened in rb says about itself: the same sections
//! every time, so a reviewer knows where to look. What goes in each is said
//! here only; the MCP tool and `rb submit --help` both show it.

use crate::Error;

pub struct Section {
    /// Its heading.
    pub name: &'static str,
    /// Its field in the MCP tool, and with dashes its option of `rb submit`.
    pub field: &'static str,
    /// Whether every description has it.
    pub always: bool,
    pub help: &'static str,
}

pub const WHAT: &str = "What's different for whoever uses it. 1 or 2 sentences.";
pub const WHY: &str = "The problem it solves, or who asked for it. 1 or 2 sentences.";
pub const APPROACH: &str = "How it works and which file to read first. Up to 4 bullets.";
pub const FAILS: &str = "Each way it can realistically fail, as \"cause: what happens, what's left behind\". Crashes and data loss first. Up to 4 bullets. Leave it out only if the change adds no new way to fail.";
pub const TRADEOFFS: &str = "What was given up, and for what. Name the option not taken. Leave it out if there's none.";
pub const GOTCHAS: &str = "What would catch someone out later, using or changing it. Leave it out if there's nothing.";
pub const TESTED: &str = "What ran and what it showed. Then what wasn't tested.";

pub const SECTIONS: [Section; 7] = [
    section("What", "what", true, WHAT),
    section("Why", "why", true, WHY),
    section("Approach", "approach", true, APPROACH),
    section("When it fails", "when_it_fails", false, FAILS),
    section("Tradeoffs", "tradeoffs", false, TRADEOFFS),
    section("Gotchas", "gotchas", false, GOTCHAS),
    section("Tested", "tested", true, TESTED),
];

/// How to write them, for whoever does.
pub const RULES: &str = "Describe the change for someone who hasn't seen the task. Put each fact in one section only: it goes wrong while running, when it fails; you could have chosen otherwise, tradeoffs; it catches someone changing or using it later, gotchas; it only explains how the code works, approach. Read the error paths in the code before writing when it fails, and say only what they do; if you didn't check one, say so. Don't list files or retell the diff. If you don't know why, say so rather than make up a reason. Put changes that don't belong to this one under approach, starting \"Also:\". Stay under 150 words, or 200 with when it fails; if you can't, say whether to split it.";

const fn section(name: &'static str, field: &'static str, always: bool, help: &'static str) -> Section {
    Section {
        name,
        field,
        always,
        help,
    }
}

/// The sections someone gave, in the order of [`SECTIONS`].
pub type Given = [Option<String>; SECTIONS.len()];

/// What a submit says about the description.
#[derive(Debug, Default)]
pub struct Words {
    pub sections: Given,
    /// The whole of it as Markdown, with the same sections under headings.
    pub body: Option<String>,
}

impl Words {
    /// The description a review gets, or None to leave it as it is.
    /// Sections that are given take the place of those it has. Without
    /// any, only a review that's `open` already goes through.
    pub fn onto(self, had: Option<&str>, open: bool) -> Result<Option<String>, Error> {
        let given = self.sections.iter().any(Option::is_some);
        if given && self.body.is_some() {
            return Err(Error::new("Give the sections or the whole body, not both."));
        }
        if !given && self.body.is_none() {
            return if open { Ok(None) } else { Err(lacks(&needed(|_| false))) };
        }
        if let Some(body) = self.body {
            let (before, all) = read(&body);
            check(&all)?;
            return Ok(Some(write(&before, &all)));
        }
        let (_, mut all) = read(had.unwrap_or_default());
        for (to, new) in all.iter_mut().zip(self.sections) {
            if let Some(new) = new {
                *to = Some(new);
            }
        }
        check(&all)?;
        Ok(Some(write("", &all)))
    }
}

fn needed(has: impl Fn(usize) -> bool) -> Vec<&'static Section> {
    let all = SECTIONS.iter().enumerate();
    all.filter(|(i, s)| s.always && !has(*i)).map(|(_, s)| s).collect()
}

fn check(all: &Given) -> Result<(), Error> {
    let missing = needed(|i| all[i].as_deref().is_some_and(|t| !says_nothing(t)));
    if missing.is_empty() {
        Ok(())
    } else {
        Err(lacks(&missing))
    }
}

fn lacks(missing: &[&Section]) -> Error {
    let mut text = String::from("The description needs:");
    for s in missing {
        text.push_str(&format!("\n- {}: {}", s.field, s.help));
    }
    Error::new(text)
}

fn says_nothing(text: &str) -> bool {
    let said = text.trim().trim_matches(['.', '-', '*', ' ']).to_lowercase();
    said.is_empty() || ["none", "n/a", "nothing"].contains(&said.as_str())
}

/// Which section a line starts, and what stands behind its heading:
/// `**Why:** text`, `**Why**: text` or `## Why`.
fn heading(line: &str) -> Option<(usize, &str)> {
    let line = line.trim_start();
    let from = line.trim_start_matches(['#', '*', ' ']);
    if from.len() == line.len() {
        return None;
    }
    let i = SECTIONS.iter().position(|s| {
        let is = from.get(..s.name.len()).is_some_and(|h| h.eq_ignore_ascii_case(s.name));
        is && !from[s.name.len()..].starts_with(|c: char| c.is_alphanumeric())
    })?;
    let rest = &from[SECTIONS[i].name.len()..];
    let text = rest.trim_start_matches(['*', ':', ' ']);
    // A bold sentence that starts with the word isn't a heading.
    let mark = &rest[..rest.len() - text.len()];
    (text.is_empty() || mark.contains(':')).then_some((i, text))
}

/// What stands before the first section, and the sections.
fn read(body: &str) -> (String, Given) {
    let (mut before, mut all) = (String::new(), Given::default());
    let (mut at, mut code) = (None, false);
    for line in body.lines() {
        let head = heading(line).filter(|_| !code);
        code ^= line.trim_start().starts_with("```");
        let text = match head {
            Some((i, text)) => {
                at = Some(i);
                text
            }
            None => line,
        };
        let to = match at {
            Some(i) => all[i].get_or_insert_default(),
            None => &mut before,
        };
        to.push_str(text);
        to.push('\n');
    }
    (before.trim().to_string(), all)
}

/// The sections as Markdown, without those that say nothing.
fn write(before: &str, all: &Given) -> String {
    let mut out: Vec<String> = Vec::new();
    if !before.is_empty() {
        out.push(before.to_string());
    }
    for (s, text) in SECTIONS.iter().zip(all) {
        let Some(text) = text.as_deref().map(str::trim).filter(|t| !says_nothing(t)) else {
            continue;
        };
        // A list or a block of code starts on a line of its own.
        let block = ["- ", "* ", "1. ", "```"].iter().any(|m| text.starts_with(m));
        out.push(format!("**{}:**{}{text}", s.name, if block { "\n" } else { " " }));
    }
    out.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(all: &[(&str, &str)]) -> Words {
        let mut w = Words::default();
        for (field, text) in all {
            let i = SECTIONS.iter().position(|s| s.field == *field).unwrap();
            w.sections[i] = Some((*text).to_string());
        }
        w
    }

    const FOUR: [(&str, &str); 4] = [
        ("tested", "Unit tests."),
        ("what", "Copies are retried."),
        ("why", "Drives fail."),
        ("approach", "- Start at sync.rs"),
    ];
    const SAID: &str = "**What:** Copies are retried.\n\n**Why:** Drives fail.\n\n**Approach:**\n- Start at sync.rs\n\n**Tested:** Unit tests.";

    #[test]
    fn sections_come_in_order_and_empty_ones_are_dropped() {
        let mut all = FOUR.to_vec();
        all.extend([("tradeoffs", "None."), ("gotchas", " ")]);
        assert_eq!(given(&all).onto(None, false).unwrap().unwrap(), SAID);
        let body = Words {
            body: Some(format!("{SAID}\n\n## Gotchas\n\n- n/a\n")),
            ..Words::default()
        };
        assert_eq!(body.onto(None, false).unwrap().unwrap(), SAID);
    }

    #[test]
    fn what_is_missing_is_named_with_what_goes_there() {
        let said = given(&FOUR[1..3]).onto(None, false).unwrap_err().to_string();
        assert!(
            said.contains(&format!("- approach: {APPROACH}\n- tested: {TESTED}")),
            "{said}"
        );
        assert!(!said.contains("- why") && !said.contains("- gotchas"), "{said}");
        assert!(Words::default().onto(None, false).is_err());
        let body = Words {
            body: Some("Retries **twice**.".into()),
            ..Words::default()
        };
        assert!(body.onto(Some(SAID), true).is_err());
    }

    #[test]
    fn an_update_keeps_what_it_doesnt_name() {
        assert_eq!(Words::default().onto(Some("GitHub's own words"), true).unwrap(), None);
        let new = given(&[("tested", "All of it."), ("gotchas", "Slow drives.")]).onto(Some(SAID), true);
        let want = SAID.replace(
            "**Tested:** Unit tests.",
            "**Gotchas:** Slow drives.\n\n**Tested:** All of it.",
        );
        assert_eq!(new.unwrap().unwrap(), want);
    }
}
