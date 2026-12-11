//! File processors: plugins that read the text of files Otake has no reader of its own for.
//!
//! A worker looks for such files in every open workspace and asks the plugin that named
//! their extension. The file is handed to the plugin for that one call; the text it answers
//! is kept by the file's content, shown as the text of a PDF is, and indexed. A file a plugin
//! could not read is not tried again until its content changes.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use otake_core::session::Session;
use otake_core::{paths, Error};
use serde_json::json;

use super::Local;
use crate::state::AppState;
use crate::storage::lock;

/// How often the worker looks for files to read.
const TICK: Duration = Duration::from_secs(5);
/// How many files of a workspace one look reads, so that the others get their turn.
const BATCH: usize = 20;

/// Which plugin reads which extension in the workspace: of two that name the same one, the
/// first by name.
fn readers(state: &AppState, session: &Session) -> BTreeMap<String, String> {
    let mut readers = BTreeMap::new();
    for plugin in state.plugins.installed() {
        let extensions = &plugin.manifest.provides.processors;
        if extensions.is_empty() || !Local::load(session, &plugin.manifest.id).enabled {
            continue;
        }
        for extension in extensions {
            readers
                .entry(extension.clone())
                .or_insert_with(|| plugin.manifest.id.clone());
        }
    }
    readers
}

/// Reads what is waiting in one workspace, up to a batch. Answers how many files it asked a
/// plugin for.
pub(super) async fn pass(state: &AppState, session: &Arc<Session>) -> usize {
    let readers = readers(state, session);
    if readers.is_empty() {
        return 0;
    }
    let extensions: Vec<String> = readers.keys().cloned().collect();
    let mut asked = 0;
    for path in session.unread(&extensions).into_iter().take(BATCH) {
        let extension = paths::ext(&path);
        // A plugin that does not start is asked again at the next look.
        let Ok(live) = state.plugins.live(state, session, &readers[&extension]) else {
            continue;
        };
        let name = paths::name(&path).to_owned();
        let read = session
            .read_with(&path, |file| async move {
                let size = tokio::fs::metadata(&file).await?.len();
                let lent = live.lend(file);
                let answer = live
                    .call(
                        "process.file",
                        json!({
                            "file": lent.name(),
                            "name": name,
                            "extension": extension,
                            "size": size,
                        }),
                    )
                    .await?;
                answer["text"]
                    .as_str()
                    .filter(|text| !text.trim().is_empty())
                    .map(str::to_owned)
                    .ok_or_else(|| Error::invalid("the plugin found no text in the file"))
            })
            .await;
        if let Err(e) = read {
            tracing::debug!("{path} could not be handed to its reader: {e}");
        }
        asked += 1;
    }
    asked
}

/// Runs for as long as the state lives: reads what is waiting, one workspace beside the
/// other and one file after the other within each.
pub(super) async fn worker(state: Weak<AppState>) {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let Some(state) = state.upgrade() else { return };
        if !state
            .plugins
            .installed()
            .iter()
            .any(|plugin| !plugin.manifest.provides.processors.is_empty())
        {
            continue;
        }
        for session in state.open_sessions().await {
            // A workspace linked to an Otake server makes no text itself: the server reads.
            if !super::connector::runs_here(&session) {
                continue;
            }
            let id = session.id();
            if !lock(&state.plugins.reading).insert(id.clone()) {
                continue;
            }
            let state = state.clone();
            tokio::spawn(async move {
                pass(&state, &session).await;
                lock(&state.plugins.reading).remove(&id);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plugin reads the files of the kind it named: their text shows with the file and
    /// comes back from `read`, and what it cannot read is left alone until it changes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_plugin_reads_the_files_otake_has_no_reader_for() {
        let root = tempfile::tempdir().expect("a folder");
        let (state, workspace, _) = crate::state::testing::served(root.path()).await;
        crate::plugins::testing::with_sample(&state, &workspace, &[], |manifest| manifest).await;
        let session = state.session(&workspace).await.expect("the workspace");
        let write = |path: &'static str, content: &'static str| {
            let session = session.clone();
            async move {
                let staged = session.workspace().temp_path().expect("a place");
                std::fs::write(&staged, content).expect("written");
                session.sync_replace(path, &staged).await.expect("stored");
            }
        };
        write("Data/cells.sample", "hello cells").await;
        write("Data/broken.sample", "unreadable").await;
        write("Data/other.bin", "not for any reader").await;

        // Both files of its kind are handed to it, the third to nobody.
        assert_eq!(pass(&state, &session).await, 2);
        let text = |path: &str| {
            let meta = serde_json::to_value(session.meta(path).expect("the file")).expect("json");
            meta["media"].clone()
        };
        let read = text("Data/cells.sample");
        assert_eq!(read["status"], "done", "{read}");
        assert!(
            read["text"]
                .as_str()
                .is_some_and(|text| text.contains("HELLO CELLS")),
            "{read}"
        );
        let broken = text("Data/broken.sample");
        assert_eq!(broken["status"], "failed", "{broken}");
        assert_eq!(text("Data/other.bin"), serde_json::Value::Null);

        // Nothing is asked twice for the same content; a file that changed is.
        assert_eq!(pass(&state, &session).await, 0);
        write("Data/broken.sample", "mended").await;
        assert_eq!(pass(&state, &session).await, 1);
        assert!(text("Data/broken.sample")["text"]
            .as_str()
            .is_some_and(|text| text.contains("MENDED")));
    }
}
