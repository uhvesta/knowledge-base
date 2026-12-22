//! Numbers and times as the window shows them.

use jiff::{Timestamp, ToSpan, Zoned};

/// `1284` as `1,284`.
pub fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "just now", "2 min ago", "3 h ago", "yesterday", "Dec 12" or
/// "Dec 12, 2025", as an edit time reads beside a note.
pub fn ago(at: Timestamp, now: &Zoned) -> String {
    let seconds = now.timestamp().duration_since(at).as_secs();
    if seconds < 60 {
        return "just now".into();
    }
    if seconds < 3600 {
        return format!("{} min ago", seconds / 60);
    }
    let then = at.to_zoned(now.time_zone().clone());
    if then.date() == now.date() {
        return format!("{} h ago", seconds / 3600);
    }
    if Some(then.date()) == now.date().checked_sub(1.day()).ok() {
        return "yesterday".into();
    }
    day(&then, now)
}

/// "14:02" today, otherwise the day, as history rows show a commit.
pub fn when(at: Timestamp, now: &Zoned) -> String {
    let then = at.to_zoned(now.time_zone().clone());
    if then.date() == now.date() {
        then.strftime("%H:%M").to_string()
    } else {
        day(&then, now)
    }
}

/// "Today 14:02", "Yesterday 23:40" or "Dec 12 18:05", as the history
/// screen dates a version.
pub fn stamp(at: Timestamp, now: &Zoned) -> String {
    let then = at.to_zoned(now.time_zone().clone());
    let time = then.strftime("%H:%M");
    if then.date() == now.date() {
        format!("Today {time}")
    } else if Some(then.date()) == now.date().checked_sub(1.day()).ok() {
        format!("Yesterday {time}")
    } else {
        format!("{} {time}", day(&then, now))
    }
}

fn day(then: &Zoned, now: &Zoned) -> String {
    if then.year() == now.year() {
        then.strftime("%b %-d").to_string()
    } else {
        then.strftime("%b %-d, %Y").to_string()
    }
}

/// The day something was done, as a phrase: "today", "yesterday", "Dec 3".
pub fn since(at: Timestamp, now: &Zoned) -> String {
    let then = at.to_zoned(now.time_zone().clone()).date();
    if then == now.date() {
        "today".into()
    } else if now.date().yesterday().is_ok_and(|y| y == then) {
        "yesterday".into()
    } else if then.year() == now.date().year() {
        then.strftime("%b %-d").to_string()
    } else {
        then.strftime("%b %-d, %Y").to_string()
    }
}

/// Now, in the computer's time zone.
pub fn now() -> Zoned {
    kb_core::clock::zoned_now()
}

/// "1 version" or "14 versions".
pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", count(n), if n == 1 { one } else { many })
}

/// A commit's subject as the inspector lists it, for the note `title`:
/// `status: Sync engine design -> active` reads "Status → active".
pub fn change(subject: &str, title: &str) -> String {
    if subject == "sync" {
        return "Edited outside the app".into();
    }
    let Some((verb, rest)) = subject.split_once(": ") else {
        return subject.to_string();
    };
    let rest = rest.strip_prefix(title).map(str::trim_start).unwrap_or(rest);
    let after_arrow = |rest: &str| rest.strip_prefix("-> ").unwrap_or(rest).to_string();
    match verb {
        "new" => "Created".into(),
        "status" => format!("Status → {}", after_arrow(rest)),
        "due" => match after_arrow(rest).as_str() {
            "none" => "Due date cleared".into(),
            date => match date.parse::<jiff::civil::Date>() {
                Ok(date) => format!("Due → {}", date.strftime("%b %-d, %Y")),
                Err(_) => format!("Due → {date}"),
            },
        },
        "tag" if rest.starts_with('+') => format!("Tagged {}", rest.replace('+', "#")),
        "tag" => format!("Untagged {}", rest.replace('-', "#")),
        "link" => {
            let target = after_arrow(rest);
            match target.rsplit_once(" (") {
                Some((note, label)) => format!("{} · {note}", capitalize(label.trim_end_matches(')'))),
                None => format!("Linked to {target}"),
            }
        }
        "unlink" => format!("Unlinked {}", after_arrow(rest)),
        "move" => match rest.strip_prefix("under ") {
            Some(parent) => format!("Moved under {parent}"),
            None => "Moved to the top".into(),
        },
        "meta" => format!("Set {rest}"),
        "edit" => match rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
            Some(section) => format!("Edit, {section}"),
            None => "Edit".into(),
        },
        "rename" => format!("Renamed to {}", rest.rsplit(" -> ").next().unwrap_or(rest)),
        "restore" => match rest.strip_prefix("(from ").and_then(|r| r.strip_suffix(')')) {
            Some(rev) => format!("Restored from {rev}"),
            None => "Restored".into(),
        },
        "shelve" => "Shelved".into(),
        "handoff" => "Handoff".into(),
        "resume" => "Resumed".into(),
        "comment" => "Comment".into(),
        "attach" => format!("Attached {rest}"),
        "detach" => format!("Removed {rest}"),
        "undo" | "redo" => {
            let done = if verb == "undo" { "Undid" } else { "Redid" };
            let undone = change(rest, title);
            let mut chars = undone.chars();
            match chars.next() {
                Some(first) => format!("{done} {}{}", first.to_lowercase(), chars.as_str()),
                None => format!("{done} a change"),
            }
        }
        _ => subject.to_string(),
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    fn zoned(y: i16, m: i8, d: i8, h: i8, min: i8) -> Zoned {
        date(y, m, d)
            .at(h, min, 0, 0)
            .to_zoned(jiff::tz::TimeZone::UTC)
            .unwrap()
    }

    #[test]
    fn counts_have_separators() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1284), "1,284");
        assert_eq!(count(1_000_000), "1,000,000");
    }

    #[test]
    fn times_read_relative_to_now() {
        let now = zoned(2026, 12, 14, 14, 4);
        let at = |z: Zoned| z.timestamp();
        assert_eq!(ago(now.timestamp(), &now), "just now");
        assert_eq!(ago(at(zoned(2026, 12, 14, 14, 3)), &now), "1 min ago");
        assert_eq!(ago(at(zoned(2026, 12, 14, 14, 2)), &now), "2 min ago");
        assert_eq!(ago(at(zoned(2026, 12, 14, 9, 0)), &now), "5 h ago");
        assert_eq!(ago(at(zoned(2026, 12, 13, 22, 0)), &now), "yesterday");
        assert_eq!(ago(at(zoned(2026, 12, 12, 9, 0)), &now), "Dec 12");
        assert_eq!(ago(at(zoned(2025, 3, 2, 9, 0)), &now), "Mar 2, 2025");
        assert_eq!(when(at(zoned(2026, 12, 14, 11, 40)), &now), "11:40");
        assert_eq!(when(at(zoned(2026, 12, 12, 11, 40)), &now), "Dec 12");
        assert_eq!(stamp(at(zoned(2026, 12, 14, 9, 48)), &now), "Today 09:48");
        assert_eq!(stamp(at(zoned(2026, 12, 13, 23, 40)), &now), "Yesterday 23:40");
        assert_eq!(stamp(at(zoned(2026, 12, 12, 18, 5)), &now), "Dec 12 18:05");
    }

    #[test]
    fn commit_subjects_read_as_changes() {
        let title = "Sync engine design";
        assert_eq!(change("new: Sync engine design", title), "Created");
        assert_eq!(change("status: Sync engine design -> active", title), "Status → active");
        assert_eq!(change("tag: Sync engine design +sync +ui", title), "Tagged #sync #ui");
        assert_eq!(change("tag: Sync engine design -sync", title), "Untagged #sync");
        assert_eq!(
            change("link: Sync engine design -> Git primer", title),
            "Linked to Git primer"
        );
        assert_eq!(
            change(
                "link: Sync engine design -> Conflict resolution spike (blocked by)",
                title
            ),
            "Blocked by · Conflict resolution spike"
        );
        assert_eq!(
            change("edit: Sync engine design (Open questions)", title),
            "Edit, Open questions"
        );
        assert_eq!(change("edit: Sync engine design", title), "Edit");
        assert_eq!(
            change("move: Sync engine design under Projects", title),
            "Moved under Projects"
        );
        assert_eq!(
            change("restore: Sync engine design (from 1a2b3c4)", title),
            "Restored from 1a2b3c4"
        );
        assert_eq!(
            change("undo: status: Sync engine design -> active", title),
            "Undid status → active"
        );
        assert_eq!(
            change("redo: status: Sync engine design -> active", title),
            "Redid status → active"
        );
        assert_eq!(change("sync", title), "Edited outside the app");
        assert_eq!(change("something else", title), "something else");
    }
}
