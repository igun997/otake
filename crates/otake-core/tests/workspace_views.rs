//! The folder page and the home briefing, on a small workspace.

use std::sync::Arc;

use async_trait::async_trait;
use otake_core::adapter::{AdapterContext, AdapterFactory, BuiltinAdapter, KnowledgeAdapter};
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

async fn open(files: &[(&str, &str)]) -> (tempfile::TempDir, Arc<Session>) {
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

const MINUTES: &str = "---\ntype: minutes\n---\n# Minutes of Meeting: Launch\n\n\
Intro line.\n\n## 5. Decisions\n\n| No | Decision |\n|---|---|\n| D-01 | Ship |\n\n\
## 6. Action items\n\n| No | Action | Person in charge |\n|---|---|---|\n\
| A-01 | Write the plan | Ana |\n| A-02 | Book the room | Budi |\n| A-03 | Send the invite | Cici |\n\n\
## 7. Risks and issues\n\n| No | Risk |\n|---|---|\n| R-01 | Late |\n";

#[tokio::test]
async fn a_folder_page_counts_what_is_under_it_and_shows_its_note() {
    let (_dir, session) = open(&[
        (
            "Projects/Projects.md",
            "---\nstatus: active\n---\n# Projects\n\nThe plan for the year.\n\nMore below.\n",
        ),
        ("Projects/a.md", "# A\n"),
        ("Projects/sub/b.md", MINUTES),
        ("Projects/call.mp3", "not really audio"),
        ("Projects/pic.png", "not really a picture"),
        ("Other.md", "# Elsewhere\n"),
        ("Archive/Old.md", "# Old\n"),
    ])
    .await;

    // Files present when the workspace opens are its baseline; a change made now is in the history.
    session
        .create_note("Projects/latest.md", "# Latest\n")
        .await
        .unwrap();
    let page = session.folder("Projects").unwrap();
    assert_eq!(page.name, "Projects");
    assert_eq!(page.note.as_deref(), Some("Projects/Projects.md"));
    assert_eq!(page.summary, "The plan for the year.");
    assert_eq!(page.status.as_deref(), Some("active"));
    assert_eq!(page.counts.notes, 4);
    assert_eq!(page.counts.recordings, 1);
    assert_eq!(page.counts.minutes, 1);
    assert_eq!(page.counts.files, 6);
    assert_eq!(page.recent[0].path, "Projects/latest.md");
    assert!(page.recent.iter().all(|r| r.path.starts_with("Projects/")));

    let top = session.top_folders();
    let names: Vec<&str> = top.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Archive", "Projects"], "sorted by name");
    let projects = top.iter().find(|f| f.path == "Projects").unwrap();
    assert_eq!(projects.status.as_deref(), Some("active"));
    assert_eq!(
        projects.counts, page.counts,
        "the list and the page count alike"
    );
    let archive = top.iter().find(|f| f.path == "Archive").unwrap();
    assert_eq!(archive.status, None);
    assert_eq!(archive.counts.notes, 1);

    assert!(
        session.folder("Other.md").is_err(),
        "a file is not a folder"
    );
    assert!(session.folder("").is_err(), "the root is not a folder page");
    assert!(session.is_folder("Projects/sub"));
    assert_eq!(session.folder("Projects/sub").unwrap().counts.minutes, 1);
}

#[tokio::test]
async fn the_briefing_counts_action_items_and_what_waits() {
    let (_dir, session) = open(&[
        ("Launch.md", MINUTES),
        ("Standup.md", "# Standup\n\nNothing to see.\n"),
        ("Talk.mp3", "audio, not transcribed"),
    ])
    .await;
    session.create_note("Today.md", "# Today\n").await.unwrap();
    let now = otake_core::now_ms();

    let briefing = session.briefing(now);
    let figures: Vec<(&str, u64)> = briefing
        .figures
        .iter()
        .map(|f| (f.label, f.value))
        .collect();
    assert_eq!(
        figures,
        [
            ("Action items", 3),
            ("Spellings to check", 0),
            ("Not transcribed", 1)
        ]
    );
    assert_eq!(briefing.waiting.len(), 1);
    assert_eq!(briefing.waiting[0].path, "Talk.mp3");
    assert_eq!(briefing.waiting[0].title, "Not transcribed");
    assert_eq!(briefing.waiting[0].act, "transcribe");
    assert_eq!(briefing.minutes, 1);
    assert!(briefing.recent, "a change made just now is in the last day");
    assert_eq!(briefing.since[0].path, "Today.md");
    assert!(!briefing.since.is_empty());

    // Nothing changed in the last day from that point on: the latest changes are shown instead.
    let later = briefing_later(now);
    let fallback = session.briefing(later);
    assert!(!fallback.recent);
    assert!(!fallback.since.is_empty() && fallback.since.len() <= 3);
}

fn briefing_later(now: i64) -> i64 {
    now + 3 * 24 * 60 * 60 * 1000
}

#[tokio::test]
async fn one_kind_of_row_is_gathered_from_the_minutes_of_a_folder_oldest_first() {
    let later =
        "---\ntype: minutes\ndate: 2026-04-30\n---\n# Notulen gudang\n\n## 9. Kebutuhan\n\n\
| No | Kebutuhan | Jawaban |\n|---|---|---|\n| RQ-01 | Label rak dicetak | Belum dipastikan |\n";
    let earlier = "---\ntype: minutes\ndate: 2026-04-22\n---\n# Notulen pembelian\n\n## 5. Keputusan\n\n\
| No | Keputusan |\n|---|---|\n| D-01 | PO disetujui dua tingkat |\n\n## 9. Kebutuhan\n\n\
| No | Kebutuhan | Jawaban |\n|---|---|---|\n| RQ-01 | Cetak PO | Perlu custom |\n| RQ-02 | Validasi PO ganda | Standar |\n";
    let (_dir, session) = open(&[
        ("MoM/Gudang - Minutes.md", later),
        ("MoM/Pembelian - Minutes.md", earlier),
        // Minutes written before the part existed, a note that is not minutes, and minutes
        // of another folder.
        ("MoM/Lama - Minutes.md", MINUTES),
        (
            "MoM/Catatan.md",
            "| No | Kebutuhan |\n|---|---|\n| RQ-09 | Bukan notulen |\n",
        ),
        ("Lain/Rapat - Minutes.md", later),
    ])
    .await;

    let gathered = session
        .gather(
            otake_core::gather::Part::Requirements,
            "MoM",
            "Daftar kebutuhan",
        )
        .unwrap();
    assert_eq!(
        gathered.markdown,
        "# Daftar kebutuhan\n\n\
| Minutes | No | Kebutuhan | Jawaban |\n| --- | --- | --- | --- |\n\
| Pembelian | RQ-01 | Cetak PO | Perlu custom |\n\
| Pembelian | RQ-02 | Validasi PO ganda | Standar |\n\
| Gudang | RQ-01 | Label rak dicetak | Belum dipastikan |\n\n\
## Minutes\n\n\
- [[MoM/Pembelian - Minutes.md|Pembelian]]\n\
- [[MoM/Gudang - Minutes.md|Gudang]]\n"
    );
    assert_eq!((gathered.rows, gathered.minutes), (3, 2));
    assert_eq!(gathered.without, ["MoM/Lama - Minutes.md"]);

    // The whole workspace when no folder is named; decisions come from the minutes that have them.
    let all = session
        .gather(otake_core::gather::Part::Requirements, "", "Semua")
        .unwrap();
    assert_eq!((all.rows, all.minutes), (4, 3));
    let decisions = session
        .gather(otake_core::gather::Part::Decisions, "MoM", "Keputusan")
        .unwrap();
    assert_eq!((decisions.rows, decisions.minutes), (2, 2));
}
