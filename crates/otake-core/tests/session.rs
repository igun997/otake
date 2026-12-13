//! A workspace session end to end, with the built-in adapter standing in for a
//! real knowledge engine.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use otake_core::adapter::{
    AdapterContext, AdapterFactory, BuiltinAdapter, KnowledgeAdapter, SearchMode,
};
use otake_core::session::{Host, Session};
use otake_core::settings::AdapterSettings;
use otake_core::workspace::Workspace;
use otake_core::Error;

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

/// Wait until every file of the workspace has been sent to the adapter.
async fn synced(session: &Session) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let status = session.status().await;
        let index = &status["index"];
        if index["pending"] == 0 && index["running"] == false && index["total"] == index["indexed"]
        {
            return;
        }
        assert!(Instant::now() < deadline, "index did not settle: {index}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A PDF of one page that says `line`, set in Helvetica.
fn pdf_saying(line: &str) -> Vec<u8> {
    use lopdf::{dictionary, Document, Stream};
    let mut document = Document::with_version("1.5");
    let pages = document.new_object_id();
    let font = document.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let content = format!("BT /F1 12 Tf 72 720 Td ({line}) Tj ET").into_bytes();
    let stream = document.add_object(Stream::new(dictionary! {}, content));
    let page = document.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages, "Contents" => stream,
    });
    document.objects.insert(
        pages,
        dictionary! {
            "Type" => "Pages",
            "Count" => 1,
            "Kids" => vec![page.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        }
        .into(),
    );
    let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    document.trailer.set("Root", catalog);
    let mut bytes = Vec::new();
    document.save_to(&mut bytes).unwrap();
    bytes
}

/// A reading that failed, as it is kept for the content `bytes`.
fn failed_reading(bytes: &[u8], reader: &str) -> otake_core::media::Derived {
    otake_core::media::Derived {
        hash: otake_core::sha256_hex(bytes),
        kind: otake_core::kind::Kind::Pdf,
        text: None,
        error: Some("left by an earlier run".into()),
        model: None,
        config: reader.into(),
        processed_at: 1,
        speakers: Vec::new(),
        names: Default::default(),
        suggestions: Vec::new(),
    }
}

/// A PDF an earlier version could not read stayed without text for good, because a failure
/// is kept by the file's content. A failure an earlier reader left is now tried once more;
/// one this reader left is not.
#[tokio::test(flavor = "multi_thread")]
async fn a_pdf_an_earlier_reader_failed_on_is_read_again() {
    use otake_core::media::{DerivedStore, TEXT_READER};

    let dir = tempfile::tempdir().unwrap();
    let report = pdf_saying("Laporan mercusuar tahunan");
    let other = pdf_saying("Catatan pelabuhan lama");
    std::fs::write(dir.path().join("Laporan.pdf"), &report).unwrap();
    std::fs::write(dir.path().join("Pelabuhan.pdf"), &other).unwrap();
    let store = DerivedStore::new(&dir.path().join(".otake"));
    store.put(&failed_reading(&report, "")).unwrap();
    store.put(&failed_reading(&other, TEXT_READER)).unwrap();

    let host = Host {
        factory: Arc::new(Builtin),
        defaults: Default::default(),
        servers: Arc::new(|_| None),
    };
    let session = Session::open(Workspace::open(dir.path()).unwrap(), host)
        .await
        .unwrap();
    synced(&session).await;

    let read = session.meta("Laporan.pdf").unwrap().media.unwrap();
    assert_eq!(read.error, None);
    assert!(
        read.text
            .as_deref()
            .is_some_and(|text| text.contains("mercusuar")),
        "{:?}",
        read.text
    );
    assert_eq!(found(&session, "mercusuar").await, ["Laporan.pdf"]);

    let kept = session.meta("Pelabuhan.pdf").unwrap().media.unwrap();
    assert_eq!(kept.error.as_deref(), Some("left by an earlier run"));
    assert_eq!(kept.text, None);
    session.close().await;
}

async fn found(session: &Session, query: &str) -> Vec<String> {
    let answer = session.search(query, SearchMode::Fts, 10).await.unwrap();
    assert!(!answer.degraded);
    answer.hits.into_iter().map(|h| h.path).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn index_follows_writes_and_removals() {
    let (_dir, session) = open(&[
        ("A.md", "alpha text, see [[B]]"),
        ("B.md", "beta text"),
        ("img/photo.png", "not really a png"),
    ])
    .await;
    synced(&session).await;
    assert_eq!(found(&session, "alpha").await, ["A.md"]);
    // A file that is only referenced is found by its name.
    assert_eq!(found(&session, "photo").await, ["img/photo.png"]);

    let base = session.read_note("A.md").unwrap().mtime;
    session
        .write_note("A.md", "gamma text, see [[B]]", Some(base))
        .await
        .unwrap();
    synced(&session).await;
    assert!(found(&session, "alpha").await.is_empty());
    assert_eq!(found(&session, "gamma").await, ["A.md"]);

    session.trash("B.md").await.unwrap();
    synced(&session).await;
    assert!(found(&session, "beta").await.is_empty());
    assert_eq!(session.meta("A.md").unwrap().links[0].resolved, None);
    session.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stale_write_is_refused() {
    let (_dir, session) = open(&[("A.md", "one")]).await;
    let base = session.read_note("A.md").unwrap().mtime;
    let result = session.write_note("A.md", "two", Some(base - 1)).await;
    assert!(matches!(result, Err(Error::Conflict(_))));
    assert_eq!(session.read_note("A.md").unwrap().content, "one");
    session.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_rewrites_links_that_pointed_at_what_moved() {
    let home = "[[Old Name]] [[Old Name|alias]] [[sub/Old Name#Part]] [md](sub/Old%20Name.md) ![[img.png]] [[Other]]";
    let (dir, session) = open(&[
        ("Home.md", home),
        ("sub/Old Name.md", "x"),
        ("sub/img.png", "x"),
        ("Other.md", "x"),
    ])
    .await;

    // Renaming a note rewrites wikilinks (bare and by path) and Markdown links.
    let (entry, edited) = session
        .move_entry("sub/Old Name.md", "sub/New Name.md")
        .await
        .unwrap();
    assert_eq!((entry.path.as_str(), edited), ("sub/New Name.md", 1));
    let renamed = "[[New Name]] [[New Name|alias]] [[sub/New Name#Part]] [md](sub/New%20Name.md) ![[img.png]] [[Other]]";
    assert_eq!(
        std::fs::read_to_string(dir.path().join("Home.md")).unwrap(),
        renamed
    );

    // Moving a folder leaves bare names alone and fixes paths.
    let (_, edited) = session.move_entry("sub", "archive/2024").await.unwrap();
    assert_eq!(edited, 1);
    let moved =
        "[[New Name]] [[New Name|alias]] [[archive/2024/New Name#Part]] [md](archive/2024/New%20Name.md) ![[img.png]] [[Other]]";
    assert_eq!(
        std::fs::read_to_string(dir.path().join("Home.md")).unwrap(),
        moved
    );
    let resolved: Vec<Option<String>> = session
        .meta("Home.md")
        .unwrap()
        .links
        .into_iter()
        .map(|l| l.resolved)
        .collect();
    assert!(resolved.iter().all(Option::is_some), "{resolved:?}");
    assert_eq!(resolved[4].as_deref(), Some("archive/2024/img.png"));

    // An existing destination is never overwritten.
    let clash = session.move_entry("Other.md", "Home.md").await;
    assert!(matches!(clash, Err(Error::Conflict(_))));
    session.close().await;
}

/// Renaming the folder that held the example of the minutes left the setting pointing at
/// a file that was gone, and every request for minutes failed. Settings that name a path go
/// with it.
#[tokio::test(flavor = "multi_thread")]
async fn settings_that_name_a_path_follow_it_when_it_moves() {
    let (_dir, session) = open(&[
        ("Rapat/Contoh/Notulen contoh.md", "# Notulen"),
        ("Rapat/Hasil/Senin.md", "# Senin"),
        ("Aturan.md", "# Aturan"),
        ("Rapat lain/Catatan.md", "# Lain"),
    ])
    .await;
    let mut settings = session.settings_view();
    settings["minutes"]["example"] = "Rapat/Contoh/Notulen contoh.md".into();
    settings["minutes"]["folder"] = "Rapat/Hasil".into();
    settings["rules"]["file"] = "Aturan.md".into();
    session.update_settings(settings).await.unwrap();

    // A folder whose name only starts the same way is another folder.
    session.move_entry("Rapat lain", "Arsip").await.unwrap();
    assert_eq!(session.settings_view()["minutes"]["folder"], "Rapat/Hasil");

    // A folder above both: the file in it and the folder under it follow.
    session.move_entry("Rapat", "Meeting").await.unwrap();
    let view = session.settings_view();
    assert_eq!(
        view["minutes"]["example"],
        "Meeting/Contoh/Notulen contoh.md"
    );
    assert_eq!(view["minutes"]["folder"], "Meeting/Hasil");

    // The file itself.
    session
        .move_entry("Aturan.md", "Meeting/Aturan dokumentasi.md")
        .await
        .unwrap();
    assert_eq!(
        session.settings_view()["rules"]["file"],
        "Meeting/Aturan dokumentasi.md"
    );
    session.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn upload_gets_a_free_name_in_the_attachments_folder() {
    let (dir, session) = open(&[("attachments/pic.png", "first")]).await;
    let tmp = session.workspace().temp_path().unwrap();
    std::fs::write(&tmp, "second").unwrap();
    let entry = session.import_file(&tmp, None, "pic.png").await.unwrap();
    assert_eq!(entry.path, "attachments/pic 1.png");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("attachments/pic.png")).unwrap(),
        "first"
    );

    let tmp = session.workspace().temp_path().unwrap();
    std::fs::write(&tmp, "x").unwrap();
    assert!(session
        .import_file(&tmp, Some(""), "../escape.txt")
        .await
        .is_err());
    session.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_reprocessing_keeps_the_earlier_text() {
    use otake_core::kind::Kind;
    use otake_core::media::{Derived, DerivedStore};

    let (dir, session) = open(&[("clip.mp3", "audio bytes")]).await;
    let derived = Derived {
        hash: otake_core::sha256_hex(b"audio bytes"),
        kind: Kind::Audio,
        text: Some("a talk about lighthouses".into()),
        error: None,
        model: Some("first-model".into()),
        config: "first".into(),
        processed_at: 1,
        speakers: Vec::new(),
        names: Default::default(),
        suggestions: Vec::new(),
    };
    DerivedStore::new(&dir.path().join(".otake"))
        .put(&derived)
        .unwrap();

    // A model endpoint that cannot be used: the second run fails at once.
    let mut settings = session.settings_view();
    settings["llm"]["base_url"] = "not-a-url".into();
    session.update_settings(settings).await.unwrap();
    session.process_media("clip.mp3").unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    let media = loop {
        let media = session.meta("clip.mp3").unwrap().media.unwrap();
        if media.error.is_some() {
            break media;
        }
        assert!(
            Instant::now() < deadline,
            "the job did not finish: {}",
            media.status
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(media.text.as_deref(), Some("a talk about lighthouses"));
    assert_eq!(media.model.as_deref(), Some("first-model"));
    assert_eq!(media.status, "done");
    session.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reviewer_replaces_a_word_through_the_transcript_and_the_workspace_remembers() {
    use otake_core::kind::Kind;
    use otake_core::media::{Derived, DerivedStore};
    use otake_core::spelling::{Correction, Suggestion};

    let (dir, session) = open(&[("call.mp3", "call bytes")]).await;
    let suggestion = |heard: &str, meant: &str| Suggestion {
        heard: heard.into(),
        meant: meant.into(),
        count: 1,
        context: String::new(),
    };
    let derived = Derived {
        hash: otake_core::sha256_hex(b"call bytes"),
        kind: Kind::Audio,
        text: Some("[00:00:01] Kirim MUM ke DPR, mum yang kemarin. Lalu Kinetic.".into()),
        error: None,
        model: Some("whisper".into()),
        config: String::new(),
        processed_at: 1,
        speakers: Vec::new(),
        names: Default::default(),
        suggestions: vec![
            suggestion("MUM", "MOM"),
            suggestion("DPR", "BPR"),
            suggestion("Kinetic", "Kinetik"),
        ],
    };
    DerivedStore::new(&dir.path().join(".otake"))
        .put(&derived)
        .unwrap();
    // The session learns the content of a file when it processes it: a run
    // that fails at once keeps the transcript above.
    let mut settings = session.settings_view();
    settings["llm"]["base_url"] = "not-a-url".into();
    session.update_settings(settings).await.unwrap();
    session.process_media("call.mp3").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while session
        .meta("call.mp3")
        .unwrap()
        .media
        .unwrap()
        .error
        .is_none()
    {
        assert!(Instant::now() < deadline, "the job did not finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let correction = |heard: &str, meant: &str| Correction {
        heard: heard.into(),
        meant: meant.into(),
    };
    // A correction that cannot be made changes nothing.
    let refused = session
        .correct_transcript("call.mp3", vec![correction("M", "MOM")], &[], true)
        .await;
    assert!(matches!(refused, Err(Error::Invalid(_))));

    let meta = session
        .correct_transcript(
            "call.mp3",
            vec![correction("MUM", "MOM"), correction("DPR", "BPR")],
            &["kinetic".to_owned()],
            true,
        )
        .await
        .unwrap();
    let media = meta.media.unwrap();
    let text = media.text.unwrap();
    assert!(text.starts_with("[00:00:01] Kirim MOM ke BPR, MOM yang kemarin. Lalu Kinetic."));
    assert!(text.ends_with("> Spellings corrected by a reviewer: MUM → MOM (2), DPR → BPR (1)."));
    assert!(media.suggestions.is_empty());

    let terms = session.terms();
    let known: Vec<(&str, &[String])> = terms
        .iter()
        .map(|term| (term.term.as_str(), term.heard.as_slice()))
        .collect();
    assert_eq!(
        known,
        [
            ("MOM", &["MUM".to_owned()][..]),
            ("BPR", &["DPR".to_owned()][..])
        ]
    );
    session.close().await;
}
