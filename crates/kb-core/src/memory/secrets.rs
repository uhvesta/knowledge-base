//! Secrets have no place in memory: git would keep them.

/// Tokens by how they start, and how many characters follow at least.
const TOKENS: &[(&str, usize, &str)] = &[
    ("ghp_", 20, "a GitHub token"),
    ("gho_", 20, "a GitHub token"),
    ("ghu_", 20, "a GitHub token"),
    ("ghs_", 20, "a GitHub token"),
    ("ghr_", 20, "a GitHub token"),
    ("github_pat_", 20, "a GitHub token"),
    ("glpat-", 16, "a GitLab token"),
    ("sk-", 20, "an API key"),
    ("AKIA", 16, "an AWS key"),
    ("ASIA", 16, "an AWS key"),
    ("AIza", 30, "a Google API key"),
    ("xoxb-", 16, "a Slack token"),
    ("xoxp-", 16, "a Slack token"),
    ("npm_", 30, "an npm token"),
    ("xoxa-", 16, "a Slack token"),
    ("xoxr-", 16, "a Slack token"),
    ("sk_live_", 16, "an API key"),
    ("rk_live_", 16, "an API key"),
    ("whsec_", 16, "an API key"),
    ("hf_", 24, "an API key"),
    ("shpat_", 20, "an API key"),
    ("dop_v1_", 20, "an API key"),
    ("eyJ", 24, "an access token"),
];

/// Words that name a secret when a value follows them.
const LABELS: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "access_key",
    "private_key",
    "secret_key",
    "api_key",
    "apikey",
    "api-key",
];

/// What kind of secret `text` seems to hold, if any.
pub(crate) fn secret_in(text: &str) -> Option<&'static str> {
    if text.contains("PRIVATE KEY-----") {
        return Some("a private key");
    }
    let token = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    for (start, least, what) in TOKENS {
        for (at, _) in text.match_indices(start) {
            let inside = text[..at].chars().next_back().is_some_and(token);
            let rest = text[at + start.len()..].chars().take_while(|c| token(*c));
            // `sk-` starts plenty of words; a key has digits in it.
            let rest: String = rest.collect();
            if !inside && rest.len() >= *least && rest.contains(|c: char| c.is_ascii_digit()) {
                return Some(what);
            }
        }
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    for (i, word) in words.iter().enumerate() {
        if word.eq_ignore_ascii_case("bearer") && words.get(i + 1).is_some_and(|w| w.len() >= 20) {
            return Some("an access token");
        }
        // https://user:password@host
        if let Some((_, rest)) = word.split_once("://")
            && let Some((login, _)) = rest.split('/').next().unwrap_or_default().rsplit_once('@')
            && login
                .split_once(':')
                .is_some_and(|(_, p)| !p.is_empty() && !is_blank(p))
        {
            return Some("a password in an address");
        }
        if let Some((name, value)) = word.split_once(['=', ':']) {
            let name = name.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
            let value = match value.trim_matches(['"', '\'', '`']) {
                "" => words
                    .get(i + 1)
                    .filter(|_| word.ends_with('='))
                    .copied()
                    .unwrap_or_default(),
                value => value,
            };
            let mixed = value.contains(|c: char| c.is_ascii_digit()) && value.contains(|c: char| c.is_alphabetic());
            if LABELS.iter().any(|l| name.ends_with(l)) && value.len() >= 8 && mixed && !is_blank(value) {
                return Some("a password or key");
            }
        }
    }
    None
}

/// What stands where a secret was.
const REMOVED: &str = "[removed]";

/// `text` without anything that looks like a secret. Nobody checks what
/// this lets through before it's kept, so it would rather take out too much.
pub(crate) fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // Whole private keys, which run over many lines.
    while let Some(start) = rest.find("-----BEGIN ") {
        let end = rest[start..].find("-----END ").map(|e| start + e);
        let after = end.and_then(|e| rest[e + 9..].find("-----").map(|a| e + 9 + a + 5));
        redact_words(&rest[..start], &mut out);
        out.push_str(REMOVED);
        rest = after.map_or("", |a| &rest[a..]);
    }
    redact_words(rest, &mut out);
    out
}

fn redact_words(text: &str, out: &mut String) {
    // Whether the word before says that this one is a secret.
    let mut next = Next::Anything;
    for piece in text.split_inclusive(char::is_whitespace) {
        let word = piece.trim_end();
        if word.is_empty() {
            out.push_str(piece);
            continue;
        }
        let mixed = word.contains(|c: char| c.is_ascii_digit() || "!@#$%^&*".contains(c)) && word.len() >= 4;
        let hide = match next {
            Next::Secret => !is_blank(word),
            Next::Perhaps => mixed && !is_blank(word),
            Next::Anything => false,
        };
        let bare = word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        let label = LABELS.iter().any(|l| bare.ends_with(l)) || matches!(bare.as_str(), "pwd" | "passphrase" | "pin");
        next = match () {
            () if hide => Next::Anything,
            () if matches!(bare.as_str(), "bearer") => Next::Secret,
            () if label && word.ends_with([':', '=']) => Next::Secret,
            () if label => Next::Perhaps,
            // `the password is`, `the token for staging:`
            () if next == Next::Perhaps && matches!(bare.as_str(), "is" | "to" | "was" | "") => Next::Perhaps,
            () => Next::Anything,
        };
        if hide {
            out.push_str(REMOVED);
        } else {
            out.push_str(&redact_word(word));
        }
        out.push_str(&piece[word.len()..]);
    }
}

#[derive(PartialEq)]
enum Next {
    Anything,
    Perhaps,
    Secret,
}

fn redact_word(word: &str) -> String {
    // user:password@ in an address.
    if let Some((scheme, rest)) = word.split_once("://")
        && let Some((login, host)) = rest.split_once('@')
        && !login.contains('/')
    {
        let keep = login.split_once(':').map_or("", |(user, _)| user);
        return format!("{scheme}://{keep}:{REMOVED}@{}", redact_word(host));
    }
    // ?token=value in an address.
    if word.contains("://")
        && let Some((address, query)) = word.split_once('?')
    {
        let parts: Vec<String> = query.split('&').map(redact_word).collect();
        return format!("{}?{}", redact_word(address), parts.join("&"));
    }
    // KEY=value and "key":"value".
    if let Some(at) = word.find(['=', ':']) {
        let (name, value) = (&word[..at], &word[at + 1..]);
        let bare = name.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        let is_address = value.starts_with("//");
        if LABELS.iter().any(|l| bare.ends_with(l)) && value.len() >= 4 && !is_blank(value.trim_matches('"')) {
            return format!("{}{REMOVED}", &word[..=at]);
        }
        if !is_address && value.len() >= 4 {
            return format!("{}{}", redact_word(name), &word[at..=at]) + &redact_word(value);
        }
    }
    let token = |c: char| c.is_ascii_alphanumeric() || "_-+=.".contains(c);
    let mut out = String::new();
    let mut run = String::new();
    for c in word.chars().chain(['\0']) {
        if token(c) {
            run.push(c);
            continue;
        }
        out.push_str(if looks_random(&run) || secret_in(&run).is_some() {
            REMOVED
        } else {
            &run
        });
        run.clear();
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

/// A long run of capitals, small letters and digits, as keys are. Commit
/// ids and UUIDs have no capitals.
fn looks_random(run: &str) -> bool {
    let has = |f: fn(&char) -> bool, least: usize| run.chars().filter(f).count() >= least;
    // Words joined by dashes or dots have long runs of letters.
    let longest = run.split(|c: char| !c.is_ascii_alphanumeric()).map(str::len).max();
    longest.unwrap_or(0) >= 20
        && has(char::is_ascii_uppercase, 3)
        && has(char::is_ascii_lowercase, 3)
        && has(char::is_ascii_digit, 1)
}

/// A stand-in such as `$TOKEN`, `<token>` or `***`.
fn is_blank(value: &str) -> bool {
    value.starts_with(['$', '<', '{', '%']) || value.chars().all(|c| matches!(c, '*' | 'x' | 'X' | '.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_secrets() {
        for text in [
            concat!("the token is gh", "p_0123456789abcdefghijABCDEFGHIJ"),
            concat!("use sk", "-proj-0123456789abcdefghijABCD"),
            concat!("AK", "IA0123456789ABCDEF works"),
            "send Authorization: Bearer abcdefghijklmnopqrstuvwxyz",
            "clone https://jeff:hunter2@example.com/x",
            "DB_PASSWORD=correct8horse",
            concat!("-----BEGIN RSA PRIVATE ", "KEY-----"),
        ] {
            assert!(secret_in(text).is_some(), "{text}");
        }
    }

    #[test]
    fn leaves_ordinary_facts_alone() {
        for text in [
            "Fixed in commit e9b4f26a0c1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f.",
            "Set GITHUB_TOKEN=$TOKEN before the release script.",
            "The server's token is kept in .kb/cache/server.json.",
            "token: it's read from stdin with --token -",
            "Clone https://github.com/uhvesta/knowledge-base over HTTPS.",
            "sk-learn-pipelines-are-slow-on-the-runner",
        ] {
            assert_eq!(secret_in(text), None, "{text}");
        }
    }

    #[test]
    fn takes_secrets_out_of_text_and_leaves_the_rest() {
        for (text, left) in [
            (
                concat!("use gh", "p_0123456789abcdefghijABCDEFGHIJ to push"),
                "use [removed] to push",
            ),
            ("the password is hunter2, thanks", "the password is [removed] thanks"),
            ("password: hunter2\nthen log in", "password: [removed]\nthen log in"),
            ("DB_PASSWORD=correcthorse make run", "DB_PASSWORD=[removed] make run"),
            (
                "curl -H 'Authorization: Bearer abc.def' x",
                "curl -H 'Authorization: Bearer [removed] x",
            ),
            ("postgres://app:s3cret@db/x", "postgres://app:[removed]@db/x"),
            (
                "open http://localhost:7787/?token=07e60dac",
                "open http://localhost:7787/?token=[removed]",
            ),
            (r#"{"api_key":"abcd1234efgh"}"#, r#"{"api_key":[removed]"#),
            (
                concat!(
                    "a\n-----BEGIN RSA PRIVATE ",
                    "KEY-----\nabc\n-----END RSA PRIVATE KEY-----\nb"
                ),
                "a\n[removed]\nb",
            ),
            (
                "AWS_SECRET_ACCESS_KEY is wJalrXUtnFEMIK7MDENGbPxRfiCYEXAMPLE",
                "AWS_SECRET_ACCESS_KEY is [removed]",
            ),
        ] {
            assert_eq!(redact(text), left);
        }
        for text in [
            "why does the password field need a label?",
            "fix 8af956a0c1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6 in crates/kb-core/src/memory.rs:12",
            "session 0f9c2d4e-1111-4222-8333-0123456789ab  ended\n\nok",
            "the token is read from stdin",
            "see https://github.com/uhvesta/knowledge-base/pull/12",
            "MyVeryLongComponentNameForTheSettingsSheet",
        ] {
            assert_eq!(redact(text), text);
        }
    }
}
