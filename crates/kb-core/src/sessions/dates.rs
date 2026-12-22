//! Days as people say them: `dec 19`, `yesterday`, `last week`, `friday`.

use jiff::civil::{Date, Weekday};
use jiff::{ToSpan, Unit};

/// The first and last day a question is about.
pub type Days = (Date, Date);

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// The days a text says and nothing else: `dec 19`, `last week`, or
/// `2026-12-01..2026-12-19`.
pub fn days(text: &str, today: Date) -> Option<Days> {
    if let Some((from, to)) = text.split_once("..") {
        return Some((from.trim().parse().ok()?, to.trim().parse().ok()?));
    }
    let (days, rest) = take(text, today);
    days.filter(|_| rest.is_empty())
}

/// Takes the days a text names out of it. What's left is the rest of its
/// words. Days are in the past, so `dec 19` in January is last year's.
pub fn take(text: &str, today: Date) -> (Option<Days>, String) {
    let words: Vec<&str> = text.split_whitespace().collect();
    let bare: Vec<String> = words
        .iter()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .collect();
    let word = |i: usize| bare.get(i).map_or("", String::as_str);
    let mut found: Option<Days> = None;
    let mut rest = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let at = |i: usize| days_at([word(i), word(i + 1), word(i + 2)], today);
        // `since dec 1`, `the week of dec 1`, or the day itself.
        let taken = match (word(i), word(i + 1)) {
            _ if found.is_some() => None,
            ("since", _) => at(i + 1).map(|((from, _), n)| ((from, today.max(from)), n + 1)),
            ("week", "of") => at(i + 2).and_then(|((from, _), n)| {
                let start = monday(from)?;
                Some(((start, start.checked_add(6.days()).ok()?), n + 2))
            }),
            _ => at(i).map(|((from, to), n)| {
                // `thanksgiving week`.
                let whole = word(i) == "thanksgiving" && word(i + n) == "week";
                let start = monday(from).filter(|_| whole);
                let end = start.and_then(|s| s.checked_add(6.days()).ok());
                start.zip(end).map_or(((from, to), n), |days| (days, n + 1))
            }),
        };
        match taken {
            Some((days, count)) => {
                found = Some(days);
                i += count;
                // `last week, mon to fri`.
                if days.0 < days.1
                    && let (Some(a), "to" | "through", Some(b)) = (weekday(word(i)), word(i + 1), weekday(word(i + 2)))
                    && let Some(start) = monday(days.0)
                {
                    let on = |w: Weekday| start.checked_add(i64::from(w.since(Weekday::Monday)).days()).ok();
                    if let (Some(from), Some(to)) = (on(a), on(b)) {
                        found = Some((from, to));
                        i += 3;
                    }
                }
                // `dec 1 to dec 3`.
                if matches!(word(i), "to" | "through" | "until")
                    && let Some(((to, _), count)) = days_at([word(i + 1), word(i + 2), word(i + 3)], today)
                    && to >= days.0
                {
                    found = Some((days.0, to));
                    i += count + 1;
                }
            }
            None => {
                rest.push(words[i]);
                i += 1;
            }
        }
    }
    (found, rest.join(" "))
}

/// The days the words at one place name, and how many words that took.
fn days_at(words: [&str; 3], today: Date) -> Option<(Days, usize)> {
    let [first, second, third] = words;
    // `dec 1-3`.
    if month(first).is_some()
        && let Some((from, to)) = second.split_once(['-', '–'])
    {
        let ((from, _), _) = one_place([first, from, third], today)?;
        let ((to, _), _) = one_place([first, to, third], today)?;
        return Some(((from, to), if third.parse::<i16>().is_ok() { 3 } else { 2 }));
    }
    one_place(words, today)
}

fn one_place(words: [&str; 3], today: Date) -> Option<(Days, usize)> {
    let one = |day: Date| (day, day);
    let ago = |days: i64| today.checked_sub(days.days()).ok();
    let [first, second, third] = words;
    match (first, second) {
        ("today", _) => return Some((one(today), 1)),
        ("yesterday", _) => return Some((one(ago(1)?), 1)),
        ("this", "week") => return Some(((monday(today)?, today), 2)),
        ("last" | "past", "week") => {
            let start = monday(ago(7)?)?;
            return Some(((start, start.checked_add(6.days()).ok()?), 2));
        }
        ("weekend", _) | ("last" | "past" | "the" | "this", "weekend") => {
            let sunday = ago(i64::from(today.weekday().since(Weekday::Sunday)))?;
            let saturday = if today.weekday() == Weekday::Saturday {
                today
            } else {
                sunday.yesterday().ok()?
            };
            let to = if saturday == today { today } else { sunday };
            return Some(((saturday, to), if first == "weekend" { 1 } else { 2 }));
        }
        ("thanksgiving", _) => {
            // The fourth Thursday of November.
            let on = |year| {
                Date::new(year, 11, 1)
                    .ok()?
                    .nth_weekday_of_month(4, Weekday::Thursday)
                    .ok()
            };
            let day = on(today.year())
                .filter(|d| *d <= today)
                .or_else(|| on(today.year() - 1))?;
            return Some((one(day), 1));
        }
        ("halloween", _) => return Some((one(past(today, 10, 31)?), 1)),
        ("christmas", _) => return Some((one(past(today, 12, 25)?), 1)),
        ("this", "month") => return Some(((today.first_of_month(), today), 2)),
        ("last" | "past", "month") => {
            let before = today.first_of_month().yesterday().ok()?;
            return Some(((before.first_of_month(), before), 2));
        }
        ("last" | "past", n) if matches!(third, "days" | "day") => {
            return Some(((ago(n.parse().ok()?)?, today), 3));
        }
        (n, "days") if third == "ago" => return Some((one(ago(n.parse().ok()?)?), 3)),
        _ => {}
    }
    if let Ok(day) = first.parse::<Date>() {
        return Some((one(day), 1));
    }
    if let Some(day) = numbers(first, today) {
        return Some((one(day), 1));
    }
    let (name, before) = if first == "last" { (second, 1) } else { (first, 0) };
    if let Some(weekday) = weekday(name) {
        let since = i64::from(today.weekday().since(weekday));
        let since = if since == 0 && before == 1 { 7 } else { since };
        return Some((one(ago(since)?), before + 1));
    }
    // `dec 19`, `december 19th 2026`, `19 december`.
    let (month_word, day_word) = if month(first).is_some() {
        (first, second)
    } else {
        (second, first)
    };
    let (Some(month), Some(day)) = (month(month_word), day(day_word)) else {
        // `december` alone, but not the verbs `may` and `march`.
        let whole = month(first).filter(|_| !matches!(first, "may" | "march" | "mar"))?;
        let start = past(today, whole, 1)?;
        return Some(((start, start.last_of_month()), 1));
    };
    if let Some(year) = third.parse::<i16>().ok().filter(|y| (2000..2100).contains(y)) {
        return Some((one(Date::new(year, month, day).ok()?), 3));
    }
    Some((one(past(today, month, day)?), 2))
}

fn monday(day: Date) -> Option<Date> {
    day.checked_sub(i64::from(day.weekday().since(Weekday::Monday)).days())
        .ok()
}

/// `12/19` or `12/19/2026`, the month first.
fn numbers(word: &str, today: Date) -> Option<Date> {
    let mut parts = word.split('/').map(str::parse::<i16>);
    let month = i8::try_from(parts.next()?.ok()?).ok()?;
    let day = i8::try_from(parts.next()?.ok()?).ok()?;
    match parts.next() {
        Some(year) => {
            let year = year.ok()?;
            Date::new(if year < 100 { 2000 + year } else { year }, month, day).ok()
        }
        None => past(today, month, day),
    }
}

/// The last time a day of the year came round.
fn past(today: Date, month: i8, day: i8) -> Option<Date> {
    let this = Date::new(today.year(), month, day).ok()?;
    if this <= today {
        return Some(this);
    }
    // A day or two ahead is another time zone, or a slip; not last year.
    let ahead = today.until((Unit::Day, this)).ok()?.get_days();
    if ahead <= 1 {
        return Some(this);
    }
    Date::new(today.year() - 1, month, day).ok()
}

fn month(word: &str) -> Option<i8> {
    let at = MONTHS
        .iter()
        .position(|m| *m == word || word.len() == 3 && m.starts_with(word) || word == "sept" && *m == "september")?;
    i8::try_from(at + 1).ok()
}

fn day(word: &str) -> Option<i8> {
    let digits = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|e| word.strip_suffix(e))
        .unwrap_or(word);
    digits.parse().ok().filter(|d| (1..=31).contains(d))
}

fn weekday(word: &str) -> Option<Weekday> {
    Some(match word {
        "monday" | "mon" => Weekday::Monday,
        "tuesday" | "tue" | "tues" => Weekday::Tuesday,
        "wednesday" | "wed" => Weekday::Wednesday,
        "thursday" | "thu" | "thurs" => Weekday::Thursday,
        "friday" | "fri" => Weekday::Friday,
        "saturday" => Weekday::Saturday,
        "sunday" => Weekday::Sunday,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_days_as_people_say_them() {
        // A Tuesday.
        let today: Date = "2026-12-22".parse().unwrap();
        for (text, from, to, rest) in [
            (
                "what was ai doing dec 19?",
                "2026-12-19",
                "2026-12-19",
                "what was ai doing",
            ),
            ("on December 19th 2025, what", "2025-12-19", "2025-12-19", "on what"),
            ("19 dec", "2026-12-19", "2026-12-19", ""),
            ("bugs yesterday", "2026-12-21", "2026-12-21", "bugs"),
            ("today", "2026-12-22", "2026-12-22", ""),
            ("bugs since 12/3", "2026-12-03", "2026-12-22", "bugs"),
            ("every issue since october", "2026-10-01", "2026-12-22", "every issue"),
            ("recap the week of nov 18", "2026-11-16", "2026-11-22", "recap the"),
            (
                "what did we ship dec 1-3?",
                "2026-12-01",
                "2026-12-03",
                "what did we ship",
            ),
            ("nov 30 to dec 2", "2026-11-30", "2026-12-02", ""),
            ("2026-11-02 ci", "2026-11-02", "2026-11-02", "ci"),
            ("last week", "2026-12-14", "2026-12-20", ""),
            ("this week", "2026-12-21", "2026-12-22", ""),
            (
                "anything over the weekend?",
                "2026-12-19",
                "2026-12-20",
                "anything over",
            ),
            ("thanksgiving week", "2026-11-23", "2026-11-29", ""),
            ("on halloween", "2026-10-31", "2026-10-31", "on"),
            ("last week, mon to fri", "2026-12-14", "2026-12-18", ""),
            ("last month", "2026-11-01", "2026-11-30", ""),
            ("last 3 days", "2026-12-19", "2026-12-22", ""),
            ("3 days ago", "2026-12-19", "2026-12-19", ""),
            ("friday", "2026-12-18", "2026-12-18", ""),
            ("last tuesday", "2026-12-15", "2026-12-15", ""),
            ("in november", "2026-11-01", "2026-11-30", "in"),
            ("feb 3", "2026-02-03", "2026-02-03", ""),
            ("dec 30", "2025-12-30", "2025-12-30", ""),
        ] {
            let days = Some((from.parse().unwrap(), to.parse().unwrap()));
            assert_eq!(take(text, today), (days, rest.to_string()), "{text}");
        }
        for text in [
            "may we march on",
            "error 19 in job 4",
            "feb 31",
            "sat on it",
            "the 3 bugs",
        ] {
            assert_eq!(take(text, today), (None, text.to_string()), "{text}");
        }
    }
}
