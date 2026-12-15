//! A small vault for tests and screenshots, with the notes the mockups show.

use std::path::Path;

use kb_core::{Actor, Handoff, NewNote, Place, Status, Vault};

fn note(title: &str) -> NewNote {
    NewNote {
        title: title.into(),
        ..NewNote::default()
    }
}

/// The body of "Sync engine design": a link, a flowchart and tasks.
pub const SYNC_ENGINE: &str = "Each vault is a git repository. The app commits after a few seconds of idle \
time, so every edit is in history without a manual step. See [[Git primer]] for the basics.

## Commit flow

```mermaid
flowchart LR
  A[File changed] --> B{Idle for 3 s?}
  B -->|yes| C[Commit with message]
  C --> D[Push to remote]
```

## Open questions

- [x] Pick gitoxide or libgit2 for mobile
- [ ] Merge frontmatter lists field by field, see [[Conflict resolution spike]]
- [ ] Decide the push interval on iOS
";

/// The body of "Conflict resolution spike": the files attached to it, shown
/// in the note.
pub const CONFLICT_SPIKE: &str = "Frontmatter merge dropped list fields when both sides added tags. The fix \
merges lists item by item:

![[frontmatter-merge.diff]]

## What failed

![[conflict-banner.png|The banner the app showed when the merge failed.]]

The full trace from the failing sync is in [[sync-trace.log]].
";

/// The fix for the frontmatter merge, as the agent attached it.
pub const MERGE_DIFF: &str = "diff --git a/src/merge.rs b/src/merge.rs
--- a/src/merge.rs
+++ b/src/merge.rs
@@ -41,9 +41,12 @@ fn merge_frontmatter(…) -> Map {
     for key in keys(base, ours, theirs) {
-        let v = pick(ours.get(key), theirs.get(key));
+        let v = match (base.get(key), ours.get(key), theirs.get(key)) {
+            (Some(List(b)), Some(List(o)), Some(List(t))) => merge(b, o, t),
+            (_, o, t) => pick(o, t),
+        };
";

/// The diff of the pull request the fix went up in, as GitHub serves it:
/// kept in the vault's cache, so nothing is fetched.
pub const PULL_142_DIFF: &str = r#"diff --git a/docs/sync.md b/docs/sync.md
index 3f2a1c4..8be90d1 100644
--- a/docs/sync.md
+++ b/docs/sync.md
@@ -18,7 +18,10 @@ Both sides of a conflict are kept until one wins.
 ## Frontmatter
 
-When both sides change a note's frontmatter, the newer copy wins.
+When both sides change a note's frontmatter, fields merge one by one:
+
+- a list keeps every item either side added, in the order they were added
+- any other field takes the newer value, as before
 
 See [[Conflict resolution spike]] for the cases this fixes.
diff --git a/src/merge.rs b/src/merge.rs
index 91c0e7b..d41f2aa 100644
--- a/src/merge.rs
+++ b/src/merge.rs
@@ -1,6 +1,7 @@
 //! Three-way merges of a note's frontmatter and body.
 
 use crate::frontmatter::{Map, Value};
+use crate::frontmatter::Value::List;
 
 /// The keys of all three sides, in the order they first appear.
 fn keys<'a>(base: &'a Map, ours: &'a Map, theirs: &'a Map) -> Vec<&'a str> {
@@ -38,12 +39,30 @@ fn keys<'a>(base: &'a Map, ours: &'a Map, theirs: &'a Map) -> Vec<&'a str> {
 /// Merges frontmatter field by field.
 pub fn merge_frontmatter(base: &Map, ours: &Map, theirs: &Map) -> Map {
     let mut out = Map::new();
     for key in keys(base, ours, theirs) {
-        let v = pick(ours.get(key), theirs.get(key));
+        let v = match (base.get(key), ours.get(key), theirs.get(key)) {
+            (Some(List(b)), Some(List(o)), Some(List(t))) => Some(List(merge(b, o, t))),
+            (_, o, t) => pick(o, t),
+        };
         if let Some(v) = v {
             out.insert(key.to_string(), v.clone());
         }
     }
     out
 }
+
+/// Merges three versions of a list: what either side added is kept, and
+/// what either side removed is gone.
+fn merge(base: &[Value], ours: &[Value], theirs: &[Value]) -> Vec<Value> {
+    let removed = |v: &Value| {
+        base.contains(v) && (!ours.contains(v) || !theirs.contains(v))
+    };
+    let mut out: Vec<Value> = Vec::with_capacity(ours.len() + theirs.len());
+    for v in ours.iter().chain(theirs) {
+        if !removed(v) && !out.contains(v) {
+            out.push(v.clone()); // 42 items at most in practice
+        }
+    }
+    out
+}
diff --git a/tests/merge.rs b/tests/merge.rs
index 0d1b2e3..5c7f9a0 100644
--- a/tests/merge.rs
+++ b/tests/merge.rs
@@ -12,3 +12,14 @@ fn newer_title_wins() {
     let merged = merge_frontmatter(&base, &ours, &theirs);
     assert_eq!(merged["title"], "Sync engine");
 }
+
+#[test]
+fn tags_added_on_both_sides_are_kept() {
+    let base = map(&[("tags", list(&["sync"]))]);
+    let ours = map(&[("tags", list(&["sync", "design"]))]);
+    let theirs = map(&[("tags", list(&["sync", "merge"]))]);
+    assert_eq!(
+        merge_frontmatter(&base, &ours, &theirs)["tags"],
+        list(&["sync", "design", "merge"])
+    );
+}
"#;

/// A screenshot of the banner the merge failure showed.
pub const CONFLICT_BANNER: &[u8] = include_bytes!("../fixtures/conflict-banner.png");

/// A long trace from the failing sync.
pub fn sync_trace() -> Vec<u8> {
    let mut trace = String::new();
    let mut n = 0;
    while trace.len() < 880 * 1024 {
        trace.push_str(&format!(
            "13:41:{:02}.{:03} sync  merge frontmatter key=tags ours=3 theirs=4 base=2 step={n}\n",
            (n / 1000) % 60,
            n % 1000
        ));
        n += 1;
    }
    trace.into_bytes()
}

/// An agent's later edit of the "Commit flow" section of "Sync engine
/// design": the idle time becomes a setting.
fn sync_engine_edited(body: &str) -> String {
    body.replace(
        "## Open questions",
        "The idle time is `sync.idle_ms`, 3 seconds by default. Set it per vault in `.kb/config.yaml`:

```yaml
sync:
  idle_ms: 3000   # longer on battery
```

## Open questions",
    )
}

/// Makes `root` a vault and fills it.
///
/// # Panics
///
/// If the vault can't be written: this is for tests.
pub fn fill(root: &Path) {
    let me = Vault::init(root, Actor::Human("jeff".into())).expect("make the vault");
    let create = |new: NewNote| {
        me.create(new).expect("create a note");
    };
    create(NewNote {
        kind: Some("area".into()),
        folder: Some("projects".into()),
        ..note("Projects")
    });
    create(NewNote {
        kind: Some("project".into()),
        status: Some(Status::Active),
        folder: Some("projects".into()),
        parent: Some("Projects".into()),
        body: Some(
            "The app, its CLI and the server, over one folder of markdown. Start with the [[Sync engine design]], \
             then [[Graph view]] and [[tca-rs]]."
                .into(),
        ),
        ..note("Knowledge base app")
    });
    create(NewNote {
        kind: Some("reference".into()),
        status: Some(Status::Done),
        tags: vec!["reference".into()],
        body: Some("Commits and remotes in five minutes, used by the sync engine design.".into()),
        ..note("Git primer")
    });
    create(NewNote {
        status: Some(Status::Blocked),
        tags: vec!["sync".into()],
        parent: Some("Knowledge base app".into()),
        ..note("Conflict resolution spike")
    });
    create(NewNote {
        kind: Some("project".into()),
        tags: vec!["architecture".into(), "sync".into()],
        folder: Some("projects".into()),
        parent: Some("Knowledge base app".into()),
        body: Some(SYNC_ENGINE.into()),
        ..note("Sync engine design")
    });
    me.link("Sync engine design", "Conflict resolution spike", Some("blocked by"))
        .expect("link");
    me.set_status("Sync engine design", Status::Active, None)
        .expect("set status");
    create(NewNote {
        tags: vec!["reading".into()],
        ..note("Read the Logseq DB post")
    });
    create(NewNote {
        status: Some(Status::Done),
        tags: vec!["ui".into()],
        ..note("GPUI notes")
    });
    let today = kb_core::clock::zoned_now().date();
    // The rest of the app's plan, linked the way the graph mockup shows it.
    for (title, kind, status, tags, parent, body) in [
        (
            "kb CLI",
            "project",
            Status::Active,
            &["architecture", "cli"][..],
            Some("Knowledge base app"),
            "Every command an agent needs, writing the same files as the [[Sync engine design]]. Changes land in the [[Event log]].",
        ),
        (
            "Inline comments",
            "project",
            Status::Active,
            &["ui"][..],
            Some("Knowledge base app"),
            "Comments pinned to a quote, kept beside the [[Event log]].",
        ),
        (
            "Graph view",
            "project",
            Status::Todo,
            &["ui", "architecture"][..],
            Some("Knowledge base app"),
            "Every link as a force layout, drawn with what's in [[GPUI notes]].",
        ),
        (
            "Mermaid renderer",
            "project",
            Status::Shelved,
            &["ui"][..],
            Some("Knowledge base app"),
            "Flowcharts in notes, like the one in the [[Sync engine design]].",
        ),
        (
            "tca-rs",
            "work",
            Status::Active,
            &["architecture"][..],
            None,
            "The store behind the app, with tests that drive it. See [[GPUI notes]] and [[kb CLI]].",
        ),
        (
            "Event log",
            "doc",
            Status::Todo,
            &["architecture"][..],
            None,
            "One line for every status, tag and link change, which the [[Sync engine design]] commits with the notes.",
        ),
        (
            "Weekly review, Dec 12",
            "review",
            Status::Done,
            &["review"][..],
            None,
            "Moved the [[Sync engine design]] to active once the spike was planned. The [[Git primer]] is done.",
        ),
    ] {
        create(NewNote {
            kind: Some(kind.into()),
            status: Some(status),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            parent: parent.map(Into::into),
            body: Some(body.into()),
            // Two due dates: one coming up, one already late.
            due: match title {
                "Inline comments" => today.checked_add(jiff::ToSpan::days(3)).ok(),
                "Graph view" => today.checked_sub(jiff::ToSpan::days(2)).ok(),
                _ => None,
            },
            ..note(title)
        });
    }
    let agent = Vault::open(
        root,
        Actor::Agent {
            name: "claude-code".into(),
            machine: "laptop".into(),
        },
    )
    .expect("open");
    agent
        .handoff(Handoff {
            title: "Conflict resolver".into(),
            summary: "The merge driver is written and tested on its own.".into(),
            next: Some("wire the merge driver into the commit loop.".into()),
            body: None,
            tags: vec!["sync".into()],
            parent: None,
            links: vec!["Sync engine design".into()],
            meta: Vec::new(),
            kind: None,
            status: None,
        })
        .expect("handoff");
    let body = agent
        .resolve("Sync engine design")
        .expect("find the note")
        .note
        .body()
        .to_string();
    agent
        .write_body("Sync engine design", &sync_engine_edited(&body))
        .expect("edit");

    // Comments: one answered, one waiting on a reply, one resolved.
    let idle = me
        .add_comment(
            "Sync engine design",
            "commits after a few seconds of idle time",
            "Should the idle time be configurable per vault? On the laptop I want it longer.",
        )
        .expect("comment");
    agent
        .reply(
            &idle.id,
            "Added `sync.idle_ms` to the vault config with 3000 as the default, and noted it in this section.",
            false,
        )
        .expect("reply");
    agent
        .add_comment(
            "Sync engine design",
            "Merge frontmatter lists field by field",
            "When both sides change the status in frontmatter, should the newer timestamp win, or should it count as a conflict?",
        )
        .expect("comment");
    let typo = agent
        .add_comment("Sync engine design", "Open questions", "Typo in this heading, fixed.")
        .expect("comment");
    me.resolve_thread(&typo.id, true, None).expect("resolve");

    // Files on the spike: the agent's fix, and the screenshot and trace.
    agent
        .write_body("Conflict resolution spike", CONFLICT_SPIKE)
        .expect("edit");
    agent
        .attach(
            "Conflict resolution spike",
            "frontmatter-merge.diff",
            MERGE_DIFF.as_bytes(),
            Place::None,
        )
        .expect("attach");
    me.attach(
        "Conflict resolution spike",
        "conflict-banner.png",
        CONFLICT_BANNER,
        Place::None,
    )
    .expect("attach");
    me.attach(
        "Conflict resolution spike",
        "sync-trace.log",
        &sync_trace(),
        Place::None,
    )
    .expect("attach");
    // And the pull request the fix went up in.
    agent
        .attach_link(
            "Conflict resolution spike",
            "https://github.com/uhvesta/knowledge-base/pull/142",
            None,
            Place::None,
        )
        .expect("attach link");
    let pulls = root.join(kb_core::attachments::code::PULLS_DIR);
    std::fs::create_dir_all(&pulls).expect("cache");
    std::fs::write(pulls.join("uhvesta-knowledge-base-142.diff"), PULL_142_DIFF).expect("cache");
}
