//! Due dates: an optional `due:` day in a note's frontmatter, as
//! `YYYY-MM-DD`.

use jiff::ToSpan;
pub use jiff::civil::Date;
use jiff::civil::Weekday;

/// The frontmatter field a due date is kept in.
pub const DUE_FIELD: &str = "due";

/// Reads a due date the way people write one: `2026-12-20`, `today`,
/// `tomorrow`, `+3d` or `+2w` from today, or a weekday (`fri`, `friday`)
/// for the next one after today.
pub fn parse(text: &str, today: Date) -> Result<Date, String> {
    let text = text.trim().to_lowercase();
    let unknown = || {
        format!("`{text}` isn't a date. Use YYYY-MM-DD, today, tomorrow, a weekday like fri, or +3d or +2w from today.")
    };
    if let Ok(date) = text.parse::<Date>() {
        return Ok(date);
    }
    match text.as_str() {
        "today" => return Ok(today),
        "tomorrow" => return today.checked_add(1.day()).map_err(|_| unknown()),
        _ => {}
    }
    if let Some(rest) = text.strip_prefix('+') {
        let (number, unit) = rest.split_at(rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len()));
        let n: i64 = number.parse().map_err(|_| unknown())?;
        let days = match unit {
            "" | "d" | "day" | "days" => n,
            "w" | "week" | "weeks" => n * 7,
            _ => return Err(unknown()),
        };
        return today.checked_add(days.days()).map_err(|_| unknown());
    }
    let weekday = match text.get(..3) {
        Some("mon") => Weekday::Monday,
        Some("tue") => Weekday::Tuesday,
        Some("wed") => Weekday::Wednesday,
        Some("thu") => Weekday::Thursday,
        Some("fri") => Weekday::Friday,
        Some("sat") => Weekday::Saturday,
        Some("sun") => Weekday::Sunday,
        _ => return Err(unknown()),
    };
    today.nth_weekday(1, weekday).map_err(|_| unknown())
}

/// How a due date reads next to today: "Due today", "Due tomorrow", "Due in
/// 3 days", "Due Fri, Dec 20", "2 days late".
pub fn describe(due: Date, today: Date) -> String {
    let days = (due - today).get_days();
    match days {
        0 => "Due today".into(),
        1 => "Due tomorrow".into(),
        -1 => "A day late".into(),
        d if d < 0 => format!("{} days late", -d),
        d if d < 7 => format!("Due {}", due.strftime("%a")),
        _ if due.year() == today.year() => format!("Due {}", due.strftime("%b %-d")),
        _ => format!("Due {}", due.strftime("%b %-d, %Y")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Date {
        text.parse().unwrap()
    }

    #[test]
    fn reads_dates_as_people_write_them() {
        // A Tuesday.
        let today = day("2026-12-15");
        assert_eq!(parse("2026-12-24", today), Ok(day("2026-12-24")));
        assert_eq!(parse(" Today ", today), Ok(today));
        assert_eq!(parse("tomorrow", today), Ok(day("2026-12-16")));
        assert_eq!(parse("+3d", today), Ok(day("2026-12-18")));
        assert_eq!(parse("+2w", today), Ok(day("2026-12-29")));
        assert_eq!(parse("fri", today), Ok(day("2026-12-18")));
        assert_eq!(parse("Tuesday", today), Ok(day("2026-12-22")));
        assert!(parse("soon", today).unwrap_err().contains("isn't a date"));
        assert!(parse("+3y", today).is_err());
    }

    #[test]
    fn says_how_far_off_a_date_is() {
        let today = day("2026-12-15");
        assert_eq!(describe(today, today), "Due today");
        assert_eq!(describe(day("2026-12-16"), today), "Due tomorrow");
        assert_eq!(describe(day("2026-12-18"), today), "Due Fri");
        assert_eq!(describe(day("2026-12-30"), today), "Due Dec 30");
        assert_eq!(describe(day("2027-01-04"), today), "Due Jan 4, 2027");
        assert_eq!(describe(day("2026-12-14"), today), "A day late");
        assert_eq!(describe(day("2026-12-10"), today), "5 days late");
    }
}
