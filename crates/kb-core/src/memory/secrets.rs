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
];

/// Words that name a secret when a value follows them.
const LABELS: &[&str] = &["password", "passwd", "secret", "token", "api_key", "apikey", "api-key"];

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
}
