//! What a session was about, told from what was touched and typed. The words
//! are few and fixed, so a list of all sessions on one is complete.

/// A topic, the words that name it, and the files or commands that show it.
const TOPICS: &[(&str, &str, &[&str])] = &[
    (
        "ci",
        "ci pipeline pipelines workflow workflows runner runners",
        &[
            ".github/workflows",
            ".gitlab-ci",
            "jenkinsfile",
            ".circleci",
            "buildkite",
            "gh run ",
        ],
    ),
    (
        "bazel",
        "bazel",
        &["build.bazel", "module.bazel", ".bazelrc", ".bzl", "bazel "],
    ),
    (
        "docker",
        "docker dockerfile container containers",
        &["dockerfile", "docker-compose", "docker "],
    ),
    (
        "kubernetes",
        "kubernetes k8s kubectl helm",
        &["kubectl ", "helm ", "/k8s/"],
    ),
    ("terraform", "terraform tofu tf", &[".tf", "terraform "]),
    (
        "deploy",
        "deploy deploys deployed deploying deployment rollout",
        &["/deploy/", "deploy.yml", "deploy.sh"],
    ),
    (
        "release",
        "release releases released releasing homebrew",
        &["release.yml", "release.toml", "/formula/"],
    ),
    (
        "tests",
        "test tests testing",
        &["/tests/", "_test.", ".test.", ".spec."],
    ),
    (
        "flake",
        "flake flakes flaky flakiness intermittent intermittently rerun reran sometimes",
        &[],
    ),
    (
        "database",
        "database databases postgres postgresql mysql sqlite migration migrations",
        &[".sql", "/migrations/"],
    ),
    ("docs", "docs documentation readme", &["readme.md", "/docs/"]),
    ("performance", "performance perf slow slower latency", &[]),
    ("security", "security vulnerability cve", &[]),
];

/// Topics that are infrastructure too, so asking for `infra` finds them.
const INFRA: &[&str] = &["ci", "bazel", "docker", "kubernetes", "terraform", "deploy"];
const INFRA_WORDS: &str = "infra infrastructure";

/// The topics in `words` (prompts and errors) and `touched` (files and
/// commands), in a fixed order.
pub(super) fn topics<'a>(words: impl Iterator<Item = &'a str>, touched: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut said = std::collections::HashSet::new();
    for text in words {
        if text.to_lowercase().contains("github actions") {
            said.insert("ci".to_string());
        }
        said.extend(
            text.split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_lowercase),
        );
    }
    let touched: Vec<String> = touched.map(|t| format!("/{}", t.to_lowercase())).collect();
    let has = |words: &str| words.split_whitespace().any(|w| said.contains(w));
    let mut out: Vec<String> = TOPICS
        .iter()
        .filter(|(_, words, marks)| has(words) || marks.iter().any(|m| touched.iter().any(|t| t.contains(m))))
        .map(|(topic, ..)| topic.to_string())
        .collect();
    if has(INFRA_WORDS) || out.iter().any(|t| INFRA.contains(&t.as_str())) {
        out.insert(0, "infra".into());
    }
    out
}

/// The topic a word names, such as `ci` for `pipelines`.
pub(super) fn named(word: &str) -> Option<&'static str> {
    let word = word.to_lowercase();
    if INFRA_WORDS.split_whitespace().any(|w| w == word) {
        return Some("infra");
    }
    let mut all = TOPICS.iter();
    all.find(|(topic, words, _)| *topic == word || words.split_whitespace().any(|w| w == word))
        .map(|(topic, ..)| *topic)
}

/// Whether a topic is one of infrastructure's.
pub(super) fn is_infra(topic: &str) -> bool {
    INFRA.contains(&topic)
}

/// Every topic's name.
pub fn all() -> impl Iterator<Item = &'static str> {
    std::iter::once("infra").chain(TOPICS.iter().map(|(topic, ..)| *topic))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(words: &str, touched: &[&str]) -> Vec<String> {
        topics([words].into_iter(), touched.iter().copied())
    }

    #[test]
    fn tells_topics_from_words_and_files() {
        assert_eq!(of("the bazel job keeps timing out", &[]), ["infra", "bazel"]);
        assert_eq!(of("fix it", &[".github/workflows/ci.yml"]), ["infra", "ci"]);
        assert_eq!(
            of("this test is flaky", &["crates/kb/tests/cli.rs"]),
            ["tests", "flake"]
        );
        assert_eq!(of("continue the infra work", &[]), ["infra"]);
        assert_eq!(of("rename the button", &["src/ui.rs"]), [""; 0]);
        assert_eq!(of("we contested the decision", &[]), [""; 0], "whole words only");
    }
}
