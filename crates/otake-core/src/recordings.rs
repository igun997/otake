//! What a workspace does with recordings beyond transcribing them: naming
//! the speakers and writing the minutes of a meeting.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::adapter::SearchMode;
use crate::callvideo::{self, Screen};
use crate::history::{carried, current};
use crate::kind::Kind;
use crate::llm::LlmClient;
use crate::media::Derived;
use crate::minutes;
use crate::remote::Server;
use crate::session::{lock, Event, FileMeta, Session};
use crate::spelling::{self, Correction};
use crate::terms::{self, Term};
use crate::workspace::Entry;
use crate::{diarize, paths, whisper, Error, Result};

/// How much of the rules file the agent is shown.
const HOUSE_RULES_CHARS: usize = 16_000;

/// A picture of a screen, to go into the workspace next to the minutes.
struct Picture {
    /// Index of the screen it shows.
    screen: usize,
    path: String,
    data: Vec<u8>,
}

/// A picture this small is a participant's tile, not something shared.
const SHARED_MIN: (u32, u32) = (480, 270);

/// The part of the frame at `at` (seconds) that is not border, as
/// `w:h:x:y`. A recorded call shows what is shared in a band with the app's
/// near-black background around it (luma 31 in Google Meet; the background
/// of a dark editor starts at about 42). The speaker's tile beside it falls
/// away too: a row or column through a tile is mostly background.
/// `None`: take the whole frame.
async fn shared_area(
    video: &std::path::Path,
    at: &str,
    scratch: &std::path::Path,
) -> Option<String> {
    let listing = scratch.join("crop.txt");
    let _ = tokio::fs::remove_file(&listing).await;
    // The first frames are not judged; the fourth is.
    crate::media::run(
        Command::new("ffmpeg")
            .current_dir(scratch)
            .args(["-v", "error", "-y", "-ss", at, "-i"])
            .arg(video)
            .args(["-frames:v", "4", "-vf"])
            .arg("cropdetect=limit=36:round=2:reset=0,metadata=mode=print:file=crop.txt")
            .args(["-f", "null", "-"]),
    )
    .await
    .ok()?;
    let found = tokio::fs::read_to_string(&listing).await.ok()?;
    let last = |key: &str| {
        found
            .lines()
            .rev()
            .find_map(|line| line.strip_prefix(key)?.trim().parse::<u32>().ok())
    };
    let (w, h) = (last("lavfi.cropdetect.w=")?, last("lavfi.cropdetect.h=")?);
    let (x, y) = (last("lavfi.cropdetect.x=")?, last("lavfi.cropdetect.y=")?);
    (w >= SHARED_MIN.0 && h >= SHARED_MIN.1).then(|| format!("{w}:{h}:{x}:{y}"))
}

/// How often a linked workspace asks its server how the minutes are doing.
const REMOTE_POLL: Duration = Duration::from_secs(5);
/// How long a transcript still in the making is waited for.
const TRANSCRIPT_POLL: Duration = Duration::from_secs(3);
const REMOTE_PATIENCE: Duration = Duration::from_secs(13 * 3600);
/// A long recording on a slow machine takes hours to transcribe.
const TRANSCRIPT_PATIENCE: Duration = Duration::from_secs(12 * 3600);

/// Where the minutes of one recording stand.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MinutesState {
    /// `none`, `running`, `done` or `failed`.
    pub status: String,
    /// What is being done while `running`.
    #[serde(default)]
    pub step: String,
    /// Workspace path of the note once `done`.
    pub note: Option<String>,
    pub error: Option<String>,
}

impl MinutesState {
    fn of(status: &str) -> MinutesState {
        MinutesState {
            status: status.to_owned(),
            step: String::new(),
            note: None,
            error: None,
        }
    }

    fn running(step: &str) -> MinutesState {
        MinutesState {
            step: step.to_owned(),
            ..MinutesState::of("running")
        }
    }
}

/// The part of the server's file metadata a linked workspace reads.
#[derive(Deserialize)]
struct RemoteMeta {
    minutes: Option<MinutesState>,
}

impl Session {
    fn recording(&self, path: &str) -> Result<Entry> {
        let path = paths::normalize_entry(path)?;
        let index = self.index();
        let entry = index
            .entry(&path)
            .ok_or_else(|| Error::not_found(format!("not found: {path}")))?;
        if !matches!(entry.kind, Kind::Audio | Kind::Video) {
            return Err(Error::invalid(format!(
                "{path} is not an audio or video recording"
            )));
        }
        Ok(entry.clone())
    }

    fn derived_of(&self, entry: &Entry) -> Option<Derived> {
        self.sync
            .cached_hash(entry)
            .and_then(|hash| self.derived.get(&hash))
    }

    // ----- speakers ---------------------------------------------------

    /// Name the speakers of a recording: `names` maps `S1`, `S2`, … to a
    /// name, an empty name goes back to `Speaker N`. In a linked workspace
    /// the server, which made the transcript, is told first.
    pub async fn set_speakers(
        &self,
        path: &str,
        names: &BTreeMap<String, String>,
    ) -> Result<FileMeta> {
        let entry = self.recording(path)?;
        let mut derived = self
            .derived_of(&entry)
            .filter(|derived| !derived.speakers.is_empty())
            .ok_or_else(|| {
                Error::invalid(
                    "this recording has no recognized speakers: turn on speaker recognition and process it again",
                )
            })?;
        derived.names = diarize::updated_names(&derived.speakers, &derived.names, names)?;
        if let Some((server, workspace)) = self.remote_target() {
            server.set_speakers(&workspace, &entry.path, names).await?;
        }
        self.derived.put(&derived)?;
        // The names are part of what is searched.
        self.sync.forget_doc(&entry.path);
        self.sync.request();
        self.emit(Event::Meta {
            path: entry.path.clone(),
        });
        self.meta(&entry.path)
    }

    // ----- spelling ---------------------------------------------------

    fn terms_file(&self) -> std::path::PathBuf {
        self.workspace.data_dir().join("terms.json")
    }

    /// The terms of this workspace: names, products and abbreviations as
    /// they are spelled, with the ways speech recognition misheard them.
    pub fn terms(&self) -> Vec<Term> {
        terms::load(&self.terms_file())
    }

    /// Replace the terms of this workspace; returns them as stored.
    pub fn set_terms(&self, given: Vec<Term>) -> Result<Vec<Term>> {
        let tidy = terms::tidy(given)?;
        terms::save(&self.terms_file(), &tidy)?;
        Ok(tidy)
    }

    /// Correct the spelling of a recording's transcript. Every correction
    /// of `replace` is made through the whole text (whole words, whatever
    /// their case) and listed under it. The suggestions it answers, and
    /// those named in `dismiss`, are no longer suggested. With `remember`
    /// the corrections become terms of the workspace, and are made in every
    /// later transcript without asking. In a linked workspace the server,
    /// which made the transcript, is told first.
    pub async fn correct_transcript(
        &self,
        path: &str,
        replace: Vec<Correction>,
        dismiss: &[String],
        remember: bool,
    ) -> Result<FileMeta> {
        let entry = self.recording(path)?;
        let mut derived = self
            .derived_of(&entry)
            .filter(|derived| derived.text.is_some())
            .ok_or_else(|| Error::invalid("this recording has no transcript yet"))?;
        let asked = replace.len();
        let replace = spelling::by_hand(replace);
        if replace.len() != asked {
            return Err(Error::invalid(
                "a correction replaces a word of 2 to 40 characters, once, by a different spelling of one line",
            ));
        }
        if let Some((server, workspace)) = self.remote_target() {
            server
                .correct_transcript(&workspace, &entry.path, &replace, dismiss, remember)
                .await?;
        }
        let text = derived.text.take().unwrap_or_default();
        let (mut text, made) = spelling::apply(&text, &replace);
        text.push_str(&spelling::note(&replace, &made, "a reviewer"));
        derived.text = Some(text);
        derived.suggestions.retain(|suggestion| {
            let named = |word: &str| word.trim().eq_ignore_ascii_case(&suggestion.heard);
            !replace.iter().any(|correction| named(&correction.heard))
                && !dismiss.iter().any(|word| named(word))
        });
        if remember && !replace.is_empty() {
            let mut known = self.terms();
            for correction in &replace {
                terms::remember(&mut known, &correction.heard, &correction.meant);
            }
            self.set_terms(known)?;
        }
        self.derived.put(&derived)?;
        // The spelling is part of what is searched.
        self.sync.forget_doc(&entry.path);
        self.sync.request();
        self.emit(Event::Meta {
            path: entry.path.clone(),
        });
        self.meta(&entry.path)
    }

    // ----- minutes ----------------------------------------------------

    /// The text of the file a setting names, at most `cap` characters of it; `None` when the
    /// setting is empty. A Word, PowerPoint or Excel file is read as Markdown.
    async fn text_named_by(&self, path: &str, cap: usize) -> Result<Option<String>> {
        if path.is_empty() {
            return Ok(None);
        }
        let abs = self.workspace.abs(path)?;
        if !abs.is_file() {
            return Err(Error::not_found(format!("{path} is not in the workspace")));
        }
        let text = if Kind::of(path) == Kind::Note {
            self.workspace.read_text(path)?
        } else {
            crate::media::document_text(&abs).await?
        };
        Ok(Some(text.chars().take(cap).collect()))
    }

    /// The rules this workspace keeps its documents by, when it has any.
    pub async fn house_rules(&self) -> Result<Option<String>> {
        let file = self.settings().rules.file;
        self.text_named_by(&file, HOUSE_RULES_CHARS)
            .await
            .map_err(|e| Error::unavailable(format!("the documentation rules cannot be read: {e}")))
    }

    /// The documents of the workspace closest to the `topics` of a meeting, for its minutes to
    /// link to: what several topics lead to comes first. Recordings and pictures are left
    /// out, and so are `not` (the recording and the note themselves) and the files the
    /// settings name as the example and the rules. Empty when search is not available.
    async fn related_documents(&self, topics: &[String], not: &[&String]) -> Vec<String> {
        const TOPICS: usize = 8;
        const PER_TOPIC: usize = 3;
        const MOST: usize = 10;
        let settings = self.settings();
        let skipped = [&settings.minutes.example, &settings.rules.file];
        // By path: how many topics led to it, and when it was first found.
        let mut found: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        for topic in topics.iter().take(TOPICS) {
            let Ok(answer) = self.search(topic, SearchMode::Hybrid, 10).await else {
                continue;
            };
            let documents = answer.hits.into_iter().filter(|hit| {
                !matches!(hit.kind, Kind::Audio | Kind::Video | Kind::Image)
                    && !not.contains(&&hit.path)
                    && !skipped.contains(&&hit.path)
            });
            for hit in documents.take(PER_TOPIC) {
                let order = found.len();
                found.entry(hit.path).or_insert((0, order)).0 += 1;
            }
        }
        let mut ranked: Vec<(String, (usize, usize))> = found.into_iter().collect();
        ranked.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then(a.1 .1.cmp(&b.1 .1)));
        ranked
            .into_iter()
            .take(MOST)
            .map(|(path, _)| path)
            .collect()
    }

    /// Where the minutes note of a recording goes.
    fn minutes_path(&self, recording: &str) -> Result<String> {
        let folder = self.settings().minutes.folder;
        let stem = paths::stem(paths::name(recording));
        paths::normalize_entry(&paths::join(&folder, &format!("{stem} - Minutes.md")))
    }

    pub(crate) fn minutes_state(&self, entry: &Entry) -> Option<MinutesState> {
        if !matches!(entry.kind, Kind::Audio | Kind::Video) {
            return None;
        }
        if let Some(state) = lock(&self.minutes).get(&entry.path) {
            // A note removed since is no longer "done".
            let gone = state
                .note
                .as_ref()
                .is_some_and(|note| !self.workspace.exists(note));
            if !gone {
                return Some(state.clone());
            }
        }
        let note = self
            .minutes_path(&entry.path)
            .ok()
            .filter(|note| self.workspace.exists(note));
        Some(match note {
            Some(note) => MinutesState {
                note: Some(note),
                ..MinutesState::of("done")
            },
            None => MinutesState::of("none"),
        })
    }

    fn set_minutes(&self, path: &str, state: MinutesState) {
        let mut states = lock(&self.minutes);
        if states.get(path) == Some(&state) {
            return;
        }
        states.insert(path.to_owned(), state);
        drop(states);
        self.emit(Event::Meta {
            path: path.to_owned(),
        });
    }

    /// Start writing the minutes in the background; `meta` tells how it goes.
    pub fn start_minutes(self: &Arc<Self>, path: &str) -> Result<()> {
        let entry = self.claim_minutes(path)?;
        let session = self.clone();
        let by = current();
        tokio::spawn(async move {
            let _ = carried(by, session.run_minutes(entry)).await;
        });
        Ok(())
    }

    /// Write the minutes of a recording and return the note's path.
    pub async fn minutes(&self, path: &str) -> Result<String> {
        let entry = self.claim_minutes(path)?;
        self.run_minutes(entry).await
    }

    /// Check that minutes can be written for `path` and mark them running,
    /// so that a second request for the same recording is refused.
    fn claim_minutes(&self, path: &str) -> Result<Entry> {
        let entry = self.recording(path)?;
        if self.remote_target().is_none() && !self.settings().llm.effective().usable() {
            return Err(Error::unavailable(
                "writing minutes needs a chat model: set one in Settings, Models",
            ));
        }
        let mut states = lock(&self.minutes);
        if states
            .get(&entry.path)
            .is_some_and(|state| state.status == "running")
        {
            return Err(Error::conflict(
                "the minutes of this recording are already being written",
            ));
        }
        states.insert(entry.path.clone(), MinutesState::running("Starting"));
        drop(states);
        self.emit(Event::Meta {
            path: entry.path.clone(),
        });
        Ok(entry)
    }

    async fn run_minutes(&self, entry: Entry) -> Result<String> {
        let path = entry.path.clone();
        let outcome = match self.remote_target() {
            Some((server, workspace)) => self.minutes_on_server(&server, &workspace, &path).await,
            None => self.write_minutes(&entry).await,
        };
        match &outcome {
            Ok(note) => self.set_minutes(
                &path,
                MinutesState {
                    note: Some(note.clone()),
                    ..MinutesState::of("done")
                },
            ),
            Err(e) => self.set_minutes(
                &path,
                MinutesState {
                    error: Some(e.to_string()),
                    ..MinutesState::of("failed")
                },
            ),
        }
        outcome
    }

    /// The transcript of a recording, made now when it does not exist yet.
    async fn transcript(&self, entry: &Entry) -> Result<Derived> {
        let step = |text: &str| self.set_minutes(&entry.path, MinutesState::running(text));
        let started = tokio::time::Instant::now();
        let mut asked = false;
        loop {
            if self.is_closed() {
                return Err(Error::unavailable("the workspace was closed"));
            }
            if self.sync.job_status(&entry.path).is_none() {
                match self.derived_of(entry) {
                    Some(derived) if derived.text.is_some() => return Ok(derived),
                    Some(derived) if asked => {
                        return Err(Error::unavailable(format!(
                            "the recording could not be transcribed: {}",
                            derived.error.unwrap_or_default()
                        )))
                    }
                    _ if started.elapsed() > TRANSCRIPT_PATIENCE => {
                        return Err(Error::unavailable(
                            "the recording was not transcribed in time",
                        ))
                    }
                    // Through the queue, so it never runs twice at once.
                    _ => self.sync.enqueue(&entry.path, true),
                }
                asked = true;
            }
            step("Transcribing the recording");
            tokio::time::sleep(TRANSCRIPT_POLL).await;
        }
    }

    async fn write_minutes(&self, entry: &Entry) -> Result<String> {
        let llm = self.settings().llm.effective();
        let client = LlmClient::new(&llm.base_url, &llm.api_key)?;
        let derived = self.transcript(entry).await?;
        let transcript = derived
            .rendered()
            .ok_or_else(|| Error::internal("the transcript is empty"))?;
        let speakers = diarize::views(&derived.speakers, &derived.names);
        let step = |text: &str| self.set_minutes(&entry.path, MinutesState::running(text));
        // Without ffprobe the minutes go by the transcript's last timestamp.
        let length_secs = crate::media::duration_secs(&self.workspace.abs(&entry.path)?)
            .await
            .ok()
            .map(|seconds| seconds.round() as u64);
        let screens = self
            .screens_of(entry, &client, &llm.model, length_secs, &step)
            .await;
        let terms: Vec<String> = self.terms().into_iter().map(|term| term.term).collect();
        let example = self
            .text_named_by(&self.settings().minutes.example, minutes::EXAMPLE_CHARS)
            .await
            .map_err(|e| Error::unavailable(format!("the example minutes cannot be read: {e}")))?;
        let request = minutes::Request {
            transcript: &transcript,
            recording: &entry.path,
            recorded_ms: entry.mtime,
            length_secs,
            speakers: &speakers,
            named_on_screen: derived
                .model
                .as_deref()
                .is_some_and(|model| model.contains(crate::media::NAMES_FROM_VIDEO)),
            screens: &screens,
            language: &llm.language,
            example: example.as_deref(),
            terms: &terms,
        };
        let note = minutes::write(&client, &llm.model, &request, &step).await?;

        let note_path = self.minutes_path(&entry.path)?;
        let pictures_dir = paths::normalize_entry(&paths::join(
            &self.settings().attachments.folder,
            paths::stem(paths::name(&note_path)),
        ))?;
        let asked = minutes::screens_asked(&note, screens.len());
        let pictures = if asked.is_empty() {
            Vec::new()
        } else {
            step("Taking pictures of the screens");
            self.pictures(entry, &pictures_dir, &screens, &asked).await
        };
        let placed: BTreeMap<usize, String> = pictures
            .iter()
            .map(|picture| (picture.screen, picture.path.clone()))
            .collect();
        let note = minutes::with_pictures(&note, &placed);
        let related = self
            .related_documents(&minutes::topics_asked(&note), &[&entry.path, &note_path])
            .await;
        let note = minutes::with_related(&note, &related);
        // Pictures of an earlier run that these minutes no longer show.
        let stale: Vec<String> = self
            .files_under(&pictures_dir)
            .into_iter()
            .filter(|path| {
                let name = paths::name(path);
                name.starts_with("screen-")
                    && name.ends_with(".jpg")
                    && !placed.values().any(|kept| kept == path)
            })
            .collect();

        let folder = paths::parent(&note_path);
        if !folder.is_empty() {
            self.workspace.create_dir(folder)?;
        }
        if !pictures.is_empty() {
            self.workspace.create_dir(&pictures_dir)?;
        }
        let mut touched = vec![note_path.clone()];
        touched.extend(placed.values().cloned());
        touched.extend(stale.iter().cloned());
        let by = current();
        let _writing = self.writes.lock().await;
        let _intents = self.intend_all(&touched, by);
        for picture in &pictures {
            self.workspace.write_bytes(&picture.path, &picture.data)?;
        }
        for old in &stale {
            self.workspace.trash(old)?;
        }
        self.workspace.write_text(&note_path, &note)?;
        self.rescan(touched).await?;
        Ok(note_path)
    }

    /// What a video recording shared on screen, from the look taken when it
    /// was transcribed or from a look now. Nothing for audio, and nothing
    /// when the video cannot be read: the minutes are still worth writing.
    async fn screens_of(
        &self,
        entry: &Entry,
        client: &LlmClient,
        model: &str,
        length_secs: Option<u64>,
        step: &(dyn Fn(&str) + Send + Sync),
    ) -> Vec<Screen> {
        if entry.kind != Kind::Video || !crate::media::ffmpeg_available() {
            return Vec::new();
        }
        let (Some(length_secs), Some(hash)) = (length_secs, self.sync.cached_hash(entry)) else {
            return Vec::new();
        };
        let kept =
            crate::media::watched_file(&self.workspace.data_dir().join("transcripts"), &hash);
        let shots = match callvideo::kept(&kept).await {
            Some(shots) => shots,
            None => {
                step("Looking at what was shared on screen");
                let watched = match self.workspace.abs(&entry.path) {
                    Ok(video) => {
                        callvideo::watch(&video, length_secs as f64, client, model, &|_| {}).await
                    }
                    Err(e) => Err(e),
                };
                match watched {
                    Ok(shots) => {
                        if let Err(e) = callvideo::keep(&kept, &shots).await {
                            tracing::warn!("could not keep what {} shows: {e}", entry.path);
                        }
                        shots
                    }
                    Err(e) => {
                        tracing::warn!("the screens of {} were not read: {e}", entry.path);
                        return Vec::new();
                    }
                }
            }
        };
        callvideo::screens(&shots, length_secs * 1000)
    }

    /// A picture of each of the `asked` screens, named by its time in the
    /// recording. A screen whose frame cannot be taken gets none.
    async fn pictures(
        &self,
        entry: &Entry,
        dir: &str,
        screens: &[Screen],
        asked: &[usize],
    ) -> Vec<Picture> {
        let mut pictures = Vec::new();
        let (Ok(video), Ok(scratch)) = (self.workspace.abs(&entry.path), tempfile::tempdir())
        else {
            return pictures;
        };
        for &index in asked {
            let at_ms = screens[index].at_ms;
            let name = format!("screen-{}.jpg", whisper::clock(at_ms).replace(':', "-"));
            let file = scratch.path().join(&name);
            let at = format!("{:.3}", at_ms as f64 / 1000.0);
            let filter = match shared_area(&video, &at, scratch.path()).await {
                Some(area) => format!("crop={area},scale='min(1600,iw)':-2"),
                None => "scale='min(1600,iw)':-2".to_owned(),
            };
            let taken = crate::media::run(
                Command::new("ffmpeg")
                    .args(["-v", "error", "-y", "-ss", &at, "-i"])
                    .arg(&video)
                    .args(["-frames:v", "1", "-vf", &filter])
                    .args(["-q:v", "3"])
                    .arg(&file),
            )
            .await;
            match (taken, tokio::fs::read(&file).await) {
                (Ok(_), Ok(data)) if !data.is_empty() => pictures.push(Picture {
                    screen: index,
                    path: paths::join(dir, &name),
                    data,
                }),
                (Err(e), _) => tracing::warn!("no picture of {} at {name}: {e}", entry.path),
                _ => tracing::warn!("no picture of {} at {name}", entry.path),
            }
        }
        pictures
    }

    /// A linked workspace has the server write the minutes: it holds the
    /// transcript and the model. The note arrives through the sync.
    async fn minutes_on_server(
        &self,
        server: &Server,
        workspace: &str,
        path: &str,
    ) -> Result<String> {
        let step = |text: &str| self.set_minutes(path, MinutesState::running(text));
        step("Sending the recording to the server");
        self.remote_sync_now();
        // The server can only write minutes of a recording it has.
        let started = tokio::time::Instant::now();
        loop {
            match server.request_minutes(workspace, path).await {
                Ok(()) => break,
                Err(Error::NotFound(_)) if started.elapsed() < REMOTE_PATIENCE => {
                    tokio::time::sleep(REMOTE_POLL).await;
                }
                // Already being written there: follow that one.
                Err(Error::Conflict(_)) => break,
                Err(e) => return Err(e),
            }
            if self.is_closed() {
                return Err(Error::unavailable("the workspace was closed"));
            }
        }
        loop {
            tokio::time::sleep(REMOTE_POLL).await;
            if self.is_closed() {
                return Err(Error::unavailable("the workspace was closed"));
            }
            if started.elapsed() > REMOTE_PATIENCE {
                return Err(Error::unavailable(
                    "the server did not finish the minutes in time",
                ));
            }
            let state = match remote_minutes(server, workspace, path).await {
                Ok(state) => state,
                // A network blip is not the end of the minutes.
                Err(Error::Unavailable(_)) => continue,
                Err(e) => return Err(e),
            };
            match state.status.as_str() {
                "done" => {
                    self.remote_sync_now();
                    return state
                        .note
                        .ok_or_else(|| Error::internal("the server did not name the note"));
                }
                "failed" => {
                    return Err(Error::unavailable(format!(
                        "the server could not write the minutes: {}",
                        state.error.unwrap_or_default()
                    )))
                }
                _ if state.step.is_empty() => step("The server is writing the minutes"),
                _ => step(&format!("On the server: {}", state.step)),
            }
        }
    }
}

/// `GET meta` of a file on the server, for the state of its minutes.
async fn remote_minutes(server: &Server, workspace: &str, path: &str) -> Result<MinutesState> {
    let unreachable =
        |e: reqwest::Error| Error::unavailable(format!("the server did not answer: {e}"));
    let url = format!(
        "{}/api/w/{workspace}/meta",
        server.url.trim().trim_end_matches('/')
    );
    let response = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| Error::internal(e.to_string()))?
        .get(url)
        .query(&[("path", path)])
        .bearer_auth(&server.token)
        .send()
        .await
        .map_err(unreachable)?;
    if !response.status().is_success() {
        return Err(Error::unavailable(format!(
            "the server answered {}",
            response.status()
        )));
    }
    let meta: RemoteMeta = response.json().await.map_err(unreachable)?;
    Ok(meta.minutes.unwrap_or_else(|| MinutesState::of("none")))
}
