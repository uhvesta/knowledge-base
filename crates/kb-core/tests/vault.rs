use kb_core::{Actor, EdgeSource, Error, EventKind, Filter, Handoff, NewNote, Status, ThreadState, Vault};

fn cli() -> Actor {
    Actor::Cli { machine: "test".into() }
}

fn agent() -> Actor {
    Actor::Agent {
        name: "claude-code".into(),
        machine: "test".into(),
    }
}

fn vault() -> (tempfile::TempDir, Vault) {
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::init(dir.path(), cli()).unwrap();
    (dir, vault)
}

fn new(vault: &Vault, title: &str) -> String {
    vault
        .create(NewNote {
            title: title.into(),
            ..NewNote::default()
        })
        .unwrap()
        .note
        .summary
        .id
}

#[test]
fn a_new_note_is_a_file_with_an_id_and_a_commit() {
    let (dir, vault) = vault();
    let change = vault
        .create(NewNote {
            title: "Sync engine design".into(),
            kind: Some("project".into()),
            tags: vec!["sync".into()],
            body: Some("How sync works.".into()),
            ..NewNote::default()
        })
        .unwrap();
    assert_eq!(change.note.summary.path, "sync-engine-design.md");
    assert_eq!(change.note.summary.status, Status::Todo);
    assert!(change.commit.is_some());
    let text = std::fs::read_to_string(dir.path().join("sync-engine-design.md")).unwrap();
    assert!(text.contains("type: project") && text.contains("How sync works."));
    let log = vault.log(None, 10).unwrap();
    assert_eq!(log[0].summary, "new: Sync engine design");
    assert_eq!(log[0].actor.as_deref(), Some("cli:test"));
}

#[test]
fn two_notes_with_the_same_title_get_different_files() {
    let (_dir, vault) = vault();
    new(&vault, "Ideas");
    let second = vault
        .create(NewNote {
            title: "Ideas".into(),
            ..NewNote::default()
        })
        .unwrap();
    assert_eq!(second.note.summary.path, "ideas-2.md");
}

#[test]
fn opening_a_folder_that_is_not_a_vault_says_so() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(Vault::open(dir.path(), cli()), Err(Error::NotAVault { .. })));
    assert!(matches!(
        Vault::discover(dir.path(), cli()),
        Err(Error::NotAVault { .. })
    ));
}

#[test]
fn a_vault_is_found_from_a_folder_inside_it() {
    let (dir, _vault) = vault();
    std::fs::create_dir_all(dir.path().join("work/deep")).unwrap();
    let found = Vault::discover(&dir.path().join("work/deep"), cli()).unwrap();
    assert_eq!(found.root(), dir.path().canonicalize().unwrap());
}

#[test]
fn notes_are_found_by_id_path_title_or_a_unique_part_of_the_title() {
    let (_dir, vault) = vault();
    let id = new(&vault, "Sync engine design");
    new(&vault, "Git primer");
    for query in [id.as_str(), "sync-engine-design.md", "sync engine design", "engine"] {
        assert_eq!(vault.resolve(query).unwrap().summary.id, id, "{query}");
    }
    assert!(matches!(vault.resolve("nothing like it"), Err(Error::NotFound { .. })));
    match vault.resolve("i") {
        Err(Error::Ambiguous { candidates, .. }) => assert_eq!(candidates.len(), 2),
        other => panic!("expected ambiguous, got {other:?}"),
    }
}

#[test]
fn status_changes_are_committed_and_logged_as_events() {
    let (_dir, vault) = vault();
    let id = new(&vault, "Sync");
    vault.set_status("Sync", Status::Active, Some("started")).unwrap();
    let unchanged = vault.set_status("Sync", Status::Active, None).unwrap();
    assert!(unchanged.commit.is_none());
    let active = vault
        .list(&Filter {
            status: Some(Status::Active),
            ..Filter::default()
        })
        .unwrap();
    assert_eq!(active.len(), 1);
    let events = vault.events(Some(&id)).unwrap();
    assert!(matches!(
        events.last().unwrap().kind,
        EventKind::StatusChanged {
            to: Status::Active,
            from: Some(Status::Todo),
            ..
        }
    ));
}

#[test]
fn links_are_free_edges_with_labels_and_show_as_backlinks() {
    let (_dir, vault) = vault();
    let a = new(&vault, "A");
    let b = new(&vault, "B");
    vault.link("A", "B", Some("blocked by")).unwrap();
    vault.link("A", "B", None).unwrap();
    let graph = vault.graph().unwrap();
    let out: Vec<_> = graph.outgoing(&a).collect();
    assert_eq!(out.len(), 2);
    assert!(out.iter().all(|e| e.to == b && e.source == EdgeSource::Body));
    assert_eq!(graph.backlinks(&b).count(), 2);
    // Both are in the note's own text, as Obsidian keeps links.
    let body = vault.read("a.md").unwrap().note.body().to_string();
    assert!(body.ends_with("## Links\n\n- blocked by:: [[B]]\n- [[B]]\n"), "{body}");
    assert!(vault.read("a.md").unwrap().note.frontmatter().get("links").is_none());
    vault.unlink("A", "B", Some("blocked by")).unwrap();
    assert_eq!(vault.graph().unwrap().outgoing(&a).count(), 1);
}

#[test]
fn old_frontmatter_links_still_count_and_move_into_the_text() {
    let (_dir, vault) = vault();
    let a = new(&vault, "A");
    new(&vault, "B");
    let text = std::fs::read_to_string(vault.root().join("a.md")).unwrap();
    let text = text.replacen("status: todo\n", "status: todo\nlinks:\n- '[[B]]'\n", 1);
    std::fs::write(vault.root().join("a.md"), text).unwrap();
    let graph = vault.graph().unwrap();
    assert_eq!(graph.outgoing(&a).next().unwrap().source, EdgeSource::Frontmatter);
    let (moved, commit) = vault.move_links_to_body().unwrap();
    assert_eq!(moved, 1);
    assert!(commit.is_some());
    let edge = vault.graph().unwrap().outgoing(&a).next().cloned().unwrap();
    assert_eq!(edge.source, EdgeSource::Body);
    assert_eq!(vault.move_links_to_body().unwrap().0, 0);
}

#[test]
fn an_archived_note_leaves_the_tree_and_lists_and_cant_be_changed() {
    let (_dir, vault) = vault();
    let parent = new(&vault, "Parent");
    new(&vault, "Child");
    vault.move_to("Child", Some("Parent")).unwrap();
    vault.set_status("Parent", Status::Active, None).unwrap();
    // A note under it has to be archived first.
    let Err(Error::Invalid(message)) = vault.archive("Parent") else {
        panic!("a parent archives only after its children");
    };
    assert!(message.contains("Child"), "{message}");
    let Err(Error::Invalid(_)) = vault.set_status("Parent", Status::Archived, None) else {
        panic!("setting the status is archiving too");
    };
    vault.archive("Child").unwrap();
    vault.archive("Parent").unwrap();
    // Both leave the tree and the lists.
    assert!(vault.graph().unwrap().tree().is_empty());
    let all = vault.list(&Filter::default()).unwrap();
    assert!(all.is_empty());
    let archived = vault
        .list(&Filter {
            status: Some(Status::Archived),
            ..Filter::default()
        })
        .unwrap();
    assert!(archived.iter().any(|n| n.id == parent));
    for refused in [
        vault.add_tags("Parent", &["x".into()]).map(|_| ()),
        vault.append("Parent", "Notes", "more").map(|_| ()),
        vault.write_body("Parent", "new").map(|_| ()),
        vault.add_todo("Parent", "something").map(|_| ()),
        vault.move_to("Child", Some("Parent")).map(|_| ()),
        vault.link("Parent", "Child", None).map(|_| ()),
    ] {
        assert!(matches!(refused, Err(Error::Refused(_))), "{refused:?}");
    }
    // Unarchiving puts back the status it had.
    vault.unarchive("Parent").unwrap();
    assert_eq!(vault.read("parent.md").unwrap().summary.status, Status::Active);
    vault.add_tags("Parent", &["x".into()]).unwrap();
}

#[test]
fn a_note_keeps_an_optional_todo_list() {
    let (_dir, vault) = vault();
    new(&vault, "Plan");
    vault.add_todo("Plan", "Write it").unwrap();
    vault.add_todo("Plan", "Ship it").unwrap();
    vault.set_todo("Plan", 0, true).unwrap();
    let todos = vault.read("plan.md").unwrap().note.todos();
    assert_eq!((todos[0].done, todos[1].done), (true, false));
    assert!(matches!(vault.set_todo("Plan", 5, true), Err(Error::Invalid(_))));
    vault.remove_todo("Plan", 1).unwrap();
    assert_eq!(vault.read("plan.md").unwrap().note.todos().len(), 1);
    let row = kb_core::screens::library(&vault).unwrap().notes.remove(0);
    assert_eq!(row.todo, Some(kb_core::screens::TodoCount { done: 1, total: 1 }));
}

#[test]
fn compacted_text_nests_inside_compacting_everything_and_comes_back() {
    use kb_core::compact::Selection;
    let (dir, vault) = vault();
    vault
        .create(NewNote {
            title: "Run".into(),
            body: Some("## Results\n\nrows\n\n## Next\n\nmore".into()),
            ..NewNote::default()
        })
        .unwrap();
    let results = Selection::Text {
        text: "## Results\n\nrows".into(),
        occurrence: None,
    };
    let change = vault
        .compact_selection("Run", &results, Some("Two rows."), None)
        .unwrap();
    assert!(change.commit.is_some());
    let stored = vault.read("run.md").unwrap();
    let body = stored.note.body().to_string();
    // The text is gone from the note, and a pill where it was points to it.
    assert!(!body.contains("rows\n"), "{body}");
    let pills = kb_core::compact::pills(&body);
    assert_eq!(pills.len(), 1);
    assert_eq!(pills[0].label, "Two rows.");
    assert!(body.contains("|Two rows.}}\n\n## Next"), "{body}");
    let file = dir
        .path()
        .join(kb_core::compact::path(&stored.summary.id, &pills[0].id));
    assert_eq!(std::fs::read_to_string(&file).unwrap().trim_end(), "## Results\n\nrows");
    // Reading it is asked for, one level at a time.
    let (_, text) = vault.expand("Run", &pills[0].id).unwrap();
    assert_eq!(text.trim_end(), "## Results\n\nrows");
    assert_eq!(vault.expand("Run", "two rows").unwrap().1, text);
    // Compacting the rest takes the first pill along inside the second.
    vault.compact("Run", None).unwrap();
    let body = vault.read("run.md").unwrap().note.body().to_string();
    let outer = kb_core::compact::pills(&body);
    assert_eq!(outer.len(), 1);
    assert_eq!(outer[0].label, "Compacted");
    let (_, text) = vault.expand("Run", &outer[0].id).unwrap();
    assert!(
        text.contains("## Next\n\nmore") && text.contains(&pills[0].id),
        "{text}"
    );
    // The inner pill opens from inside the outer one, and back in place.
    vault.uncompact("Run", &pills[0].id).unwrap();
    assert!(!file.exists());
    let (_, text) = vault.expand("Run", &outer[0].id).unwrap();
    assert!(text.contains("## Results\n\nrows"), "{text}");
    vault.uncompact("Run", "compacted").unwrap();
    let body = vault.read("run.md").unwrap().note.body().to_string();
    assert!(kb_core::compact::pills(&body).is_empty());
    assert!(body.contains("## Results\n\nrows\n\n## Next\n\nmore"), "{body}");
    let Err(Error::Invalid(message)) = vault.uncompact("Run", "x") else {
        panic!("nothing is compacted");
    };
    assert!(message.contains("nothing compacted"), "{message}");
    // Each step is in the note's history.
    let log = vault.log(Some(&vault.read("run.md").unwrap()), 10).unwrap();
    assert_eq!(log.iter().filter(|c| c.summary.starts_with("uncompact")).count(), 2);
    // Undoing the last one brings its pill and its kept-aside text back.
    vault.undo().unwrap();
    let stored = vault.read("run.md").unwrap();
    assert_eq!(kb_core::compact::pills(stored.note.body()).len(), 1);
    assert!(
        dir.path()
            .join(kb_core::compact::path(&stored.summary.id, &outer[0].id))
            .exists()
    );
}

#[test]
fn highlighted_text_compacts_where_it_is_and_comes_back_exactly() {
    use kb_core::compact::{Selection, pills};
    use kb_core::ops::{Op, apply};
    let (dir, vault) = vault();
    vault
        .create(NewNote {
            title: "Cache".into(),
            body: Some("We tried three ways to cache it, and one stuck.\n\n- a\n- b\n- c\n".into()),
            ..NewNote::default()
        })
        .unwrap();
    let before = vault.read("cache.md").unwrap().note.body().to_string();
    let words = Selection::Text {
        text: "three ways to cache it".into(),
        occurrence: None,
    };
    vault.compact_selection("Cache", &words, None, None).unwrap();
    let stored = vault.read("cache.md").unwrap();
    let body = stored.note.body().to_string();
    let found = pills(&body);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].label, "three ways to cache it");
    assert!(body.contains("We tried {{compacted:"), "{body}");
    assert!(body.contains("}}, and one stuck."), "{body}");
    let file = dir
        .path()
        .join(kb_core::compact::path(&stored.summary.id, &found[0].id));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "three ways to cache it\n");
    // Lines, through the op the app and the web send, with the pill inside
    // going along.
    let lines = before.lines().position(|l| l == "- a").unwrap() + 1;
    apply(
        &vault,
        serde_json::from_value(serde_json::json!({
            "op": "compact", "note": "Cache", "lines": [1, lines + 1], "summary": "Caching"
        }))
        .unwrap(),
    )
    .unwrap();
    let body = vault.read("cache.md").unwrap().note.body().to_string();
    let outer = pills(&body);
    assert_eq!(outer.len(), 1);
    assert_eq!(body, format!("{{{{compacted:{}|Caching}}}}\n- c\n", outer[0].id));
    vault.uncompact("Cache", "caching").unwrap();
    vault.uncompact("Cache", &found[0].id).unwrap();
    assert_eq!(vault.read("cache.md").unwrap().note.body(), before);
    // Refusals say why.
    let Err(Error::Invalid(message)) = vault.compact_selection(
        "Cache",
        &Selection::Text {
            text: "- ".into(),
            occurrence: None,
        },
        None,
        None,
    ) else {
        panic!("text that's there three times needs an occurrence");
    };
    assert!(message.contains("3 times"), "{message}");
    // Unsaved edits go in with the pill.
    let edited = format!("{before}New line here.\n");
    let start = edited.find("New").unwrap();
    let op = Op::Compact {
        note: "Cache".into(),
        summary: None,
        text: None,
        occurrence: None,
        lines: None,
        span: Some((start, start + 8)),
        body: Some(edited.clone()),
    };
    apply(&vault, op).unwrap();
    let body = vault.read("cache.md").unwrap().note.body().to_string();
    assert!(body.ends_with("|New line}} here.\n"), "{body}");
    let old: Op = serde_json::from_str(r#"{"op":"compact","note":"Cache","heading":"x"}"#).unwrap();
    assert!(matches!(
        old,
        Op::Compact {
            text: None,
            span: None,
            ..
        }
    ));
}

#[test]
fn a_link_written_in_the_body_is_an_edge_too() {
    let (_dir, vault) = vault();
    let target = new(&vault, "Git primer");
    let change = vault
        .create(NewNote {
            title: "Sync".into(),
            body: Some("See [[Git primer]] and [[Missing]].".into()),
            ..NewNote::default()
        })
        .unwrap();
    let graph = vault.graph().unwrap();
    let edge = graph.outgoing(&change.note.summary.id).next().unwrap();
    assert_eq!((edge.to.as_str(), edge.source), (target.as_str(), EdgeSource::Body));
    assert_eq!(graph.broken.len(), 1);
}

#[test]
fn a_note_cannot_link_to_itself() {
    let (_dir, vault) = vault();
    new(&vault, "A");
    assert!(matches!(vault.link("A", "A", None), Err(Error::Invalid(_))));
}

#[test]
fn parents_build_a_tree_separate_from_folders() {
    let (_dir, vault) = vault();
    new(&vault, "Project");
    let child = vault
        .create(NewNote {
            title: "Task".into(),
            folder: Some("work".into()),
            parent: Some("Project".into()),
            ..NewNote::default()
        })
        .unwrap();
    new(&vault, "Loose");
    let tree = vault.graph().unwrap().tree();
    let titles: Vec<_> = tree.iter().map(|n| n.note.title.as_str()).collect();
    assert_eq!(titles, ["Loose", "Project"]);
    assert_eq!(tree[1].children[0].note.title, "Task");
    assert_eq!(child.note.summary.path, "work/task.md");

    vault.move_to("Task", None).unwrap();
    let tree = vault.graph().unwrap().tree();
    assert_eq!(tree.len(), 3);
    assert!(std::path::Path::new(&vault.root().join("work/task.md")).exists());
}

#[test]
fn a_parent_that_would_make_a_loop_is_refused() {
    let (_dir, vault) = vault();
    new(&vault, "Top");
    new(&vault, "Middle");
    new(&vault, "Bottom");
    vault.move_to("Middle", Some("Top")).unwrap();
    vault.move_to("Bottom", Some("Middle")).unwrap();
    assert!(matches!(vault.move_to("Top", Some("Bottom")), Err(Error::Invalid(_))));
    assert!(matches!(vault.move_to("Top", Some("Top")), Err(Error::Invalid(_))));
}

#[test]
fn metadata_is_set_typed_and_removed_but_managed_fields_are_refused() {
    let (_dir, vault) = vault();
    new(&vault, "Work");
    let change = vault
        .set_meta("Work", &[("repo".into(), "kb".into()), ("pr".into(), "142".into())])
        .unwrap();
    let meta = change.note.note.meta();
    assert_eq!(meta.get("pr").and_then(|v| v.as_u64()), Some(142));
    vault.set_meta("Work", &[("repo".into(), String::new())]).unwrap();
    assert!(vault.resolve("Work").unwrap().note.meta().get("repo").is_none());
    assert!(matches!(
        vault.set_meta("Work", &[("status".into(), "done".into())]),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn history_shows_each_version_and_restore_brings_one_back() {
    let (_dir, vault) = vault();
    new(&vault, "Doc");
    vault.append("Doc", "Notes", "first").unwrap();
    let first = vault.log(None, 1).unwrap().remove(0);
    vault.append("Doc", "Notes", "second").unwrap();
    let note = vault.resolve("Doc").unwrap();
    assert_eq!(vault.log(Some(&note), 10).unwrap().len(), 3);
    vault.restore("Doc", &first.short_id).unwrap();
    let body = vault.resolve("Doc").unwrap().note.body().to_string();
    assert!(body.contains("first") && !body.contains("second"));
}

#[test]
fn a_dry_run_shows_the_diff_and_writes_nothing() {
    let (_dir, mut vault) = vault();
    new(&vault, "Doc");
    vault.set_dry_run(true);
    let change = vault.set_status("Doc", Status::Done, None).unwrap();
    assert!(change.diff.unwrap().contains("+status: done"));
    assert!(change.commit.is_none());
    vault.set_dry_run(false);
    assert_eq!(vault.resolve("Doc").unwrap().summary.status, Status::Todo);
}

#[test]
fn agents_cannot_delete_or_write_in_denied_folders() {
    let (dir, vault) = vault();
    vault
        .create(NewNote {
            title: "Diary".into(),
            folder: Some("personal".into()),
            ..NewNote::default()
        })
        .unwrap();
    new(&vault, "Shared");
    std::fs::write(dir.path().join(".kb/agents.yaml"), "deny_paths: [personal/]\n").unwrap();
    let as_agent = Vault::open(dir.path(), agent()).unwrap();
    assert!(matches!(as_agent.delete("Shared"), Err(Error::Refused(_))));
    assert!(matches!(
        as_agent.set_status("Diary", Status::Done, None),
        Err(Error::Refused(_))
    ));
    as_agent.set_status("Shared", Status::Done, None).unwrap();
    assert_eq!(
        as_agent.log(None, 1).unwrap()[0].actor.as_deref(),
        Some("agent:claude-code via cli:test")
    );
}

#[test]
fn a_person_can_delete_and_the_note_stays_in_history() {
    let (dir, vault) = vault();
    new(&vault, "Old");
    vault.delete("Old").unwrap();
    assert!(!dir.path().join("old.md").exists());
    assert_eq!(vault.log(None, 1).unwrap()[0].summary, "delete: Old");
}

#[test]
fn renaming_a_file_keeps_links_by_title_working() {
    let (dir, vault) = vault();
    let target = new(&vault, "Target");
    new(&vault, "Source");
    vault.link("Source", "Target", None).unwrap();
    vault.rename("Target", "archive/target-renamed").unwrap();
    assert!(dir.path().join("archive/target-renamed.md").exists());
    let graph = vault.graph().unwrap();
    assert_eq!(graph.backlinks(&target).count(), 1);
}

#[test]
fn a_handoff_creates_a_work_note_and_resume_reads_it_back() {
    let (_dir, vault) = vault();
    new(&vault, "Sync engine design");
    new(&vault, "Git primer");
    let handed = vault
        .handoff(Handoff {
            title: "Sync conflict resolution".into(),
            summary: "Body merge works; frontmatter merge drops lists.".into(),
            next: Some("Write a failing test for tag merging".into()),
            tags: vec!["sync".into(), "bug".into()],
            parent: Some("Sync engine design".into()),
            links: vec!["Git primer".into()],
            meta: vec![("branch".into(), "fix/merge".into())],
            ..Handoff::default()
        })
        .unwrap();
    assert_eq!(handed.note.summary.path, "work/sync-conflict-resolution.md");
    // Someone picks handed-off work up, so it waits in to do.
    assert_eq!(handed.note.summary.status, Status::Todo);
    assert_eq!(
        vault.log(None, 1).unwrap()[0].summary,
        "handoff: Sync conflict resolution"
    );

    let pack = vault.resume("Sync conflict resolution").unwrap();
    assert!(pack.handoff.unwrap().contains("Write a failing test"));
    assert_eq!(pack.parent.unwrap().title, "Sync engine design");
    assert_eq!(pack.links[0].note.title, "Git primer");
    assert_eq!(pack.note.status, Status::Active);

    // A second handoff goes under the first, and resume returns the newest.
    // Active work goes back to to do; a status given wins.
    let handed = vault
        .handoff(Handoff {
            title: "Sync conflict resolution".into(),
            summary: "Fixed tags.".into(),
            ..Handoff::default()
        })
        .unwrap();
    assert_eq!(handed.note.summary.status, Status::Todo);
    let handed = vault
        .handoff(Handoff {
            title: "Sync conflict resolution".into(),
            summary: "Waiting on the YAML crate's release.".into(),
            status: Some(Status::Blocked),
            ..Handoff::default()
        })
        .unwrap();
    assert_eq!(handed.note.summary.status, Status::Blocked);
    let pack = vault.resume("Sync conflict resolution").unwrap();
    assert!(pack.handoff.unwrap().contains("YAML crate"));
    assert!(pack.body.contains("Body merge works"));
}

#[test]
fn comments_are_threads_on_quoted_text() {
    let (_dir, vault) = vault();
    vault
        .create(NewNote {
            title: "Design".into(),
            body: Some("Sync runs every five minutes.".into()),
            ..NewNote::default()
        })
        .unwrap();
    assert!(matches!(
        vault.add_comment("Design", "not in the note", "x"),
        Err(Error::Invalid(_))
    ));
    let thread = vault.add_comment("Design", "every five minutes", "Too often?").unwrap();
    assert_eq!(thread.state, ThreadState::Open);
    let thread = vault.reply(&thread.id[..10], "Changed to hourly.", true).unwrap();
    assert_eq!(thread.state, ThreadState::Resolved);
    assert_eq!(thread.comments.len(), 2);
    vault.resolve_thread(&thread.id, false, None).unwrap();

    // When the quoted text goes away, the open thread is outdated, not lost.
    let text = vault
        .resolve("Design")
        .unwrap()
        .note
        .to_markdown()
        .replace("every five minutes", "hourly");
    vault.write("Design", &text).unwrap();
    let threads = vault.comments("Design").unwrap();
    assert_eq!(threads[0].state, ThreadState::Outdated);
}

#[test]
fn undo_reverts_the_actors_last_change() {
    let (dir, _vault) = vault();
    let person = Vault::open(dir.path(), cli()).unwrap();
    new(&person, "Doc");
    let as_agent = Vault::open(dir.path(), agent()).unwrap();
    as_agent.set_status("Doc", Status::Done, None).unwrap();
    as_agent.undo().unwrap();
    assert_eq!(person.resolve("Doc").unwrap().summary.status, Status::Todo);
    assert!(person.log(None, 1).unwrap()[0].summary.starts_with("undo: status: Doc"));
}

#[test]
fn undo_steps_back_through_changes_and_redo_puts_them_back() {
    let (dir, _vault) = vault();
    let person = Vault::open(dir.path(), cli()).unwrap();
    new(&person, "Doc");
    person.set_status("Doc", Status::Active, None).unwrap();
    person.add_tags("Doc", &["one".to_string()]).unwrap();
    let status = |v: &Vault| v.resolve("Doc").unwrap().summary.status;
    let tags = |v: &Vault| v.resolve("Doc").unwrap().summary.tags;

    // Each undo takes out the change before the last one undone.
    let untag = person.undo().unwrap();
    assert!(untag.summary.starts_with("undo: tag: Doc"), "{}", untag.summary);
    assert!(tags(&person).is_empty());
    let unstatus = person.undo().unwrap();
    assert!(
        unstatus.summary.starts_with("undo: status: Doc"),
        "{}",
        unstatus.summary
    );
    assert_eq!(status(&person), Status::Todo);

    // Redo puts them back, newest undo first.
    let restatus = person.redo(&unstatus.id).unwrap();
    assert!(
        restatus.summary.starts_with("redo: status: Doc"),
        "{}",
        restatus.summary
    );
    assert_eq!(status(&person), Status::Active);
    person.redo(&untag.id).unwrap();
    assert_eq!(tags(&person), vec!["one".to_string()]);
    // An undo redone once can't be redone again, and only undos redo.
    assert!(person.redo(&untag.id).is_err());
    assert!(person.redo(&restatus.id).is_err());

    // A redo is a change like any other: undo takes it out again.
    let again = person.undo().unwrap();
    assert!(again.summary.starts_with("undo: tag: Doc"), "{}", again.summary);
    assert!(tags(&person).is_empty());
    assert_eq!(status(&person), Status::Active);
}

#[test]
fn revert_undoes_one_commit_and_keeps_later_ones() {
    let (dir, _vault) = vault();
    // Windows runners set this globally; an undo must still write the
    // note's own bytes, not CRLF.
    let config = dir.path().join(".git/config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("[core]\n\tautocrlf = true\n");
    std::fs::write(&config, text).unwrap();

    let person = Vault::open(dir.path(), cli()).unwrap();
    new(&person, "Doc");
    let as_agent = Vault::open(dir.path(), agent()).unwrap();
    person
        .write_body("Doc", "First paragraph.\n\nSecond paragraph.\n\nThird paragraph.\n")
        .unwrap();
    as_agent
        .write_body(
            "Doc",
            "First paragraph, edited.\n\nSecond paragraph.\n\nThird paragraph.\n",
        )
        .unwrap();
    let edited = person.log(None, 1).unwrap().remove(0);
    person
        .write_body(
            "Doc",
            "First paragraph, edited.\n\nSecond paragraph.\n\nThird paragraph, later.\n",
        )
        .unwrap();

    let undo = person.revert(&edited.short_id).unwrap();

    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "md") {
            let bytes = std::fs::read(&path).unwrap();
            assert!(!bytes.contains(&b'\r'), "{} has CRLF", path.display());
        }
    }
    let body = person.resolve("Doc").unwrap().note.body().to_string();
    assert_eq!(
        body,
        "First paragraph.\n\nSecond paragraph.\n\nThird paragraph, later.\n"
    );
    assert_eq!(undo.summary, format!("undo: {}", edited.summary));
    // The event log keeps every line, the undone change's included.
    let events = person.events(None).unwrap();
    assert!(events.len() >= 4, "{}", events.len());
}

#[test]
fn an_edit_under_one_heading_names_it() {
    let (dir, _vault) = vault();
    let person = Vault::open(dir.path(), cli()).unwrap();
    new(&person, "Doc");
    let body = "## Plan\n\nShip it.\n\n## Risks\n\nNone yet.\n";
    person.write_body("Doc", body).unwrap();
    person
        .write_body("Doc", &body.replace("None yet.", "Sync may lag."))
        .unwrap();
    assert_eq!(person.log(None, 1).unwrap()[0].summary, "edit: Doc (Risks)");
    person
        .write_body("Doc", "## Plan\n\nShip it soon.\n\n## Risks\n\nSome.\n")
        .unwrap();
    assert_eq!(person.log(None, 1).unwrap()[0].summary, "edit: Doc");
}

#[test]
fn revert_refuses_a_change_later_edits_overlap() {
    let (dir, _vault) = vault();
    let person = Vault::open(dir.path(), cli()).unwrap();
    new(&person, "Doc");
    person.set_status("Doc", Status::Active, None).unwrap();
    let first = person.log(None, 1).unwrap().remove(0);
    person.set_status("Doc", Status::Done, None).unwrap();

    let err = person.revert(&first.id).unwrap_err();

    assert!(err.to_string().contains("can't be undone cleanly"), "{err}");
    assert_eq!(person.resolve("Doc").unwrap().summary.status, Status::Done);
}

#[test]
fn search_ranks_title_matches_first() {
    let (_dir, vault) = vault();
    vault
        .create(NewNote {
            title: "Notes".into(),
            body: Some("mentions sync once".into()),
            ..NewNote::default()
        })
        .unwrap();
    new(&vault, "Sync engine");
    let hits = vault.search("sync").unwrap();
    assert_eq!(hits[0].note.title, "Sync engine");
    assert_eq!(hits.len(), 2);
    assert!(vault.search("sync zebra").unwrap().is_empty());
}

#[test]
fn edits_made_outside_kb_are_read_and_can_be_committed() {
    let (dir, vault) = vault();
    std::fs::write(
        dir.path().join("hand.md"),
        "---\ntitle: By hand\nstatus: active\n---\nBody\n",
    )
    .unwrap();
    let note = vault.resolve("By hand").unwrap();
    assert_eq!(note.summary.status, Status::Active);
    assert!(vault.commit_outside_changes("sync: outside edits").unwrap().is_some());
}

#[test]
fn writing_a_body_keeps_the_frontmatter() {
    let (_dir, vault) = vault();
    vault
        .create(NewNote {
            title: "Plan".into(),
            status: Some(Status::Active),
            tags: vec!["sync".into()],
            body: Some("- [ ] first".into()),
            ..NewNote::default()
        })
        .unwrap();
    let body = vault.resolve("Plan").unwrap().note.body().replace("- [ ]", "- [x]");
    let change = vault.write_body("Plan", &body).unwrap();
    assert!(change.commit.is_some());
    let stored = vault.resolve("Plan").unwrap();
    assert!(stored.note.body().contains("- [x] first"));
    assert_eq!(stored.summary.status, Status::Active);
    assert_eq!(stored.summary.tags, vec!["sync".to_string()]);
    assert!(
        vault.write_body("Plan", &body).unwrap().commit.is_none(),
        "the same body makes no commit"
    );
}

#[test]
fn two_handles_on_one_vault_keep_each_others_commits() {
    let (dir, first) = vault();
    let second = Vault::open(dir.path(), agent()).unwrap();
    new(&first, "One");
    new(&second, "Two");
    // The first handle's copy of the index predates the second's commit.
    new(&first, "Three");

    let status = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&status.stdout), "");
    let titles: Vec<String> = first
        .list(&Default::default())
        .unwrap()
        .into_iter()
        .map(|n| n.title)
        .collect();
    for title in ["One", "Two", "Three"] {
        assert!(titles.contains(&title.to_string()), "{titles:?}");
    }
}

#[test]
fn a_file_attaches_to_a_note_with_a_commit_and_comes_off_again() {
    let (dir, vault) = vault();
    let id = new(&vault, "Sync engine design");
    let diff = b"--- a/merge.rs\n+++ b/merge.rs\n@@ -1 +1,2 @@\n-old\n+new\n+more\n";
    let change = vault.attach(&id, "merge.diff", diff, kb_core::Place::Embed).unwrap();
    assert!(change.commit.is_some());
    assert!(change.note.note.body().contains("![[merge.diff]]"));
    let path = dir.path().join(format!(".kb/attachments/{id}/merge.diff"));
    assert_eq!(std::fs::read(&path).unwrap(), diff);

    vault
        .attach(&id, "trace.log", b"line one\n", kb_core::Place::None)
        .unwrap();
    let files = vault.attachments(&id).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].name, "merge.diff");
    assert_eq!(files[0].placement, kb_core::Placement::Embedded);
    assert_eq!((files[0].added, files[0].removed), (Some(2), Some(1)));
    assert_eq!(files[1].placement, kb_core::Placement::Listed);
    assert_eq!(vault.read_attachment(&id, "trace.log").unwrap(), b"line one\n");

    // Both show in the note's history, and neither is a broken link.
    let stored = vault.resolve(&id).unwrap();
    let log = vault.log(Some(&stored), 10).unwrap();
    assert!(log[0].summary.starts_with("attach: Sync engine design trace.log"));
    assert!(log[1].summary.starts_with("attach: Sync engine design merge.diff"));
    assert!(vault.view(&id).unwrap().broken_links.is_empty());

    let change = vault.detach(&id, "merge.diff").unwrap();
    assert!(!change.note.note.body().contains("merge.diff"));
    assert!(!path.exists());
    assert_eq!(vault.attachments(&id).unwrap().len(), 1);
    assert!(matches!(vault.detach(&id, "merge.diff"), Err(Error::NotFound { .. })));
    assert!(vault.attach(&id, "../x", b"", kb_core::Place::None).is_err());
}

#[test]
fn a_web_link_attaches_as_a_file_named_for_what_it_points_at() {
    let (dir, vault) = vault();
    let id = new(&vault, "Sync engine design");
    let pr = "https://github.com/uhvesta/knowledge-base/pull/142";
    let (change, name) = vault.attach_link(&id, pr, None, kb_core::Place::None).unwrap();
    assert!(change.commit.is_some());
    assert_eq!(name, "uhvesta-knowledge-base-pr-142.url");
    assert!(!change.note.note.body().contains(&name), "listed, not mentioned");
    let stored = dir.path().join(format!(".kb/attachments/{id}/{name}"));
    assert!(std::fs::read_to_string(&stored).unwrap().contains(&format!("URL={pr}")));

    let files = vault.attachments(&id).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].kind, kb_core::AttachmentKind::Link);
    assert_eq!(files[0].url.as_deref(), Some(pr));
    assert_eq!(files[0].label(), "uhvesta/knowledge-base #142");
    assert_eq!(files[0].badge(), "PR");

    // The same address again changes nothing; another one with the same
    // name gets a number.
    let (again, same) = vault.attach_link(&id, pr, None, kb_core::Place::None).unwrap();
    assert!(again.commit.is_none());
    assert_eq!(same, name);
    let other = "https://github.com/uhvesta/knowledge-base/pull/142/files";
    let (_, second) = vault.attach_link(&id, other, None, kb_core::Place::None).unwrap();
    assert_eq!(second, "uhvesta-knowledge-base-pr-142-2.url");
    // Asked for, a link goes in the note as a chip.
    let (linked, page) = vault
        .attach_link(&id, "https://docs.rs/git2/", Some("git2 docs"), kb_core::Place::Link)
        .unwrap();
    assert_eq!(page, "git2 docs.url");
    assert!(linked.note.note.body().contains("[[git2 docs.url]]"));
    assert!(vault.attach_link(&id, "ftp://x", None, kb_core::Place::None).is_err());
    assert!(
        vault
            .attach_link(&id, "not a link", None, kb_core::Place::None)
            .is_err()
    );
}

#[test]
fn removing_attachments_is_one_change_that_undo_and_restore_bring_back() {
    let (dir, vault) = vault();
    let id = new(&vault, "Sync engine design");
    vault
        .attach(&id, "merge.diff", b"+new\n", kb_core::Place::Embed)
        .unwrap();
    vault.attach(&id, "trace.log", b"one\n", kb_core::Place::None).unwrap();
    let pr = "https://github.com/uhvesta/knowledge-base/pull/7";
    vault.attach_link(&id, pr, None, kb_core::Place::None).unwrap();
    let folder = dir.path().join(format!(".kb/attachments/{id}"));
    let before = vault.resolve(&id).unwrap();
    let all_there = vault.log(Some(&before), 1).unwrap().remove(0).id;

    // A link goes by its address as well as its name, and the lot is one
    // commit with an event for each.
    let (change, removed) = vault.detach_all(&id, &["merge.diff".into(), pr.into()]).unwrap();
    assert_eq!(removed, ["merge.diff", "uhvesta-knowledge-base-pr-7.url"]);
    assert!(!change.note.note.body().contains("merge.diff"));
    assert!(!folder.join("merge.diff").exists());
    assert!(!folder.join("uhvesta-knowledge-base-pr-7.url").exists());
    assert_eq!(vault.attachments(&id).unwrap().len(), 1);
    let stored = vault.resolve(&id).unwrap();
    let log = vault.log(Some(&stored), 1).unwrap();
    assert_eq!(
        log[0].summary,
        "detach: Sync engine design merge.diff, uhvesta/knowledge-base #7"
    );
    let detached = vault
        .events(Some(&id))
        .unwrap()
        .into_iter()
        .filter(|e| matches!(e.kind, EventKind::Detached { .. }))
        .count();
    assert_eq!(detached, 2);
    assert!(matches!(
        vault.detach_all(&id, &["nope.txt".into()]),
        Err(Error::NotFound { .. })
    ));

    // Undoing it brings the files back, and the note's mention of the diff.
    vault.undo().unwrap();
    assert_eq!(std::fs::read(folder.join("merge.diff")).unwrap(), b"+new\n");
    assert!(folder.join("uhvesta-knowledge-base-pr-7.url").exists());
    assert!(vault.resolve(&id).unwrap().note.body().contains("![[merge.diff]]"));

    // So does restoring a version from before a removal.
    vault
        .detach_all(&id, &["trace.log".into(), "merge.diff".into()])
        .unwrap();
    assert_eq!(vault.attachments(&id).unwrap().len(), 1);
    vault.restore(&id, &all_there).unwrap();
    let names: Vec<String> = vault.attachments(&id).unwrap().into_iter().map(|f| f.name).collect();
    assert_eq!(names, ["merge.diff", "trace.log", "uhvesta-knowledge-base-pr-7.url"]);
    assert_eq!(std::fs::read(folder.join("trace.log")).unwrap(), b"one\n");
}

#[test]
fn the_library_marks_the_notes_an_agent_changed_last() {
    let (dir, vault) = vault();
    for title in ["Mine", "Theirs", "Taken back"] {
        new(&vault, title);
        vault.write_body(title, "A line to comment on.").unwrap();
    }
    let agent = Vault::open(dir.path(), agent()).unwrap();
    agent.write_body("Theirs", "Changed.").unwrap();
    agent.add_tags("Theirs", &["later".into()]).unwrap();
    agent.write_body("Taken back", "Changed.").unwrap();
    vault.write_body("Taken back", "Changed back.").unwrap();
    // Comments aren't changes to the note, either way.
    agent.add_comment("Mine", "A line", "A question.").unwrap();
    vault.add_comment("Theirs", "Changed", "Looks right.").unwrap();

    let library = kb_core::screens::library(&vault).unwrap();
    let change = |title: &str| library.by_title(title).unwrap().agent_change.clone();
    let theirs = change("Theirs").expect("the agent's change");
    assert_eq!(theirs.by, "agent:claude-code");
    // Both of the agent's changes since jeff's count.
    assert_eq!(theirs.edits.len(), 2);
    assert_eq!(theirs.since(None), 2);
    assert_eq!(theirs.since(Some(theirs.edits[0])), 1);
    assert!(kb_core::clock::now().duration_since(theirs.at) < jiff::SignedDuration::from_mins(1));
    assert_eq!(change("Mine"), None);
    assert_eq!(change("Taken back"), None);
}

#[test]
fn a_file_that_cant_be_read_never_hides_the_other_notes() {
    let (dir, vault) = vault();
    for title in ["One", "Two", "Three"] {
        new(&vault, title);
    }
    assert!(vault.notes().unwrap().len() == 3 && vault.unreadable().is_empty());
    let bad = dir.path().join("standup-tuesday.md");
    std::fs::write(&bad, "---\ntitle: Standup: notes for Tuesday\n---\nhi\n").unwrap();
    std::fs::write(dir.path().join("odd-status.md"), "---\nstatus: someday\n---\n").unwrap();
    std::fs::write(dir.path().join("bytes.md"), [0xff, 0xfe, 0x00]).unwrap();

    assert_eq!(vault.list(&Filter::default()).unwrap().len(), 3);
    let left_out = vault.unreadable();
    let paths: Vec<&str> = left_out.iter().map(|n| n.path.as_str()).collect();
    assert_eq!(paths, ["bytes.md", "odd-status.md", "standup-tuesday.md"]);
    assert!(left_out[2].problem.contains("isn't valid YAML"), "{left_out:?}");
    // The other notes open and change as before, and the app gets both.
    vault.set_status("One", Status::Active, None).unwrap();
    let library = kb_core::screens::library(&vault).unwrap();
    assert_eq!((library.notes.len(), library.unreadable), (3, left_out));

    // Asking for the file says what's wrong with it, not that it's missing.
    for name in ["standup-tuesday", "standup-tuesday.md", "Standup Tuesday"] {
        assert!(matches!(vault.resolve(name), Err(Error::Parse { .. })), "{name}");
    }
    let handoff = Handoff {
        title: "Standup Tuesday".into(),
        ..Handoff::default()
    };
    assert!(matches!(vault.handoff(handoff), Err(Error::Parse { .. })));
    // A new note never takes the file's place.
    assert_eq!(new_path(&vault, "Standup Tuesday"), "standup-tuesday-2.md");

    std::fs::write(&bad, "---\ntitle: \"Standup: notes for Tuesday\"\n---\nhi\n").unwrap();
    assert_eq!(
        vault.resolve("standup-tuesday.md").unwrap().summary.title,
        "Standup: notes for Tuesday"
    );
    assert_eq!(vault.unreadable().len(), 2);
}

fn new_path(vault: &Vault, title: &str) -> String {
    let id = new(vault, title);
    vault.resolve(&id).unwrap().summary.path
}
