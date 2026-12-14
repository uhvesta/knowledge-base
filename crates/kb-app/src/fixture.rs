//! A small vault for tests and screenshots, with the notes the mockups show.

use std::path::Path;

use kb_core::{Actor, Handoff, NewNote, Status, Vault};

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
    let agent = Vault::open(
        root,
        Actor::Agent {
            name: "claude-code".into(),
            machine: "laptop".into(),
        },
    )
    .expect("open");
    agent
        .shelve(Handoff {
            title: "Conflict resolver".into(),
            summary: "The merge driver is written and tested on its own.".into(),
            next: Some("wire the merge driver into the commit loop.".into()),
            body: None,
            tags: vec!["sync".into()],
            parent: None,
            links: vec!["Sync engine design".into()],
            meta: Vec::new(),
            kind: None,
        })
        .expect("shelve");
    let body = agent
        .resolve("Sync engine design")
        .expect("find the note")
        .note
        .body()
        .to_string();
    agent
        .write_body("Sync engine design", &sync_engine_edited(&body))
        .expect("edit");
}
