//! Word and PowerPoint files as the pages they print as: a PDF made once per content and
//! kept in the workspace's data folder. LibreOffice makes it. A workspace that is linked to
//! a server makes nothing itself and takes the server's.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::watch;

use crate::kind::Kind;
use crate::remote::RemotePages;
use crate::session::{lock, Session};
use crate::{paths, soffice, Error, Result};

/// What became of asking for a document's pages.
pub enum Pages {
    /// The PDF.
    Ready(PathBuf),
    /// Still being made: what is going on, to show while waiting.
    Pending(String),
}

#[derive(Clone)]
enum Step {
    Working(String),
    Done,
    Failed {
        /// Worth another try later (LibreOffice missing, the server away), unlike a file
        /// that cannot be drawn.
        passing: bool,
        reason: String,
        at: Instant,
    },
}

/// The pages being made, by the hash of the content they are made of.
#[derive(Default)]
pub(crate) struct Jobs(Mutex<HashMap<String, watch::Receiver<Step>>>);

/// How long a failure that may pass is taken as the answer.
const RETRY_AFTER: Duration = Duration::from_secs(30);
/// How long a linked workspace waits for its server to draw one file.
const SERVER_PATIENCE: Duration = Duration::from_secs(900);
const ASK_EVERY: Duration = Duration::from_secs(2);

/// Whether a file is one LibreOffice draws as pages. A spreadsheet is read as its tables.
pub fn has_pages(path: &str) -> bool {
    matches!(paths::ext(path).as_str(), "docx" | "pptx")
}

impl Session {
    /// The pages of the Word or PowerPoint file at `path`, waiting up to `wait` for them.
    /// `expected` is the hash the asker has for the file: a different file here is a
    /// conflict, not an answer.
    pub async fn pages(
        self: &Arc<Self>,
        path: &str,
        expected: Option<&str>,
        wait: Duration,
    ) -> Result<Pages> {
        let path = paths::normalize_entry(path)?;
        let index = self.index();
        let entry = index
            .entry(&path)
            .ok_or_else(|| Error::not_found(format!("not found: {path}")))?;
        if entry.kind != Kind::Document || !has_pages(&path) {
            return Err(Error::invalid(
                "only Word and PowerPoint files are drawn as pages",
            ));
        }
        let hash = self.hash_entry(entry).await?.hash;
        if expected.is_some_and(|expected| expected != hash) {
            return Err(Error::Conflict(format!("{path} is not the same file here")));
        }
        let file = self
            .workspace
            .data_dir()
            .join("pages")
            .join(format!("{hash}.pdf"));
        if file.is_file() {
            return Ok(Pages::Ready(file));
        }
        let mut progress = self.pages_job(&path, &hash, &file);
        let _ = tokio::time::timeout(
            wait,
            progress.wait_for(|step| !matches!(step, Step::Working(_))),
        )
        .await;
        let step = progress.borrow().clone();
        match step {
            Step::Working(what) => Ok(Pages::Pending(what)),
            Step::Done => Ok(Pages::Ready(file)),
            Step::Failed {
                passing: true,
                reason,
                ..
            } => Err(Error::unavailable(reason)),
            Step::Failed { reason, .. } => Err(Error::invalid(reason)),
        }
    }

    /// The job that makes the pages of this content: the running one, or a new one.
    fn pages_job(self: &Arc<Self>, path: &str, hash: &str, file: &Path) -> watch::Receiver<Step> {
        let mut jobs = lock(&self.pages.0);
        if let Some(known) = jobs.get(hash) {
            let over = match &*known.borrow() {
                // A job that died without a word is not waited for.
                Step::Working(_) => known.has_changed().is_err(),
                // Done, and the file is gone again: made anew.
                Step::Done => true,
                Step::Failed { passing, at, .. } => *passing && at.elapsed() >= RETRY_AFTER,
            };
            if !over {
                return known.clone();
            }
        }
        let (tell, progress) = watch::channel(Step::Working("Preparing the pages".to_owned()));
        jobs.insert(hash.to_owned(), progress.clone());
        let (session, path, hash, file) = (
            self.clone(),
            path.to_owned(),
            hash.to_owned(),
            file.to_owned(),
        );
        tokio::spawn(async move {
            let step = match session.make_pages(&path, &hash, &file, &tell).await {
                Ok(()) => Step::Done,
                Err(e) => {
                    tracing::warn!("could not draw the pages of {path}: {e}");
                    Step::Failed {
                        passing: !matches!(e, Error::Invalid(_)),
                        reason: e.to_string(),
                        at: Instant::now(),
                    }
                }
            };
            if matches!(step, Step::Done) {
                lock(&session.pages.0).remove(&hash);
            }
            let _ = tell.send(step);
        });
        progress
    }

    async fn make_pages(
        &self,
        path: &str,
        hash: &str,
        file: &Path,
        tell: &watch::Sender<Step>,
    ) -> Result<()> {
        let say = |what: &str| {
            let _ = tell.send(Step::Working(what.to_owned()));
        };
        if let Some(dir) = file.parent() {
            tokio::fs::create_dir_all(dir).await?;
        }
        let partial = file.with_extension("partial");
        if self.settings().remote.is_linked() {
            // A linked workspace makes nothing itself: its server draws.
            let (server, remote) = self.remote_target().ok_or_else(|| {
                Error::unavailable(
                    "The server this workspace is linked to is not connected on this device.",
                )
            })?;
            let started = Instant::now();
            loop {
                match server.pages(&remote, path, hash).await {
                    Ok(RemotePages::Ready(bytes)) => {
                        tokio::fs::write(&partial, bytes).await?;
                        break;
                    }
                    Ok(RemotePages::Pending(what)) => say(&what),
                    // The file is on its way there, or the server has an older version.
                    Err(Error::Conflict(_)) => say("Waiting for the server to have this file"),
                    Err(Error::NotFound(_)) => {
                        return Err(Error::unavailable(
                            "The server has no pages for this file: the file has not reached it, or it runs an Otake that does not draw pages yet.",
                        ));
                    }
                    Err(e) => return Err(e),
                }
                if started.elapsed() > SERVER_PATIENCE {
                    return Err(Error::unavailable(
                        "The server took too long to draw the pages.",
                    ));
                }
                tokio::time::sleep(ASK_EVERY).await;
            }
        } else {
            if soffice::binary().is_none() {
                // None on this machine: Otake brings its own, once.
                soffice::install(&say).await?;
            }
            say("Drawing the pages");
            soffice::to_pdf(&self.workspace.abs(path)?, &partial).await?;
        }
        tokio::fs::rename(&partial, file).await?;
        Ok(())
    }
}
