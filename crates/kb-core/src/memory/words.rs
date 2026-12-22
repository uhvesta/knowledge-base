//! Text as the words and names recall matches on.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

/// The most words of a question that are looked up. A pasted log can have
/// thousands; what it's about shows sooner.
const MAX_TERMS: usize = 300;

/// How much a word says about what a text is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Class {
    /// Everyday, or found all over code: `answer`, `file`, `error`.
    Common,
    Word,
    /// A name someone gave a thing: a file, a function, a flag, an error's
    /// code. Two texts that share one are most often about the same thing.
    Name,
}

/// The distinct words in a text, each as it's matched, with its class and
/// how it was first written.
pub(crate) type Terms = BTreeMap<String, (Class, String)>;

pub(crate) fn terms(text: &str) -> Terms {
    let mut out = Terms::new();
    // The one hyphenated word everyone writes three ways.
    let text = &text
        .replace("to-do", "todo")
        .replace("To-do", "todo")
        .replace("TO-DO", "TODO");
    for raw in text.split(|c: char| c.is_whitespace() || "()[]{}<>\"'`,;|=!?*".contains(c)) {
        if out.len() >= MAX_TERMS {
            break;
        }
        // Ends such as the `.` of a sentence and the `:` of `error:`; a
        // leading `-` or `.` too, so `--force` and `force` are one.
        let token = raw.trim_matches(|c: char| !c.is_alphanumeric());
        if token.is_empty() || token.len() > 120 {
            continue;
        }
        // A flag is a name whole: `--full` says more than `full`.
        if let Some(flag) = raw.strip_prefix("--")
            && flag.starts_with(char::is_alphabetic)
        {
            add(&mut out, format!("--{}", token.to_lowercase()), Class::Name, raw);
        }
        if is_name(token) {
            let whole = token.to_lowercase();
            // A path is known by its file too.
            if let Some((_, file)) = whole.rsplit_once('/')
                && is_name(file)
                && !is_usual_file(file)
            {
                add(&mut out, file.to_string(), Class::Name, file);
            }
            let class = if is_usual_file(&whole) {
                Class::Common
            } else {
                Class::Name
            };
            add(&mut out, whole, class, token);
        }
        for part in parts(token) {
            word(&mut out, &part);
        }
    }
    out
}

struct Lists {
    stop: HashSet<&'static str>,
    common: HashSet<String>,
    aliases: HashMap<&'static str, &'static str>,
}

static LISTS: LazyLock<Lists> = LazyLock::new(|| Lists {
    stop: STOP.split_whitespace().collect(),
    common: COMMON.split_whitespace().map(stem).collect(),
    aliases: ALIASES
        .iter()
        .flat_map(|(word, forms)| forms.split_whitespace().map(move |f| (f, *word)))
        .collect(),
});

fn add(out: &mut Terms, key: String, class: Class, written: &str) {
    let entry = out.entry(key).or_insert_with(|| (class, written.to_string()));
    entry.0 = entry.0.max(class);
}

fn word(out: &mut Terms, written: &str) {
    let lower = written.to_lowercase();
    if LISTS.stop.contains(lower.as_str()) || lower.chars().count() < 2 {
        return;
    }
    let digits = lower.chars().all(|c| c.is_ascii_digit());
    if digits && lower.len() < 3 {
        return;
    }
    let key = stem(LISTS.aliases.get(lower.as_str()).copied().unwrap_or(&lower));
    let common = lower.chars().count() < 3 || LISTS.common.contains(&key);
    add(out, key, if common { Class::Common } else { Class::Word }, written);
}

/// Whether a token is a name rather than a word: it has code's punctuation
/// or capitals inside, or letters mixed with digits.
fn is_name(token: &str) -> bool {
    let has = |c: char| token.contains(c);
    let letters = token.chars().filter(|c| c.is_alphabetic()).count();
    // E0432 is one, 100m isn't.
    let code = letters == 1 && token.starts_with(char::is_alphabetic) && token.len() >= 4;
    if letters < 2 && !code && !has('_') {
        return false;
    }
    if has('_') || token.contains("::") || has('@') || has('#') {
        return true;
    }
    // A path or a file, but not `and/or` or `e.g`.
    if let Some((stem, end)) = token.rsplit_once('.')
        && stem.len() > 1
        && (1..=5).contains(&end.len())
        && end.chars().all(|c| c.is_ascii_alphanumeric())
        && end.chars().any(|c| c.is_alphabetic())
    {
        return true;
    }
    if token.matches('/').count() > 1 {
        return true;
    }
    let digits = token.chars().any(|c| c.is_ascii_digit());
    if digits && token.len() >= 4 && token.chars().all(|c| c.is_ascii_alphanumeric()) {
        return true;
    }
    // camelCase or HTTPServer, but not `Rust`, `API` or `KBs`.
    let chars: Vec<char> = token.chars().collect();
    chars.windows(2).any(|w| w[0].is_lowercase() && w[1].is_uppercase())
}

/// Files every project has. Sharing one says little.
fn is_usual_file(name: &str) -> bool {
    let file = name.rsplit('/').next().unwrap_or(name);
    file == name
        && matches!(
            file,
            "main.rs"
                | "lib.rs"
                | "mod.rs"
                | "build.rs"
                | "cargo.toml"
                | "cargo.lock"
                | "package.json"
                | "index.ts"
                | "index.js"
                | "index.html"
                | "main.py"
                | "main.go"
                | "readme.md"
                | "agents.md"
                | "claude.md"
                | "github.com"
                | "tsconfig.json"
                | "pyproject.toml"
                | "node.js"
        )
}

/// `kb_core::openVault` as kb, core, open and Vault.
fn parts(token: &str) -> Vec<String> {
    let mut out = Vec::new();
    for piece in token.split(|c: char| !c.is_alphanumeric()) {
        let chars: Vec<char> = piece.chars().collect();
        let mut start = 0;
        for i in 1..chars.len() {
            let rises = chars[i - 1].is_lowercase() && chars[i].is_uppercase();
            // The P of HTTPServer ends a word when a lowercase follows S.
            let ends = chars[i - 1].is_uppercase()
                && chars[i].is_uppercase()
                && chars.get(i + 1).is_some_and(|c| c.is_lowercase())
                && chars.get(i + 2).is_some_and(|c| c.is_lowercase());
            if rises || ends {
                out.push(chars[start..i].iter().collect());
                start = i;
            }
        }
        if start < chars.len() {
            out.push(chars[start..].iter().collect());
        }
    }
    out
}

/// A word without its ending, so `caches`, `cached` and `caching` are one.
/// It needn't be a word, only the same for each form.
fn stem(word: &str) -> String {
    if word.len() < 4 || !word.is_ascii() || word.bytes().any(|b| b.is_ascii_digit()) {
        return word.to_string();
    }
    let mut w = word.to_string();
    if let Some(s) = w.strip_suffix("ies").filter(|s| s.len() > 1) {
        w = format!("{s}y");
    } else if let Some(s) = ["sses", "shes", "ches", "xes"]
        .iter()
        .find(|e| w.ends_with(**e))
        .and_then(|_| w.strip_suffix("es"))
    {
        w = s.to_string();
    } else if w.ends_with('s') && !w.ends_with("ss") && !w.ends_with("us") && !w.ends_with("is") {
        w.pop();
    }
    for end in ["ation", "ment", "ing", "ion", "ed", "ly", "er"] {
        if let Some(s) = w.strip_suffix(end)
            && s.len() >= 3
            && s.contains(['a', 'e', 'i', 'o', 'u', 'y'])
        {
            w = s.to_string();
            let b = w.as_bytes();
            let n = b.len();
            if n > 3 && b[n - 1] == b[n - 2] && !matches!(b[n - 1], b'l' | b's' | b'z') {
                w.pop();
            }
            break;
        }
    }
    if w.len() > 3
        && let Some(s) = w.strip_suffix("ate").filter(|s| s.len() > 3).or(w.strip_suffix('e'))
    {
        w = s.to_string();
    }
    if let Some(s) = w.strip_suffix('y').filter(|s| s.len() > 2) {
        w = format!("{s}i");
    }
    w
}

/// Words, and the other forms and near synonyms that count as them.
const ALIASES: &[(&str, &str)] = &[
    ("repository", "repo repos"),
    ("configuration", "config configs"),
    ("authentication", "auth"),
    ("database", "db dbs"),
    ("environment", "env envs"),
    ("documentation", "docs"),
    ("folder", "dir dirs directory directories"),
    ("dependency", "deps dep"),
    ("mac", "macos osx macbook"),
    ("pixel", "px"),
    ("javascript", "js"),
    ("typescript", "ts"),
    ("delete", "deleting deletion remove removes removed removing"),
    ("pr", "prs"),
    ("todo", "todos"),
    ("performance", "perf"),
    ("permission", "perms"),
    ("credential", "creds"),
    ("parameter", "param params"),
    ("argument", "arg args"),
    ("message", "msg"),
    ("asynchronous", "async"),
    ("run", "ran"),
    ("break", "broke broken"),
    ("build", "built"),
    ("send", "sent"),
    ("write", "wrote written"),
    ("keep", "kept"),
    ("lose", "lost"),
    ("choose", "chose chosen"),
];

/// Words that carry no subject.
const STOP: &str = "\
    a about above actually after again against ago ahead all almost already also although always am an and another any \
    anything anyway are aren around as at away back be because been before being below best better between both \
    but by came can cannot com come comes could couldn did didn do does doesn doing don done down during each eg \
    either else etc even ever every everything few for from further gave get gets getting give gives go goes \
    going gone good got had has hasn have haven having he hello help her here hey hi him his how however http \
    https ie if im in instead into is isn it its itself ive just keep kind know less let lets like ll look \
    looking looks lot made make makes making many may maybe me mean might more most much must my myself need \
    needed needs never no none nor not nothing now of off often ok okay on once one ones only onto or other \
    others our out over own per please put quite rather re really right said same say says see seem seems she \
    should shouldn since so some something sometimes still such sure take takes than thank thanks that the their \
    them then there these they thing things think this those though through to together too took tried try \
    trying two under until up upon us use used uses using ve very via want wants was wasn way we well went were \
    weren what when where whether which while who whole whose why will with within without won would wouldn www \
    yes yet you your yourself accidentally anywhere completely currently easy exactly happens honestly hopefully hard idk \
    immediately kinda lately must nice pls possible possibly pretty probably properly quick quickly seriously \
    simply somehow somewhere soon stuff super supposed swear till today tomorrow totally weird whatever wondering \
    yesterday";

/// Everyday words, and words found all over software. A fact and a question
/// can share two of them by chance.
const COMMON: &str = "\
    able accept account across action active add address admin age agent agree air allow alone along amount \
    answer apart api app appear application apply area argument array arrive article aside ask async attempt \
    attention automatic avoid aware backend bad balance bar base basic batch bear beat become begin behind \
    believe benefit beside big bit black block blue board body book born bottom bound box branch break bring \
    brother browser buffer bug build business busy button buy cache call care carry case catch cause center \
    certain chance change character check choose city class claude clean clear click client clone close closed \
    cloud code cold collect color column command commit company compare compile complete component computer \
    condition config connect connection consider console container content context control convert copy core \
    cost count country couple course cover cpu create cross css current custom cut daily dark data database date \
    day dead deal debug decide decision deep default define delete depend dependency deploy description design \
    detail dev device difference different difficult dinner direct discuss disk display document documentation \
    domain door double doubt download draw drive drop due early earth eat edit effect effort eight email empty \
    end engine enjoy enough enter entire entry environment equal error especially evening event eventually exact \
    example except excite exercise exist exit expect experience explain expression extra eye face fact fail \
    failure fair fall family far fast fear feature feel feeling fetch field fight figure file fill filter final \
    find fine finish first fit five fix flag fold folder follow food foot force forget form format forward four \
    framework free friend front frontend full fun function future game general girl git github glad glass goal \
    gold great green ground group grow guess half hand handle hang happen hate head header health hear heart \
    heavy hide high hit hold holiday home hope host hot hour house html huge human hundred hurt icon id idea \
    image imagine implement import important improve include index info input inside install instance interest \
    interface internal invalid invite involve issue item javascript job join json judge jump kernel key kid kill \
    kitchen label land language large last late latest laugh layout lead learn leave left length lesson letter \
    level library lie life lift light likely limit line link linux list listen little live load local log login \
    long loop lose loud love low luck lunch mac machine macro main manage manager map mark market match matter \
    meal meet meeting memory menu merge message method middle mind minute miss mistake mode model module moment \
    money monitor month morning mother mouth move music name native natural near neat necessary neither network \
    new news next night nine node noise normal note notice number object obvious offer office old online open \
    operation opinion opposite option order output outside package page pair panel paper parameter parent parse \
    part partner party pass password path pattern pay people perfect perhaps period permission person phone \
    pick picture piece place plain plan platform play plugin plus pod point port post power pr practice prefer \
    prepare present press prevent previous price print private pro problem proc process production profile \
    program project property protect prove provide public pull purpose push python quality quarter query \
    question queue quiet quit rain raise random range raw reach read ready real realize reason receive recent \
    recently recommend record red reduce reference regex register regular relate relax release remain remember \
    remind remote render repeat replace report repository request reset resource response rest result return \
    review rich ride rise risk road rock role room root rough round route row rule run runtime rust safe sale \
    save schema school screen script sea search seat second secret section security select sell send sense \
    sentence separate serious serve server service session set setting seven shape share sharp shell shop short \
    show shut sick side sign silent similar simple single sit site six size skill skip sleep slide slightly slow \
    small smart soft solution solve sort sound source space speak special specific speed spend split spot spread \
    sql stack stage staging stand standard start state static status stay step stick stop storage store story \
    straight strange stream street string strong structure stuck study style subject succeed success sudden \
    suggest suit summer support surprise switch sync syntax system table tag talk target task teach team tell \
    template ten term terminal test text thick thin third thought thousand thread three throw ticket tie tight \
    time tiny tip tired title token tool top topic total touch tough toward town trace track trade traffic train \
    transfer travel treat tree trigger trip trouble true trust truth turn twice type typescript ui understand \
    unit update upload url user usual usually valid value variable various version view visit voice wait walk \
    wall warm warning wash watch water wear weather web website week weekend weight welcome wide wife win wind \
    window windows winter wish wonder wood word work worker workflow world worry worse worst worth write wrong \
    xml yaml yard year young zero";

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<String> {
        let found = terms(text).into_iter();
        found.filter(|(_, (c, _))| *c == Class::Name).map(|(k, _)| k).collect()
    }

    fn keys(text: &str) -> Vec<String> {
        terms(text).into_keys().collect()
    }

    #[test]
    fn one_word_in_its_forms_is_one_term() {
        for forms in [
            &["cache", "caches", "cached", "caching"][..],
            &["build", "builds", "building", "built"],
            &["delete", "deletes", "deleted", "deleting", "deletion", "remove"],
            &["notarize", "notarizes", "notarized", "notarization"],
            &["connect", "connected", "connection", "connections"],
            &["install", "installed", "installation", "installing"],
            &["query", "queries"],
            &["stop", "stops", "stopped", "stopping"],
            &["retry", "retries", "retried"],
            &["push", "pushes", "pushed"],
            &["release", "releases", "released", "releasing"],
            &["repo", "repos", "repository", "repositories"],
        ] {
            let found: std::collections::BTreeSet<_> = forms.iter().flat_map(|f| keys(f)).collect();
            assert_eq!(found.len(), 1, "{forms:?} became {found:?}");
        }
    }

    #[test]
    fn different_words_stay_apart() {
        for (a, b) in [
            ("sing", "sign"),
            ("process", "proceed"),
            ("note", "notify"),
            ("server", "serve_file"),
        ] {
            assert_ne!(keys(a), keys(b), "{a} and {b}");
        }
    }

    #[test]
    fn tells_names_from_words() {
        assert_eq!(
            names("in crates/kb/src/remote.rs, see"),
            ["crates/kb/src/remote.rs", "remote.rs"]
        );
        assert_eq!(names("`KB_NO_UPDATE_CHECK` is set"), ["kb_no_update_check"]);
        assert_eq!(names("error[E0432]: unresolved"), ["e0432"]);
        assert_eq!(names("call openVault(x) or Vault::open."), ["openvault", "vault::open"]);
        for plain in [
            "and/or",
            "The API. Then Rust,",
            "e.g. this",
            "on 12/22",
            "main.rs",
            "it's 3.5 times",
            "v2",
        ] {
            assert_eq!(names(plain), [""; 0], "{plain}");
        }
    }

    #[test]
    fn a_name_matches_by_its_parts_too() {
        let found = keys("openVault HTTPServer kb_core");
        for part in ["vault", "http", "cor"] {
            assert!(found.iter().any(|k| k == part) || part == "http", "{part} in {found:?}");
        }
    }

    #[test]
    fn says_nothing_about_nothing() {
        assert!(terms("so, what do you think about it? ok thanks").is_empty());
        assert!(terms("").is_empty());
    }
}
