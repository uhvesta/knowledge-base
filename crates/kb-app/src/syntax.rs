//! A small syntax highlighter for diffs: keywords, strings, comments,
//! numbers and names in the languages code review sees most, and the
//! structure of markdown, whose fenced blocks are highlighted in their own
//! language. It's plain Rust, so it runs the same in the browser, and it
//! never fails: what it doesn't know stays plain.

use std::ops::Range;

/// What a highlighted run of text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Token {
    Keyword,
    String,
    Comment,
    Number,
    /// A type, or a constant written in capitals.
    Type,
    /// A name that's called.
    Function,
    /// A key in a table, map or tag: `name:` in YAML, `name =` in TOML.
    Key,
    /// A markdown heading.
    Heading,
    /// A markdown list marker, quote marker or rule.
    Marker,
    /// `code` in markdown.
    Code,
    /// A markdown link or wikilink.
    Link,
    /// Bold or italic markdown.
    Emphasis,
}

/// The highlighter's name for a language, from a language's name as GPUI
/// Kit or a fenced block gives it, or from a file's name or path.
pub fn language(name: &str) -> &'static str {
    let name = name.trim().to_ascii_lowercase();
    let file = name.rsplit(['/', '\\']).next().unwrap_or(&name);
    if matches!(file, "makefile" | "gnumakefile" | "dockerfile") {
        return "shell";
    }
    let word = match file.rsplit_once('.') {
        Some((_, ext)) => ext,
        None => file,
    };
    match word {
        "rs" | "rust" => "rust",
        "md" | "markdown" | "mdx" => "markdown",
        "py" | "pyi" | "python" => "python",
        "js" | "jsx" | "mjs" | "cjs" | "javascript" | "ts" | "tsx" | "mts" | "cts" | "typescript" => "javascript",
        "go" | "golang" => "go",
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hxx" | "c++" | "objc" | "m" => "c",
        "java" | "kt" | "kts" | "kotlin" | "scala" | "cs" | "csharp" | "dart" => "java",
        "swift" => "swift",
        "rb" | "ruby" => "ruby",
        "sh" | "bash" | "zsh" | "fish" | "shell" | "console" | "make" => "shell",
        "toml" | "ini" | "cfg" | "conf" => "toml",
        "yaml" | "yml" => "yaml",
        "json" | "jsonc" | "json5" => "json",
        "sql" => "sql",
        "css" | "scss" | "less" => "css",
        "html" | "htm" | "xml" | "svg" | "vue" | "svelte" => "html",
        "lua" => "lua",
        "php" => "php",
        "zig" => "zig",
        "ex" | "exs" | "elixir" => "ruby",
        _ => "text",
    }
}

/// The runs of `text` worth colouring, by byte, in order and not
/// overlapping. `language` is any name [`language`] reads.
pub fn highlight(language_name: &str, text: &str) -> Vec<(Range<usize>, Token)> {
    let language = language(language_name);
    let mut out = Vec::new();
    match language {
        "markdown" => markdown(text, 0, &mut out),
        "text" => {}
        "yaml" => yaml(text, 0, &mut out),
        "html" => html(text, 0, &mut out),
        _ => {
            if let Some(rules) = Rules::of(language) {
                code(text, 0, &rules, &mut out)
            }
        }
    }
    out
}

/// The runs of each line of a text, with ranges within the line.
pub type Lines = Vec<Vec<(Range<usize>, Token)>>;

/// `runs` of `text` split by line: for each line, its runs, counted from
/// the line's start and cut at its end.
pub fn by_line(text: &str, runs: &[(Range<usize>, Token)]) -> Lines {
    let mut lines = Vec::new();
    let mut runs = runs.iter().peekable();
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let end = start + line.trim_end_matches(['\n', '\r']).len();
        let mut here = Vec::new();
        while let Some((range, token)) = runs.peek() {
            if range.start >= end && range.start >= start + line.len() {
                break;
            }
            let from = range.start.max(start);
            let to = range.end.min(end);
            if from < to {
                here.push((from - start..to - start, *token));
            }
            if range.end <= start + line.len() {
                runs.next();
            } else {
                break;
            }
        }
        lines.push(here);
        start += line.len();
    }
    lines
}

/// How a C-like language is read.
struct Rules {
    keywords: &'static [&'static str],
    /// Words that name values, like `true` and `None`, coloured as numbers.
    literals: &'static [&'static str],
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    /// Quotes that open strings; `'` is a character or lifetime in Rust.
    quotes: &'static [char],
    /// `"""` and `'''` strings, as in Python.
    triple_quotes: bool,
    /// A capitalised word names a type.
    capital_types: bool,
    /// `$name` is a variable, as in a shell.
    dollar_names: bool,
    /// `name =` at the start of a line is a key, as in TOML.
    keys: bool,
    /// Keywords match in any case, as in SQL.
    any_case: bool,
}

const RUST: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "fn", "for", "if",
    "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static",
    "struct", "super", "trait", "type", "unsafe", "use", "where", "while", "yield",
];
const PYTHON: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except",
    "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise",
    "return", "try", "while", "with", "yield", "self",
];
const JAVASCRIPT: &[&str] = &[
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "finally",
    "for",
    "from",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "of",
    "private",
    "protected",
    "public",
    "readonly",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "try",
    "type",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
    "as",
];
const GO: &[&str] = &[
    "break",
    "case",
    "chan",
    "const",
    "continue",
    "default",
    "defer",
    "else",
    "fallthrough",
    "for",
    "func",
    "go",
    "goto",
    "if",
    "import",
    "interface",
    "map",
    "package",
    "range",
    "return",
    "select",
    "struct",
    "switch",
    "type",
    "var",
];
const C: &[&str] = &[
    "auto",
    "break",
    "case",
    "class",
    "const",
    "constexpr",
    "continue",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "extern",
    "for",
    "goto",
    "if",
    "inline",
    "namespace",
    "new",
    "private",
    "protected",
    "public",
    "register",
    "return",
    "sizeof",
    "static",
    "struct",
    "switch",
    "template",
    "this",
    "typedef",
    "typename",
    "union",
    "using",
    "virtual",
    "void",
    "volatile",
    "while",
    "#include",
    "#define",
    "#if",
    "#ifdef",
    "#ifndef",
    "#endif",
    "#else",
    "#pragma",
];
const JAVA: &[&str] = &[
    "abstract",
    "break",
    "case",
    "catch",
    "class",
    "continue",
    "data",
    "default",
    "do",
    "else",
    "enum",
    "extends",
    "final",
    "finally",
    "for",
    "fun",
    "if",
    "implements",
    "import",
    "in",
    "interface",
    "is",
    "new",
    "object",
    "override",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "sealed",
    "static",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "try",
    "val",
    "var",
    "void",
    "when",
    "while",
    "namespace",
    "using",
    "async",
    "await",
];
const SWIFT: &[&str] = &[
    "actor",
    "as",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "continue",
    "default",
    "defer",
    "do",
    "else",
    "enum",
    "extension",
    "fileprivate",
    "for",
    "func",
    "guard",
    "if",
    "import",
    "in",
    "init",
    "inout",
    "internal",
    "is",
    "let",
    "mutating",
    "private",
    "protocol",
    "public",
    "return",
    "self",
    "Self",
    "static",
    "struct",
    "super",
    "switch",
    "throw",
    "throws",
    "try",
    "var",
    "where",
    "while",
];
const RUBY: &[&str] = &[
    "alias",
    "and",
    "begin",
    "break",
    "case",
    "class",
    "def",
    "defined?",
    "do",
    "else",
    "elsif",
    "end",
    "ensure",
    "for",
    "if",
    "in",
    "module",
    "next",
    "not",
    "or",
    "redo",
    "rescue",
    "retry",
    "return",
    "self",
    "super",
    "then",
    "undef",
    "unless",
    "until",
    "when",
    "while",
    "yield",
    "defmodule",
    "defp",
    "fn",
];
const SHELL: &[&str] = &[
    "case", "do", "done", "elif", "else", "esac", "export", "fi", "for", "function", "if", "in", "local", "readonly",
    "return", "set", "then", "unset", "until", "while", "echo", "cd", "exit", "source",
];
const SQL: &[&str] = &[
    "add",
    "all",
    "alter",
    "and",
    "as",
    "asc",
    "begin",
    "by",
    "case",
    "commit",
    "create",
    "delete",
    "desc",
    "distinct",
    "drop",
    "else",
    "end",
    "exists",
    "foreign",
    "from",
    "group",
    "having",
    "if",
    "in",
    "index",
    "inner",
    "insert",
    "into",
    "is",
    "join",
    "key",
    "left",
    "like",
    "limit",
    "not",
    "on",
    "or",
    "order",
    "outer",
    "primary",
    "references",
    "right",
    "select",
    "set",
    "table",
    "then",
    "union",
    "unique",
    "update",
    "values",
    "when",
    "where",
    "with",
];
const CSS: &[&str] = &[
    "@media",
    "@import",
    "@keyframes",
    "@font-face",
    "!important",
    "@supports",
];
const LUA: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "for", "function", "goto", "if", "in", "local", "not", "or",
    "repeat", "return", "then", "until", "while",
];
const PHP: &[&str] = &[
    "abstract",
    "as",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "echo",
    "else",
    "elseif",
    "extends",
    "final",
    "for",
    "foreach",
    "function",
    "if",
    "implements",
    "interface",
    "namespace",
    "new",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "switch",
    "throw",
    "trait",
    "try",
    "use",
    "while",
];
const ZIG: &[&str] = &[
    "const",
    "var",
    "fn",
    "pub",
    "return",
    "if",
    "else",
    "while",
    "for",
    "switch",
    "struct",
    "enum",
    "union",
    "try",
    "catch",
    "defer",
    "errdefer",
    "comptime",
    "inline",
    "break",
    "continue",
    "test",
    "usingnamespace",
];

const C_LITERALS: &[&str] = &["true", "false", "null", "nullptr", "NULL", "undefined", "nil"];

impl Rules {
    fn of(language: &str) -> Option<Rules> {
        let c_like = |keywords| Rules {
            keywords,
            literals: C_LITERALS,
            line_comments: &["//"],
            block_comment: Some(("/*", "*/")),
            quotes: &['"', '\'', '`'],
            triple_quotes: false,
            capital_types: true,
            dollar_names: false,
            keys: false,
            any_case: false,
        };
        Some(match language {
            "rust" => Rules {
                quotes: &['"'],
                literals: &["true", "false", "None", "Some", "Ok", "Err"],
                ..c_like(RUST)
            },
            "javascript" => c_like(JAVASCRIPT),
            "go" => Rules {
                literals: &["true", "false", "nil", "iota"],
                ..c_like(GO)
            },
            "c" => Rules {
                quotes: &['"', '\''],
                ..c_like(C)
            },
            "java" => c_like(JAVA),
            "swift" => c_like(SWIFT),
            "zig" => Rules {
                block_comment: None,
                ..c_like(ZIG)
            },
            "php" => Rules {
                line_comments: &["//", "#"],
                dollar_names: true,
                ..c_like(PHP)
            },
            "css" => Rules {
                line_comments: &[],
                capital_types: false,
                ..c_like(CSS)
            },
            "python" => Rules {
                keywords: PYTHON,
                literals: &["True", "False", "None"],
                line_comments: &["#"],
                block_comment: None,
                quotes: &['"', '\''],
                triple_quotes: true,
                capital_types: true,
                dollar_names: false,
                keys: false,
                any_case: false,
            },
            "ruby" => Rules {
                keywords: RUBY,
                literals: &["true", "false", "nil"],
                line_comments: &["#"],
                block_comment: None,
                quotes: &['"', '\''],
                triple_quotes: false,
                capital_types: true,
                dollar_names: false,
                keys: false,
                any_case: false,
            },
            "shell" => Rules {
                keywords: SHELL,
                literals: &["true", "false"],
                line_comments: &["#"],
                block_comment: None,
                quotes: &['"', '\''],
                triple_quotes: false,
                capital_types: false,
                dollar_names: true,
                keys: false,
                any_case: false,
            },
            "toml" => Rules {
                keywords: &[],
                literals: &["true", "false"],
                line_comments: &["#", ";"],
                block_comment: None,
                quotes: &['"', '\''],
                triple_quotes: true,
                capital_types: false,
                dollar_names: false,
                keys: true,
                any_case: false,
            },
            "json" => Rules {
                keywords: &[],
                literals: &["true", "false", "null"],
                line_comments: &["//"],
                block_comment: Some(("/*", "*/")),
                quotes: &['"'],
                triple_quotes: false,
                capital_types: false,
                dollar_names: false,
                keys: false,
                any_case: false,
            },
            "sql" => Rules {
                keywords: SQL,
                literals: &["true", "false", "null"],
                line_comments: &["--"],
                block_comment: Some(("/*", "*/")),
                quotes: &['\'', '"'],
                triple_quotes: false,
                capital_types: false,
                dollar_names: false,
                keys: false,
                any_case: true,
            },
            "lua" => Rules {
                keywords: LUA,
                literals: &["true", "false", "nil"],
                line_comments: &["--"],
                block_comment: Some(("--[[", "]]")),
                quotes: &['"', '\''],
                triple_quotes: false,
                capital_types: false,
                dollar_names: false,
                keys: false,
                any_case: false,
            },
            _ => return None,
        })
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Highlights code by `rules`, adding `base` to every range.
fn code(text: &str, base: usize, rules: &Rules, out: &mut Vec<(Range<usize>, Token)>) {
    let rust = std::ptr::eq(rules.keywords, RUST);
    let css = std::ptr::eq(rules.keywords, CSS);
    let script = std::ptr::eq(rules.keywords, JAVASCRIPT);
    let mut i = 0;
    // The last thing before this that isn't space or a comment: `/` after a
    // value divides, and starts a pattern elsewhere.
    let mut before = "";
    let mut line_start = true;
    let push = |out: &mut Vec<(Range<usize>, Token)>, range: Range<usize>, token| {
        if !range.is_empty() {
            out.push((base + range.start..base + range.end, token));
        }
    };
    while i < text.len() {
        let rest = &text[i..];
        let c = rest.chars().next().unwrap_or(' ');
        if c == '\n' {
            line_start = true;
            i += 1;
            continue;
        }
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        let at_line_start = std::mem::take(&mut line_start);
        if rules.line_comments.iter().any(|open| rest.starts_with(open)) {
            let end = rest.find('\n').map_or(text.len(), |n| i + n);
            push(out, i..end, Token::Comment);
            i = end;
            continue;
        }
        if let Some((open, close)) = rules.block_comment
            && rest.starts_with(open)
        {
            let end = rest[open.len()..]
                .find(close)
                .map_or(text.len(), |n| i + open.len() + n + close.len());
            push(out, i..end, Token::Comment);
            i = end;
            continue;
        }
        if rules.triple_quotes
            && let Some(quote) = ["\"\"\"", "'''"].into_iter().find(|q| rest.starts_with(q))
        {
            let end = rest[3..].find(quote).map_or(text.len(), |n| i + 3 + n + 3);
            push(out, i..end, Token::String);
            i = end;
            continue;
        }
        if rust && let Some(len) = raw_string(rest) {
            push(out, i..i + len, Token::String);
            i += len;
            continue;
        }
        if rules.quotes.contains(&c) {
            let end = string_end(text, i, c, rust);
            push(out, i..end, Token::String);
            i = end;
            before = "x";
            continue;
        }
        if script
            && c == '/'
            && let Some(len) = pattern(rest, before)
        {
            push(out, i..i + len, Token::String);
            i += len;
            before = "x";
            continue;
        }
        // A Rust lifetime or character.
        if c == '\'' && rust {
            let after = &rest[1..];
            let close = if after.starts_with('\\') {
                // `'\n'`, `'\u{1f600}'`.
                after.char_indices().skip(2).take(10).find(|(_, ch)| *ch == '\'')
            } else {
                after.char_indices().nth(1).filter(|(_, ch)| *ch == '\'')
            };
            if let Some((n, _)) = close {
                push(out, i..i + 1 + n + 1, Token::String);
                i += 1 + n + 1;
            } else {
                let len = 1 + after.find(|ch: char| !is_word(ch)).unwrap_or(after.len());
                push(out, i..i + len, Token::Type);
                i += len;
            }
            continue;
        }
        if c.is_ascii_digit() {
            let len = rest
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '.'))
                .unwrap_or(rest.len());
            // `1..2` is two numbers and a range.
            let len = rest[..len].find("..").unwrap_or(len);
            push(out, i..i + len.max(1), Token::Number);
            i += len.max(1);
            before = "x";
            continue;
        }
        if rules.dollar_names && c == '$' {
            let after = &rest[1..];
            let len = if after.starts_with('{') {
                after.find('}').map_or(after.len(), |n| n + 1)
            } else {
                after.find(|ch: char| !is_word(ch)).unwrap_or(after.len())
            };
            push(out, i..i + 1 + len, Token::Key);
            i += 1 + len;
            continue;
        }
        let word_start = is_word(c) || !c.is_alphanumeric() && rules.keywords.iter().any(|k| k.starts_with(c));
        if word_start {
            let lead = if is_word(c) { 0 } else { 1 };
            let len = lead
                + rest[lead..]
                    .find(|ch: char| !(is_word(ch) || ch == '-' && css || ch == '?' && !rust))
                    .unwrap_or(rest.len() - lead);
            if len == 0 {
                i += c.len_utf8();
                continue;
            }
            let word = &rest[..len];
            let after = rest[len..].trim_start_matches([' ', '\t']);
            let keyword = if rules.any_case {
                rules.keywords.iter().any(|k| k.eq_ignore_ascii_case(word))
            } else {
                rules.keywords.contains(&word)
            };
            let token = if rules.keys && at_line_start && (after.starts_with('=') || after.starts_with('.')) {
                Some(Token::Key)
            } else if keyword {
                Some(Token::Keyword)
            } else if rules.literals.contains(&word) {
                Some(Token::Number)
            } else if after.starts_with('(') || after.starts_with("!(") && rust {
                Some(Token::Function)
            } else if rules.capital_types && word.chars().next().is_some_and(char::is_uppercase) && lead == 0 {
                Some(Token::Type)
            } else {
                None
            };
            if let Some(token) = token {
                push(out, i..i + len, token);
            }
            i += len;
            before = word;
            continue;
        }
        // TOML's [table] headings.
        if rules.keys && at_line_start && c == '[' {
            let end = rest.find('\n').map_or(text.len(), |n| i + n);
            push(out, i..end, Token::Key);
            i = end;
            continue;
        }
        i += c.len_utf8();
        before = &rest[..c.len_utf8()];
    }
}

/// How long a pattern such as `/[a-z]+/g` is, when `text` starts with one
/// and not with a division, by what's `before` it.
fn pattern(text: &str, before: &str) -> Option<usize> {
    // `</div>` closes a tag.
    if before == "<" {
        return None;
    }
    let after_value = before.ends_with(|c: char| is_word(c) || matches!(c, ')' | ']' | '}'));
    if after_value
        && !matches!(
            before,
            "return" | "typeof" | "case" | "in" | "of" | "do" | "else" | "void"
        )
    {
        return None;
    }
    let (mut escaped, mut class) = (false, false);
    for (n, c) in text.char_indices().skip(1) {
        match c {
            '\n' => return None,
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => class = true,
            ']' => class = false,
            '/' if !class => {
                let flags = text[n + 1..].find(|c: char| !c.is_ascii_alphabetic());
                return Some(flags.map_or(text.len(), |f| n + 1 + f));
            }
            _ => {}
        }
    }
    None
}

/// How long a string such as `r#"a "b""#` is, when `text` starts with one.
fn raw_string(text: &str) -> Option<usize> {
    let marked = text.strip_prefix("br").or_else(|| text.strip_prefix('r'))?;
    let hashes = marked.len() - marked.trim_start_matches('#').len();
    let inside = marked[hashes..].strip_prefix('"')?;
    let close = format!("\"{}", &marked[..hashes]);
    let open = text.len() - inside.len();
    Some(inside.find(&close).map_or(text.len(), |n| open + n + close.len()))
}

/// Where a string opened by `quote` at `start` ends: after its closing
/// quote, or at the end of its line when it isn't closed there and strings
/// don't run on, as a backtick's does and Rust's do.
fn string_end(text: &str, start: usize, quote: char, runs_on: bool) -> usize {
    let mut escaped = false;
    for (n, c) in text[start + quote.len_utf8()..].char_indices() {
        let at = start + quote.len_utf8() + n;
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            return at + c.len_utf8();
        } else if c == '\n' && quote != '`' && !runs_on {
            return at;
        }
    }
    text.len()
}

fn yaml(text: &str, base: usize, out: &mut Vec<(Range<usize>, Token)>) {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let indent = body.len() - body.trim_start().len();
        let trimmed = body.trim_start();
        let mut start = indent;
        if trimmed.starts_with('#') {
            out.push((base + at + indent..base + at + body.len(), Token::Comment));
            at += line.len();
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("- ") {
            out.push((base + at + indent..base + at + indent + 1, Token::Marker));
            start = body.len() - rest.len();
        }
        let item = &body[start..];
        let value_start = match yaml_key(item) {
            Some(colon) => {
                out.push((base + at + start..base + at + start + colon, Token::Key));
                start + colon + 1
            }
            None => start,
        };
        let value = &body[value_start..];
        let comment = value.find(" #");
        let shown = &value[..comment.unwrap_or(value.len())];
        let lead = shown.len() - shown.trim_start().len();
        let word = shown.trim();
        if !word.is_empty() {
            let from = base + at + value_start + lead;
            let token = if word.starts_with(['"', '\'']) {
                Some(Token::String)
            } else if word.parse::<f64>().is_ok() || matches!(word, "true" | "false" | "null" | "~" | "yes" | "no") {
                Some(Token::Number)
            } else {
                None
            };
            if let Some(token) = token {
                out.push((from..from + word.len(), token));
            }
        }
        if let Some(c) = comment {
            out.push((base + at + value_start + c + 1..base + at + body.len(), Token::Comment));
        }
        at += line.len();
    }
}

/// Where a YAML line's key ends, at its colon.
fn yaml_key(item: &str) -> Option<usize> {
    if item.starts_with(['"', '\'', '{', '[', '#']) {
        return None;
    }
    let colon = item.find(": ").or_else(|| item.strip_suffix(':').map(str::len))?;
    let key = &item[..colon];
    (!key.is_empty() && !key.contains(' ')).then_some(colon)
}

fn html(text: &str, base: usize, out: &mut Vec<(Range<usize>, Token)>) {
    let mut i = 0;
    while let Some(open) = text[i..].find('<') {
        let start = i + open;
        if text[start..].starts_with("<!--") {
            let end = text[start..].find("-->").map_or(text.len(), |n| start + n + 3);
            out.push((base + start..base + end, Token::Comment));
            i = end;
            continue;
        }
        let end = text[start..].find('>').map_or(text.len(), |n| start + n + 1);
        let tag = &text[start..end];
        let name_start = tag.find(|c: char| c.is_alphanumeric()).unwrap_or(tag.len());
        let name_len = tag[name_start..]
            .find(|c: char| !(c.is_alphanumeric() || c == '-' || c == ':'))
            .unwrap_or(tag.len() - name_start);
        if name_len > 0 {
            out.push((
                base + start + name_start..base + start + name_start + name_len,
                Token::Keyword,
            ));
        }
        // Attributes and their quoted values.
        let mut j = name_start + name_len;
        while j < tag.len() {
            let c = tag[j..].chars().next().unwrap_or(' ');
            if c == '"' || c == '\'' {
                let close = tag[j + 1..].find(c).map_or(tag.len(), |n| j + 1 + n + 1);
                out.push((base + start + j..base + start + close, Token::String));
                j = close;
            } else if is_word(c) {
                let len = tag[j..]
                    .find(|ch: char| !(is_word(ch) || ch == '-' || ch == ':'))
                    .unwrap_or(tag.len() - j);
                out.push((base + start + j..base + start + j + len, Token::Key));
                j += len;
            } else {
                j += c.len_utf8();
            }
        }
        i = end;
    }
}

/// Markdown: headings, list and quote markers, emphasis, code, links, and
/// fenced blocks in their own language. Frontmatter reads as YAML.
fn markdown(text: &str, base: usize, out: &mut Vec<(Range<usize>, Token)>) {
    let mut at = 0;
    let mut lines = text.split_inclusive('\n').peekable();
    // Frontmatter, between `---` lines at the very start.
    if text.starts_with("---\n") || text.starts_with("---\r\n") {
        let first = lines.next().unwrap_or_default();
        out.push((base..base + 3, Token::Marker));
        at += first.len();
        let start = at;
        let mut closed = None;
        for line in lines.by_ref() {
            if line.trim_end() == "---" {
                closed = Some((at, line.len()));
                at += line.len();
                break;
            }
            at += line.len();
        }
        let end = closed.map_or(at, |(c, _)| c);
        yaml(&text[start..end], base + start, out);
        if let Some((c, _)) = closed {
            out.push((base + c..base + c + 3, Token::Marker));
        }
    }
    let mut fence: Option<(String, usize, String)> = None;
    for line in lines {
        let body = line.trim_end_matches(['\n', '\r']);
        let trimmed = body.trim_start();
        let indent = body.len() - trimmed.len();
        if let Some((marker, start, lang)) = &fence {
            if trimmed.starts_with(marker.as_str())
                && trimmed
                    .trim_end_matches(marker.chars().next().unwrap_or('`'))
                    .trim()
                    .is_empty()
            {
                let inner = &text[*start..at];
                let mut inside = Vec::new();
                match language(lang) {
                    "markdown" | "text" => {}
                    "yaml" => yaml(inner, base + start, &mut inside),
                    "html" => html(inner, base + start, &mut inside),
                    other => {
                        if let Some(rules) = Rules::of(other) {
                            code(inner, base + start, &rules, &mut inside)
                        }
                    }
                }
                out.extend(inside);
                out.push((base + at + indent..base + at + body.len(), Token::Marker));
                fence = None;
            }
            at += line.len();
            continue;
        }
        if let Some(marker) = ["```", "~~~"].into_iter().find(|m| trimmed.starts_with(m)) {
            let run = trimmed.len() - trimmed.trim_start_matches(marker.chars().next().unwrap_or('`')).len();
            let lang = trimmed[run..].split_whitespace().next().unwrap_or_default().to_string();
            out.push((base + at + indent..base + at + indent + run, Token::Marker));
            if !lang.is_empty() {
                out.push((base + at + indent + run..base + at + body.len(), Token::Type));
            }
            fence = Some((trimmed[..run].to_string(), at + line.len(), lang));
            at += line.len();
            continue;
        }
        if trimmed.starts_with('#') {
            let hashes = trimmed.len() - trimmed.trim_start_matches('#').len();
            if hashes <= 6 && trimmed[hashes..].starts_with(' ') || trimmed.len() == hashes {
                out.push((base + at + indent..base + at + body.len(), Token::Heading));
                at += line.len();
                continue;
            }
        }
        if !trimmed.is_empty()
            && trimmed.chars().all(|c| c == '-' || c == '*' || c == '_' || c == ' ')
            && trimmed.replace(' ', "").len() >= 3
        {
            out.push((base + at + indent..base + at + body.len(), Token::Marker));
            at += line.len();
            continue;
        }
        let mut start = indent;
        let mut rest = trimmed;
        loop {
            let marker = if let Some(r) = rest.strip_prefix("> ").or_else(|| rest.strip_prefix('>')) {
                Some(rest.len() - r.len())
            } else if let Some(r) = ["- [ ] ", "- [x] ", "- [X] ", "* [ ] ", "* [x] ", "- ", "* ", "+ "]
                .into_iter()
                .find_map(|m| rest.strip_prefix(m))
            {
                Some(rest.len() - r.len())
            } else {
                let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
                (digits > 0 && (rest[digits..].starts_with(". ") || rest[digits..].starts_with(") ")))
                    .then_some(digits + 2)
            };
            let Some(len) = marker else { break };
            out.push((base + at + start..base + at + start + len, Token::Marker));
            start += len;
            rest = &rest[len..];
        }
        inline(&body[start..], base + at + start, out);
        at += line.len();
    }
}

/// Code spans, links, wikilinks and emphasis in a line of markdown.
fn inline(text: &str, base: usize, out: &mut Vec<(Range<usize>, Token)>) {
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let c = rest.chars().next().unwrap_or(' ');
        if c == '`' {
            let ticks = rest.len() - rest.trim_start_matches('`').len();
            let close = rest[ticks..].find(&rest[..ticks]);
            if let Some(n) = close {
                let end = i + ticks + n + ticks;
                out.push((base + i..base + end, Token::Code));
                i = end;
                continue;
            }
        }
        if (rest.starts_with("[[") || rest.starts_with("![["))
            && let Some(n) = rest.find("]]")
        {
            out.push((base + i..base + i + n + 2, Token::Link));
            i += n + 2;
            continue;
        }
        if c == '[' || rest.starts_with("![") {
            let lead = if c == '!' { 1 } else { 0 };
            if let Some(close) = rest[lead..].find("](")
                && let Some(end) = rest[lead + close..].find(')')
            {
                let end = i + lead + close + end + 1;
                out.push((base + i..base + end, Token::Link));
                i = end;
                continue;
            }
        }
        if rest.starts_with("**") || rest.starts_with("__") {
            let mark = &rest[..2];
            if let Some(n) = rest[2..].find(mark).filter(|n| *n > 0) {
                let end = i + 2 + n + 2;
                out.push((base + i..base + end, Token::Emphasis));
                i = end;
                continue;
            }
        }
        if (c == '*' || c == '_') && rest[1..].starts_with(|ch: char| !ch.is_whitespace()) {
            let word_before = text[..i].chars().next_back().is_some_and(is_word);
            if !(c == '_' && word_before)
                && let Some(n) = rest[1..].find(c).filter(|n| *n > 0)
            {
                let end = i + 1 + n + 1;
                out.push((base + i..base + end, Token::Emphasis));
                i = end;
                continue;
            }
        }
        i += c.len_utf8();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(language: &str, text: &str) -> Vec<(String, Token)> {
        highlight(language, text)
            .into_iter()
            .map(|(range, token)| (text[range].to_string(), token))
            .collect()
    }

    #[test]
    fn a_quote_in_a_pattern_or_a_raw_string_doesnt_open_a_string() {
        let got = runs("ts", "const a = b.replace(/[`/']+/g, '') / c / d;\nlet e = 1;\n");
        assert!(got.contains(&("/[`/']+/g".into(), Token::String)), "{got:?}");
        assert!(got.contains(&("let".into(), Token::Keyword)), "{got:?}");
        assert!(!got.contains(&("/ c /".into(), Token::String)), "{got:?}");
        let got = runs("tsx", "<b>a</b> <i>b</i>");
        assert!(!got.iter().any(|(_, t)| *t == Token::String), "{got:?}");
        let got = runs(
            "rs",
            "let a = r#\"{\"b\": 1}\"#;\nlet c = '\\'';\nlet d = '\"';\nlet e = \"f\n  g\";\nlet h = 1;\n",
        );
        let strings: Vec<&str> = got
            .iter()
            .filter(|(_, t)| *t == Token::String)
            .map(|(s, _)| s.as_str())
            .collect();
        assert_eq!(strings, ["r#\"{\"b\": 1}\"#", "'\\''", "'\"'", "\"f\n  g\""]);
        assert_eq!(got.iter().filter(|(s, _)| s == "let").count(), 5);
    }

    #[test]
    fn rust_has_keywords_strings_comments_and_calls() {
        let got = runs(
            "rs",
            "fn main() {\n    let s = \"hi\"; // greet\n    run(1.5, Some(x));\n}\n",
        );
        assert_eq!(
            got,
            [
                ("fn".into(), Token::Keyword),
                ("main".into(), Token::Function),
                ("let".into(), Token::Keyword),
                ("\"hi\"".into(), Token::String),
                ("// greet".into(), Token::Comment),
                ("run".into(), Token::Function),
                ("1.5".into(), Token::Number),
                ("Some".into(), Token::Number),
            ]
        );
        let got = runs("rust", "impl<'a> Merge for List<'a> {}");
        assert!(got.contains(&("'a".into(), Token::Type)));
        assert!(got.contains(&("Merge".into(), Token::Type)));
    }

    #[test]
    fn python_reads_triple_quotes_and_hash_comments() {
        let got = runs(
            "python",
            "def f():\n    \"\"\"Doc\n    more\"\"\"\n    return None  # nothing\n",
        );
        assert_eq!(got[0], ("def".into(), Token::Keyword));
        assert_eq!(got[1], ("f".into(), Token::Function));
        assert_eq!(got[2], ("\"\"\"Doc\n    more\"\"\"".into(), Token::String));
        assert!(got.contains(&("# nothing".into(), Token::Comment)));
        assert!(got.contains(&("None".into(), Token::Number)));
    }

    #[test]
    fn markdown_highlights_its_fenced_blocks_in_their_language() {
        let text = "---\ntitle: Plan\n---\n# Heading\n\n- an `item` with **bold** and [[Note]]\n\n```yaml\nsync:\n  idle_ms: 3000   # longer\n```\n";
        let got = runs("md", text);
        assert!(got.contains(&("title".into(), Token::Key)));
        assert!(got.contains(&("# Heading".into(), Token::Heading)));
        assert!(got.contains(&("- ".into(), Token::Marker)));
        assert!(got.contains(&("`item`".into(), Token::Code)));
        assert!(got.contains(&("**bold**".into(), Token::Emphasis)));
        assert!(got.contains(&("[[Note]]".into(), Token::Link)));
        assert!(got.contains(&("yaml".into(), Token::Type)));
        assert!(got.contains(&("idle_ms".into(), Token::Key)));
        assert!(got.contains(&("3000".into(), Token::Number)));
        assert!(got.contains(&("# longer".into(), Token::Comment)));
    }

    #[test]
    fn runs_are_in_order_and_on_character_boundaries() {
        for (language, text) in [
            ("rs", "let é = \"ünïcode\"; // ✓\n'x' 'lifetime"),
            ("md", "> quote *é* `ü\n1. item [a](b)\n```rs\nfn x() {}\n"),
            ("sh", "echo \"$HOME\" ${x} # done"),
            ("toml", "[package]\nname = \"kb\" # name\n"),
            ("html", "<a href=\"x\">t</a><!-- c -->"),
            ("text", "nothing"),
        ] {
            let mut last = 0;
            for (range, _) in highlight(language, text) {
                assert!(range.start >= last && range.end <= text.len(), "{language}: {range:?}");
                assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end));
                last = range.end;
            }
        }
    }

    #[test]
    fn runs_split_by_line() {
        let text = "a `b\nc` d\n/* x\ny */\n";
        let runs = highlight("js", text);
        let lines = by_line(text, &runs);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0], [(2..4, Token::String)]);
        assert_eq!(lines[1], [(0..2, Token::String)]);
        assert_eq!(lines[2], [(0..4, Token::Comment)]);
        assert_eq!(lines[3], [(0..4, Token::Comment)]);
    }

    #[test]
    fn languages_come_from_names_and_paths() {
        assert_eq!(language("src/merge.rs"), "rust");
        assert_eq!(language("Rust"), "rust");
        assert_eq!(language("typescript"), "javascript");
        assert_eq!(language("notes/plan.md"), "markdown");
        assert_eq!(language("Makefile"), "shell");
        assert_eq!(language("unknown.xyz"), "text");
    }
}
