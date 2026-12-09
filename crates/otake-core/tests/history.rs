//! Who changed what: the revision history of a workspace, through its session,
//! with the file watcher running.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use otake_core::adapter::{AdapterContext, AdapterFactory, BuiltinAdapter, KnowledgeAdapter};
use otake_core::history::{acting, Action, Actor, ActorKind, Revision};
use otake_core::session::{Host, Session};
use otake_core::settings::AdapterSettings;
use otake_core::workspace::Workspace;

struct Builtin;

#[async_trait]
impl AdapterFactory for Builtin {
    async fn create(&self, _: &AdapterSettings, ctx: &AdapterContext) -> Arc<dyn KnowledgeAdapter> {
        Arc::new(BuiltinAdapter::new(&ctx.data_dir))
    }

    fn store_id(&self, _: &AdapterSettings, _: &AdapterContext) -> String {
        "builtin".into()
    }
}

async fn open_with(files: &[(&str, &str)]) -> (tempfile::TempDir, Arc<Session>) {
    let dir = tempfile::tempdir().unwrap();
    let workspace = Workspace::open(dir.path()).unwrap();
    for (path, content) in files {
        workspace.write_text(path, content).unwrap();
    }
    let host = Host {
        factory: Arc::new(Builtin),
        defaults: Default::default(),
        servers: Arc::new(|_| None),
    };
    let session = Session::open(workspace, host).await.unwrap();
    (dir, session)
}

async fn open() -> (tempfile::TempDir, Arc<Session>) {
    open_with(&[]).await
}

fn person(name: &str) -> Actor {
    Actor {
        id: format!("id-{name}"),
        name: name.into(),
        kind: ActorKind::Member,
    }
}

/// Revisions of `path`, oldest first.
fn oldest_first(session: &Session, path: &str) -> Vec<Revision> {
    let mut revs = session.history(path, 1000).unwrap();
    revs.reverse();
    revs
}

async fn poll_history(session: &Session, path: &str, want: usize) -> Vec<Revision> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let revs = session.history(path, 1000).unwrap();
        if revs.len() >= want || Instant::now() >= deadline {
            return revs;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_write_is_recorded_once_with_its_author_while_the_watcher_runs() {
    let (_dir, session) = open().await;
    let ana = person("ana");
    let bo = person("bo");
    acting(ana.clone(), session.create_note("A.md", "v0"))
        .await
        .unwrap();

    let mut authors = vec![ana.clone()];
    for i in 1..=60 {
        // Alternating authors: no two edits coalesce, so each write is one revision.
        let who = if i % 2 == 0 { ana.clone() } else { bo.clone() };
        acting(
            who.clone(),
            session.write_note("A.md", &format!("v{i}"), None),
        )
        .await
        .unwrap();
        authors.push(who);
        if i % 4 == 0 {
            // Let the watcher's own scans run between writes.
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    }
    tokio::time::sleep(Duration::from_millis(800)).await;

    let revs = oldest_first(&session, "A.md");
    assert_eq!(revs.len(), 61, "one revision per write, none twice");
    assert_eq!(revs[0].action, Action::Created);
    let recorded: Vec<Option<Actor>> = revs.iter().map(|r| r.by.clone()).collect();
    let expected: Vec<Option<Actor>> = authors.into_iter().map(Some).collect();
    assert_eq!(
        recorded, expected,
        "every revision names the one who wrote it"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn one_persons_autosave_is_one_revision() {
    let (_dir, session) = open().await;
    let ana = person("ana");
    let bo = person("bo");
    acting(ana.clone(), session.create_note("A.md", "a"))
        .await
        .unwrap();
    for text in ["ab", "abc", "abcd"] {
        acting(ana.clone(), session.write_note("A.md", text, None))
            .await
            .unwrap();
    }
    let revs = session.history("A.md", 10).unwrap();
    assert_eq!(revs.len(), 2, "creation, then one edit for the three saves");
    assert_eq!(revs[0].action, Action::Edited);
    assert_eq!(revs[0].by, Some(ana.clone()));
    let content = session.revision(&revs[0].id).unwrap().content;
    assert_eq!(content.as_deref(), Some("abcd"), "the newest content");

    acting(bo.clone(), session.write_note("A.md", "bo wrote", None))
        .await
        .unwrap();
    acting(ana.clone(), session.write_note("A.md", "ana again", None))
        .await
        .unwrap();
    let revs = session.history("A.md", 10).unwrap();
    let authors: Vec<Option<Actor>> = revs.iter().map(|r| r.by.clone()).collect();
    assert_eq!(
        authors,
        vec![Some(ana.clone()), Some(bo), Some(ana.clone()), Some(ana)],
        "a change by someone else starts a new revision"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn saving_unchanged_content_is_not_a_revision() {
    let (_dir, session) = open().await;
    let ana = person("ana");
    acting(ana.clone(), session.create_note("A.md", "same"))
        .await
        .unwrap();
    acting(ana.clone(), session.write_note("A.md", "same", None))
        .await
        .unwrap();
    assert_eq!(session.history("A.md", 10).unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_keeps_the_history_under_the_new_path() {
    let (_dir, session) = open().await;
    let ana = person("ana");
    let bo = person("bo");
    session.create_folder("d").await.unwrap();
    acting(ana.clone(), session.create_note("d/A.md", "one"))
        .await
        .unwrap();
    acting(ana.clone(), session.write_note("d/A.md", "two", None))
        .await
        .unwrap();

    acting(bo.clone(), session.move_entry("d", "e"))
        .await
        .unwrap();

    let moved = session.history("e/A.md", 10).unwrap();
    assert_eq!(moved.len(), 3, "creation, edit and the move");
    assert_eq!(moved[0].action, Action::Moved);
    assert_eq!(moved[0].from.as_deref(), Some("d/A.md"));
    assert_eq!(moved[0].by, Some(bo.clone()));
    assert!(session.history("d/A.md", 10).unwrap().is_empty());

    let activity = session.activity(0, 100);
    assert!(activity
        .iter()
        .any(|r| r.path == "e/A.md" && r.action == Action::Moved));
}

#[tokio::test(flavor = "multi_thread")]
async fn restore_brings_back_the_old_content_as_a_new_revision() {
    let (_dir, session) = open().await;
    let ana = person("ana");
    let bo = person("bo");
    let carol = person("carol");
    acting(ana.clone(), session.create_note("A.md", "one"))
        .await
        .unwrap();
    let first = session.history("A.md", 10).unwrap()[0].id.clone();
    acting(bo.clone(), session.write_note("A.md", "two", None))
        .await
        .unwrap();

    let (path, _) = acting(carol.clone(), session.restore(&first))
        .await
        .unwrap();
    assert_eq!(path, "A.md");
    assert_eq!(session.read_note("A.md").unwrap().content, "one");

    let revs = session.history("A.md", 10).unwrap();
    assert_eq!(revs.len(), 3);
    assert_eq!(revs[0].action, Action::Restored);
    assert_eq!(revs[0].by, Some(carol));
    let content = session.revision(&revs[0].id).unwrap().content;
    assert_eq!(content.as_deref(), Some("one"));
}

#[tokio::test(flavor = "multi_thread")]
async fn history_is_bounded_to_one_hundred_revisions_per_file() {
    let (dir, session) = open().await;
    let ana = person("ana");
    let bo = person("bo");
    acting(ana.clone(), session.create_note("A.md", "v0"))
        .await
        .unwrap();
    for i in 1..=120 {
        let who = if i % 2 == 0 { ana.clone() } else { bo.clone() };
        acting(who, session.write_note("A.md", &format!("v{i}"), None))
            .await
            .unwrap();
    }
    let revs = session.history("A.md", 1000).unwrap();
    assert_eq!(revs.len(), 100);
    assert!(revs.iter().all(|r| r.action == Action::Edited));
    assert_eq!(session.read_note("A.md").unwrap().content, "v120");

    // The content of the dropped revisions is gone too.
    let content_dir = dir.path().join(".otake/history/content");
    assert_eq!(std::fs::read_dir(content_dir).unwrap().count(), 100);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_on_disk_is_recorded_without_an_author() {
    let (dir, session) = open().await;
    acting(person("ana"), session.create_note("A.md", "one"))
        .await
        .unwrap();

    std::fs::write(dir.path().join("A.md"), "edited outside").unwrap();
    let revs = poll_history(&session, "A.md", 2).await;
    assert_eq!(revs.len(), 2, "the outside edit is seen by the watcher");
    assert_eq!(revs[0].action, Action::Edited);
    assert_eq!(revs[0].by, None);
    let content = session.revision(&revs[0].id).unwrap().content;
    assert_eq!(content.as_deref(), Some("edited outside"));
}

#[tokio::test(flavor = "multi_thread")]
async fn files_that_existed_before_the_first_open_have_no_history_until_they_change() {
    let (_dir, session) = open_with(&[("Old.md", "before")]).await;
    assert!(session.history("Old.md", 10).unwrap().is_empty());

    acting(person("ana"), session.write_note("Old.md", "after", None))
        .await
        .unwrap();
    let revs = session.history("Old.md", 10).unwrap();
    assert_eq!(revs.len(), 1);
    assert_eq!(revs[0].action, Action::Edited);
    assert_eq!(revs[0].by, Some(person("ana")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_note_keeps_its_last_content_and_its_author() {
    let (_dir, session) = open().await;
    let bo = person("bo");
    acting(person("ana"), session.create_note("A.md", "last words"))
        .await
        .unwrap();
    acting(bo.clone(), session.trash("A.md")).await.unwrap();

    let revs = session.history("A.md", 10).unwrap();
    assert_eq!(revs[0].action, Action::Deleted);
    assert_eq!(revs[0].by, Some(bo));
    assert!(revs[0].text);
    let content = session.revision(&revs[0].id).unwrap().content;
    assert_eq!(content.as_deref(), Some("last words"));

    let meta_gone = session.meta("A.md");
    assert!(meta_gone.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_latest_change_of_a_file_is_in_its_metadata() {
    let (_dir, session) = open().await;
    let ana = person("ana");
    acting(ana.clone(), session.create_note("A.md", "one"))
        .await
        .unwrap();
    let edited = session.meta("A.md").unwrap().edited.unwrap();
    assert_eq!(edited.by, Some(ana));
}
