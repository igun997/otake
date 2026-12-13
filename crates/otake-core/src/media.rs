//! Turning non-text files into indexable text: PDF, Word and PowerPoint text
//! extraction, and descriptions or transcripts of images, audio and video from a multimodal
//! model. Results are cached by content hash, so a file is processed once
//! however often it is moved or renamed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::callvideo::{self, Shot};
use crate::diarize::{self, SpeakerInfo};
use crate::kind::Kind;
use crate::llm::{LlmClient, Part};
use crate::settings::{LlmSettings, SttMode, SttSettings, VideoStrategy};
use crate::spelling::Suggestion;
use crate::terms::{self, Term};
use crate::{office, paths, spelling, whisper, Error, Result};

const MAX_TEXT_CHARS: usize = 1_500_000;
/// How long a PDF or Office file may take to yield its text.
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(180);
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(900);
/// Bitrate of audio converted for the model (mono, 16 kHz).
const AUDIO_KBPS: u64 = 48;
/// Longest piece of a recording sent to a transcription endpoint at once.
const REMOTE_CHUNK_SECS: u64 = 1200;
/// How much of a transcript a summary prompt carries.
const SUMMARY_INPUT_CHARS: usize = 60_000;
/// A transcript longer than that is read in this many stretches, spread from
/// its beginning to its end.
const SUMMARY_STRETCHES: usize = 6;
/// In the `model` of a recording whose speakers carry the names its video
/// showed.
pub(crate) const NAMES_FROM_VIDEO: &str = "names from the video";

/// Text derived from one file's content.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Derived {
    pub hash: String,
    pub kind: Kind,
    /// Speaker labels in it are placeholders: read it through [`Derived::rendered`].
    pub text: Option<String>,
    pub error: Option<String>,
    pub model: Option<String>,
    /// [`crate::settings::Settings::media_signature`] at processing time (`""` for extracted text).
    pub config: String,
    pub processed_at: i64,
    /// The voices told apart in a recording, first to speak first.
    #[serde(default)]
    pub speakers: Vec<SpeakerInfo>,
    /// Names people gave to those voices, by speaker id.
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    /// Spellings the chat model proposed but was not sure of, for a person
    /// to accept, change or dismiss.
    #[serde(default)]
    pub suggestions: Vec<Suggestion>,
}

impl Derived {
    /// The text as a reader sees it: speaker placeholders replaced by names.
    pub fn rendered(&self) -> Option<String> {
        self.text
            .as_deref()
            .map(|text| diarize::render(text, &self.speakers, &self.names))
    }
}

/// `<workspace>/.otake/derived/<hash>.json`.
#[derive(Debug, Clone)]
pub struct DerivedStore {
    dir: PathBuf,
}

impl DerivedStore {
    pub fn new(data_dir: &Path) -> DerivedStore {
        DerivedStore {
            dir: data_dir.join("derived"),
        }
    }

    pub fn get(&self, hash: &str) -> Option<Derived> {
        let bytes = std::fs::read(self.dir.join(format!("{hash}.json"))).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn put(&self, derived: &Derived) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(format!("{}.json", derived.hash));
        let tmp = path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec(derived).map_err(|e| Error::internal(e.to_string()))?,
        )?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }
}

/// SHA-256 of a file, read in chunks off the async runtime.
pub async fn file_hash(path: &Path) -> Result<String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<String> {
        use sha2::Digest;
        use std::io::Read;
        let mut file = std::fs::File::open(&path)?;
        let mut hasher = sha2::Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(crate::hex(&hasher.finalize()))
    })
    .await
    .map_err(|e| Error::internal(e.to_string()))?
}

fn cap_text(mut text: String) -> String {
    if text.len() > MAX_TEXT_CHARS {
        let mut end = MAX_TEXT_CHARS;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// The text of a PDF that the extractor reads in one go, or `None` when it gives up on it.
/// It gives up on a whole file by panicking, over one page it cannot read.
fn pdf_whole(bytes: &[u8]) -> Option<String> {
    std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(bytes))
        .ok()?
        .ok()
}

/// The drawing instructions of a page without its inline images (`BI ... ID <bytes> EI`),
/// or `None` when it has none or one does not end. The parser behind the extractor stops at
/// an inline image, which costs the page its text although the image holds none.
fn without_inline_images(content: &[u8]) -> Option<Vec<u8>> {
    let blank = |byte: Option<&u8>| byte.is_none_or(u8::is_ascii_whitespace);
    // Where `word` stands as an operator of its own at or after `from`.
    let operator = |word: &[u8], from: usize| {
        (from..content.len().saturating_sub(word.len() - 1)).find(|&at| {
            &content[at..at + word.len()] == word
                && blank(at.checked_sub(1).and_then(|before| content.get(before)))
                && blank(content.get(at + word.len()))
        })
    };
    let mut kept = Vec::with_capacity(content.len());
    let mut from = 0;
    while let Some(start) = operator(b"BI", from) {
        let data = operator(b"ID", start + 2)?;
        let end = operator(b"EI", data + 2)?;
        kept.extend_from_slice(&content[from..start]);
        from = end + 2;
    }
    if from == 0 {
        return None;
    }
    kept.extend_from_slice(&content[from..]);
    Some(kept)
}

/// The text of a PDF taken page by page: what is left to do for a file the extractor cannot
/// read in one go. A page that stops it is read again without its inline images; one that
/// still cannot be read is named in the text and the others are kept.
fn pdf_by_pages(bytes: &[u8]) -> Result<String> {
    let failed =
        |e: &dyn std::fmt::Display| Error::invalid(format!("PDF text extraction failed: {e}"));
    let mut document = pdf_extract::Document::load_mem(bytes).map_err(|e| failed(&e))?;
    if document.is_encrypted() {
        document.decrypt("").map_err(|e| failed(&e))?;
    }
    let pages = document.get_pages();
    let page_text = |document: &pdf_extract::Document, number: u32| {
        let mut text = String::new();
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut output = pdf_extract::PlainTextOutput::new(&mut text);
            pdf_extract::output_doc_page(document, &mut output, number)
        }));
        matches!(read, Ok(Ok(()))).then_some(text)
    };
    let (mut text, mut read) = (String::new(), 0);
    for (&number, &id) in &pages {
        let mut page = page_text(&document, number);
        if page.is_none() {
            let cleaned = document
                .get_page_content(id)
                .ok()
                .and_then(|content| without_inline_images(&content));
            if let Some(cleaned) = cleaned {
                // One new stream in place of however many the page had.
                let stream = document.add_object(pdf_extract::Stream::new(
                    pdf_extract::Dictionary::new(),
                    cleaned,
                ));
                let dictionary = document
                    .get_object_mut(id)
                    .and_then(pdf_extract::Object::as_dict_mut);
                if let Ok(dictionary) = dictionary {
                    dictionary.set("Contents", stream);
                    page = page_text(&document, number);
                }
            }
        }
        match page {
            Some(page) => {
                text.push_str(&page);
                read += 1;
            }
            None => text.push_str(&format!("\n\n[Page {number} could not be read.]\n\n")),
        }
    }
    if read == 0 {
        return Err(Error::invalid(
            "PDF text extraction failed: the file could not be parsed",
        ));
    }
    Ok(text)
}

/// Which reader of PDFs and documents made a reading; it is kept with the reading. Raise it
/// when the reader learns to read files it failed on: a failure an earlier reader left is
/// then tried once more.
pub const TEXT_READER: &str = "2";

/// The text layer of a PDF. A scanned PDF has none and yields an error.
pub async fn pdf_text(path: &Path) -> Result<String> {
    let path = path.to_path_buf();
    let task = tokio::task::spawn_blocking(move || -> Result<String> {
        let bytes = std::fs::read(&path)?;
        match pdf_whole(&bytes) {
            Some(text) => Ok(text),
            None => pdf_by_pages(&bytes),
        }
    });
    let text = match tokio::time::timeout(EXTRACT_TIMEOUT, task).await {
        Err(_) => return Err(Error::invalid("PDF text extraction timed out")),
        // The extractor panics on some malformed files; the task boundary contains it.
        Ok(Err(_)) => {
            return Err(Error::invalid(
                "PDF text extraction failed: the file could not be parsed",
            ))
        }
        Ok(Ok(result)) => result?,
    };
    let text = cap_text(text.replace('\0', "").trim().to_string());
    if text.is_empty() {
        return Err(Error::invalid(
            "the PDF has no text layer (scanned document?)",
        ));
    }
    Ok(text)
}

/// The text of a Word, PowerPoint or Excel file, or of a CSV or plain text file, as
/// Markdown. A file with no text is an error.
pub async fn document_text(path: &Path) -> Result<String> {
    let path = path.to_path_buf();
    let task = tokio::task::spawn_blocking(move || -> Result<String> {
        use std::io::Read;
        let extension = path
            .extension()
            .map(|ext| ext.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let file = std::fs::File::open(&path)?;
        match extension.as_str() {
            "txt" | "csv" | "tsv" => {
                let mut bytes = Vec::new();
                file.take(office::MAX_PLAIN_BYTES).read_to_end(&mut bytes)?;
                let text = String::from_utf8_lossy(&bytes);
                Ok(if extension == "txt" {
                    office::plain(&text)
                } else {
                    office::csv(&text)
                })
            }
            // The file is read through the ZIP index: only its text parts are read.
            "pptx" => office::pptx(std::io::BufReader::new(file), office::LIMITS),
            "xlsx" | "xlsm" => office::xlsx(std::io::BufReader::new(file), office::LIMITS),
            _ => office::docx(std::io::BufReader::new(file), office::LIMITS),
        }
    });
    let text = match tokio::time::timeout(EXTRACT_TIMEOUT, task).await {
        Err(_) => return Err(Error::invalid("reading the text of the document timed out")),
        // The reader panics on some malformed files; the task boundary contains it.
        Ok(Err(_)) => {
            return Err(Error::invalid(
                "text extraction failed: the file could not be parsed",
            ))
        }
        Ok(Ok(result)) => result?,
    };
    let text = cap_text(text.trim().to_string());
    if text.is_empty() {
        return Err(Error::invalid("the document has no text"));
    }
    Ok(text)
}

/// Whether `ffmpeg` and `ffprobe` can be run; checked once.
pub fn ffmpeg_available() -> bool {
    static AVAILABLE: LazyLock<bool> = LazyLock::new(|| {
        ["ffmpeg", "ffprobe"].iter().all(|tool| {
            std::process::Command::new(tool)
                .arg("-version")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
    });
    *AVAILABLE
}

fn need_ffmpeg(why: &str) -> Result<()> {
    if ffmpeg_available() {
        Ok(())
    } else {
        Err(Error::unavailable(format!(
            "{why} needs ffmpeg and ffprobe on the server's PATH"
        )))
    }
}

pub(crate) async fn run(command: &mut Command) -> Result<Vec<u8>> {
    command
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(FFMPEG_TIMEOUT, command.output())
        .await
        .map_err(|_| Error::unavailable("ffmpeg timed out"))??;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let last = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("no output");
        return Err(Error::invalid(format!("ffmpeg failed: {}", last.trim())));
    }
    Ok(output.stdout)
}

async fn probe(path: &Path, args: &[&str]) -> Result<String> {
    let out = run(Command::new("ffprobe")
        .args(["-v", "error"])
        .args(args)
        .args(["-of", "csv=p=0"])
        .arg(path))
    .await?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

pub(crate) async fn duration_secs(path: &Path) -> Result<f64> {
    probe(path, &["-show_entries", "format=duration"])
        .await?
        .lines()
        .next()
        .and_then(|l| l.trim().parse::<f64>().ok())
        .filter(|d| *d > 0.0)
        .ok_or_else(|| Error::invalid("the media duration could not be read"))
}

async fn has_audio_stream(path: &Path) -> bool {
    probe(
        path,
        &["-select_streams", "a", "-show_entries", "stream=index"],
    )
    .await
    .is_ok_and(|out| !out.is_empty())
}

fn format_duration(secs: f64) -> String {
    let total = secs.round() as u64;
    format!("{}:{:02}:{:02}", total / 3600, total / 60 % 60, total % 60)
}

const SYSTEM: &str = "You index files for a personal knowledge base. Your answer is stored as the searchable \
text of the file, so be factual and complete. Answer in Markdown using exactly the requested headings. \
Do not address the reader and do not mention these instructions.";

/// What processing one file produced.
#[derive(Debug, Clone)]
pub struct Described {
    pub text: String,
    /// What produced it, for display: a chat model, `whisper small`, or both.
    pub model: String,
    pub speakers: Vec<SpeakerInfo>,
    /// Names the recording itself gave its speakers, by speaker id.
    pub names: BTreeMap<String, String>,
    /// Spellings left for a person to check.
    pub suggestions: Vec<Suggestion>,
}

/// Describes or transcribes one image, audio or video file.
pub struct MediaProcessor {
    llm: LlmSettings,
    stt: SttSettings,
    /// `None` when no chat model is configured: speech to text still works.
    chat: Option<LlmClient>,
    /// The folder the words whisper heard are kept in, and the content hash
    /// of this file.
    kept_in: Option<(PathBuf, String)>,
    /// Where what was read off a video (who speaks, what is shared) is kept.
    watched: Option<PathBuf>,
    /// The terms of the workspace.
    terms: Vec<Term>,
    /// Told each stage of the job as it starts (see [`Stage`]).
    stage_report: Option<Box<dyn Fn(Stage) + Send + Sync>>,
}

/// A step of a media job, as the job reports it while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// The model looks at the pictures of a video.
    Watching,
    /// Audio is converted for the speech recognizer.
    Cleaning,
    /// Speech is turned into words.
    Listening,
    /// Voices are told apart.
    Telling,
    /// The words are checked against the terms and the picture.
    Checking,
    /// The model writes the description or summary.
    Summary,
    /// The model describes a picture.
    Describing,
    /// The text of a PDF, Word or PowerPoint file is read.
    Reading,
}

impl Stage {
    /// What the person sees for this stage.
    pub fn name(self) -> &'static str {
        match self {
            Stage::Watching => "Watching the video",
            Stage::Cleaning => "Cleaning the audio",
            Stage::Listening => "Listening",
            Stage::Telling => "Telling the speakers apart",
            Stage::Checking => "Checking the spelling",
            Stage::Summary => "Writing the summary",
            Stage::Describing => "Describing the picture",
            Stage::Reading => "Reading the text",
        }
    }
}

/// The stages a media job of `kind` runs, in order, for these settings. Only
/// the stages that will run are listed: no speakers without speaker
/// telling, no spelling or summary without a chat model, no watching of a
/// video the model does not look at.
pub(crate) async fn planned_stages(
    kind: Kind,
    path: &Path,
    llm: &LlmSettings,
    stt: &SttSettings,
) -> Vec<Stage> {
    let chat = llm.usable();
    let speech = stt.mode != SttMode::Chat;
    let local_speakers = stt.mode == SttMode::Local && stt.speakers;
    let mut stages = Vec::new();
    match kind {
        Kind::Image => stages.push(Stage::Describing),
        Kind::Pdf | Kind::Document => stages.push(Stage::Reading),
        Kind::Audio if !speech => stages.push(Stage::Listening),
        Kind::Audio => {
            stages.extend([Stage::Cleaning, Stage::Listening]);
            if local_speakers {
                stages.push(Stage::Telling);
            }
            if chat {
                stages.extend([Stage::Checking, Stage::Summary]);
            }
        }
        Kind::Video => match llm.video_strategy {
            VideoStrategy::VideoUrl => {
                if chat {
                    stages.push(Stage::Watching);
                }
            }
            VideoStrategy::Frames => {
                if chat {
                    stages.push(Stage::Watching);
                }
                if speech && has_audio_stream(path).await {
                    stages.push(Stage::Listening);
                    if local_speakers {
                        stages.push(Stage::Telling);
                    }
                    if chat {
                        stages.push(Stage::Checking);
                    }
                }
                if chat {
                    stages.push(Stage::Summary);
                }
            }
        },
        _ => {}
    }
    stages
}

/// Audio ready to be sent: the bytes, their container, and how much of the
/// recording they cover.
struct PreparedAudio {
    data: Vec<u8>,
    format: String,
    truncated_at: Option<f64>,
}

/// The speech of a recording as text.
struct Spoken {
    /// Paragraphs starting with `[hh:mm:ss]`, with speaker placeholders when
    /// the voices were told apart.
    text: String,
    model: String,
    speakers: Vec<SpeakerInfo>,
    /// Names read off the recording, by speaker id.
    names: BTreeMap<String, String>,
    /// A Markdown remark for the reader about what could not be done.
    note: String,
}

fn audio_mime(format: &str) -> &'static str {
    match format {
        "mp3" | "mpeg" | "mpga" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" | "mp4" => "audio/mp4",
        "ogg" | "oga" => "audio/ogg",
        "flac" => "audio/flac",
        "webm" => "audio/webm",
        _ => "application/octet-stream",
    }
}

fn no_chat_model() -> Error {
    Error::unavailable("no chat model is configured: set its endpoint, key and model in Settings")
}

/// What a summary prompt reads of a transcript: all of it when it fits in
/// `max` bytes, else `stretches` pieces of it spread evenly from the
/// beginning to the end, so that a long recording is not summarised from its
/// first hour alone. Pieces start and end at paragraph breaks where the
/// transcript has them.
fn spread(text: &str, max: usize, stretches: usize) -> Vec<&str> {
    if text.len() <= max || stretches < 2 {
        let mut end = text.len().min(max);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        return vec![&text[..end]];
    }
    let size = max / stretches;
    let step = (text.len() - size) / (stretches - 1);
    (0..stretches)
        .filter_map(|index| {
            // The last piece ends where the text ends.
            let last = index + 1 == stretches;
            let mut start = if last {
                text.len() - size
            } else {
                index * step
            };
            while !text.is_char_boundary(start) {
                start += 1;
            }
            let mut end = if last { text.len() } else { start + size };
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            let piece = &text[start..end];
            // A piece that begins or ends inside a paragraph loses that
            // half paragraph, unless it is the only one it has.
            let piece = match piece.find("\n\n") {
                Some(first) if start > 0 => &piece[first + 2..],
                _ => piece,
            };
            let piece = match piece.rfind("\n\n") {
                Some(last) if end < text.len() => &piece[..last],
                _ => piece,
            };
            (!piece.trim().is_empty()).then_some(piece)
        })
        .collect()
}

/// The transcript part of a summary prompt and the sentence that says what
/// it is.
fn summary_input(readable: &str) -> (&'static str, String) {
    let pieces = spread(readable, SUMMARY_INPUT_CHARS, SUMMARY_STRETCHES);
    if pieces.len() == 1 {
        return ("", pieces[0].to_owned());
    }
    (
        " The recording is long: what follows are stretches of its transcript, spread evenly from \
         its beginning to its end. Describe the recording as a whole from them.",
        pieces.join("\n\n[...]\n\n"),
    )
}

impl MediaProcessor {
    /// `llm` and `stt` must already be the effective settings.
    pub fn new(llm: LlmSettings, stt: SttSettings) -> MediaProcessor {
        let chat = llm
            .usable()
            .then(|| LlmClient::new(&llm.base_url, &llm.api_key).ok())
            .flatten();
        MediaProcessor {
            llm,
            stt,
            chat,
            kept_in: None,
            watched: None,
            terms: Vec::new(),
            stage_report: None,
        }
    }

    /// Be told each stage as the job reaches it. Stages the job does not run are never reported.
    pub fn reporting_stages(
        mut self,
        report: impl Fn(Stage) + Send + Sync + 'static,
    ) -> MediaProcessor {
        self.stage_report = Some(Box::new(report));
        self
    }

    fn stage(&self, stage: Stage) {
        if let Some(report) = &self.stage_report {
            report(stage);
        }
    }

    /// Keep what whisper hears in `dir`, under the file's content hash.
    /// Hours of transcription are then not repeated when only what is made
    /// of the words changes: the speakers, the summary.
    pub fn keeping_transcripts(mut self, dir: &Path, content_hash: &str) -> MediaProcessor {
        self.kept_in = Some((dir.to_owned(), content_hash.to_owned()));
        self.watched = Some(watched_file(dir, content_hash));
        self
    }

    /// Spell by the terms of the workspace: whisper is told them, the chat
    /// model checks against them, and the ways they were misheard before
    /// are corrected.
    pub fn knowing(mut self, terms: Vec<Term>) -> MediaProcessor {
        self.terms = terms;
        self
    }

    /// The words of `path` as whisper hears them when told `terms`, from an
    /// earlier run when there was one with the same model, options and terms.
    async fn heard(
        &self,
        path: &Path,
        terms: &str,
        progress: &(dyn Fn(u8) + Send + Sync),
    ) -> Result<whisper::Transcript> {
        let stt = &self.stt;
        let kept = self.kept_in.as_ref().map(|(dir, content_hash)| {
            // The number is the way a recording is prepared for whisper: 2
            // keeps the band of speech only and how sure whisper is of each
            // segment.
            let mut how = format!("{}|{}|{}|2", stt.local.model, stt.language, stt.vad);
            if !terms.is_empty() {
                how.push('|');
                how.push_str(terms);
            }
            let how = &crate::sha256_hex(how.as_bytes())[..8];
            dir.join(format!("{content_hash}-{how}.json"))
        });
        if let Some(kept) = &kept {
            let earlier = tokio::fs::read(kept)
                .await
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok());
            if let Some(transcript) = earlier {
                return Ok(transcript);
            }
        }
        let transcript = whisper::transcribe(
            path,
            &stt.local.model,
            &stt.language,
            stt.vad,
            terms,
            progress,
        )
        .await?;
        if let Some(kept) = &kept {
            let stored = async {
                if let Some(dir) = kept.parent() {
                    tokio::fs::create_dir_all(dir).await?;
                }
                let bytes = serde_json::to_vec(&transcript).unwrap_or_default();
                tokio::fs::write(kept, bytes).await
            };
            if let Err(e) = stored.await {
                tracing::warn!("could not keep the transcript of {}: {e}", path.display());
            }
        }
        Ok(transcript)
    }

    fn chat(&self) -> Result<&LlmClient> {
        self.chat.as_ref().ok_or_else(no_chat_model)
    }

    fn max_bytes(&self) -> u64 {
        self.llm.max_file_mb * 1024 * 1024
    }

    fn system(&self) -> String {
        let language = self.llm.language.trim();
        let plainly = crate::writing::SHORT;
        if language.is_empty() {
            format!("{SYSTEM} {plainly}")
        } else {
            format!("{SYSTEM} {plainly} Write in {language}.")
        }
    }

    /// The Markdown text to index for `path`. `progress` gets 0..=100 while
    /// a local transcription runs.
    pub async fn describe(
        &self,
        kind: Kind,
        path: &Path,
        progress: &(dyn Fn(u8) + Send + Sync),
    ) -> Result<Described> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut described = match kind {
            Kind::Image => Described {
                text: {
                    self.stage(Stage::Describing);
                    self.image(path, &name).await?
                },
                model: self.llm.model.clone(),
                speakers: Vec::new(),
                names: BTreeMap::new(),
                suggestions: Vec::new(),
            },
            Kind::Audio => self.audio(path, &name, progress).await?,
            Kind::Video => self.video(path, &name, progress).await?,
            _ => {
                return Err(Error::invalid(
                    "only image, audio and video files are processed",
                ))
            }
        };
        described.text = cap_text(described.text);
        Ok(described)
    }

    async fn image_part(&self, path: &Path) -> Result<Part> {
        let ext = paths::ext(&path.to_string_lossy());
        let direct = match ext.as_str() {
            "png" => Some("image/png"),
            "jpg" | "jpeg" => Some("image/jpeg"),
            "webp" => Some("image/webp"),
            "gif" => Some("image/gif"),
            _ => None,
        };
        let size = tokio::fs::metadata(path).await?.len();
        if let Some(mime) = direct.filter(|_| size <= self.max_bytes()) {
            return Ok(Part::Image {
                mime: mime.to_string(),
                data: tokio::fs::read(path).await?,
            });
        }
        need_ffmpeg("Converting or downscaling this image")?;
        let dir = tempfile::tempdir()?;
        let out = dir.path().join("image.jpg");
        run(Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-i"])
            .arg(path)
            .args([
                "-frames:v",
                "1",
                "-vf",
                "scale='min(2048,iw)':-2",
                "-q:v",
                "3",
            ])
            .arg(&out))
        .await?;
        Ok(Part::Image {
            mime: "image/jpeg".into(),
            data: tokio::fs::read(&out).await?,
        })
    }

    async fn image(&self, path: &Path, name: &str) -> Result<String> {
        let chat = self.chat()?;
        let prompt = format!(
            "Describe this image (file name: {name}).\n\n\
             ## Summary\nOne or two sentences.\n\n\
             ## Description\nWhat is shown: objects, people (do not identify real people), setting, layout; \
             for charts, diagrams or screenshots, their content and data.\n\n\
             ## Text\nEvery piece of visible text, transcribed verbatim. Write \"None\" when there is none.\n\n\
             ## Keywords\n5 to 10 comma-separated search keywords."
        );
        let parts = [Part::Text(prompt), self.image_part(path).await?];
        chat.chat(&self.llm.model, &self.system(), &parts).await
    }

    /// The audio of `path` in one of `accepted` containers and under the size
    /// limit: the file itself when it qualifies, else an mp3 made by ffmpeg.
    async fn prepare_audio(&self, path: &Path, accepted: &[&str]) -> Result<PreparedAudio> {
        let ext = paths::ext(&path.to_string_lossy());
        let size = tokio::fs::metadata(path).await?.len();
        if accepted.contains(&ext.as_str()) && size <= self.max_bytes() {
            return Ok(PreparedAudio {
                data: tokio::fs::read(path).await?,
                format: ext,
                truncated_at: None,
            });
        }
        need_ffmpeg("Converting this audio")?;
        let max_secs = (self.max_bytes() * 8 / (AUDIO_KBPS * 1000)).max(1);
        let duration = duration_secs(path).await.unwrap_or(0.0);
        Ok(PreparedAudio {
            data: mp3_piece(path, 0, max_secs).await?,
            format: "mp3".into(),
            truncated_at: (duration > max_secs as f64).then_some(max_secs as f64),
        })
    }

    fn truncation_note(truncated_at: Option<f64>) -> String {
        truncated_at
            .map(|secs| {
                format!(
                    "\n\n> Only the first {} of the audio was analysed (file size limit).",
                    format_duration(secs)
                )
            })
            .unwrap_or_default()
    }

    /// The whole recording through the transcription endpoint, piece by
    /// piece: such endpoints limit the size of one upload, and a long
    /// request is the one a gateway drops.
    async fn remote_transcript(&self, path: &Path) -> Result<String> {
        need_ffmpeg("Preparing audio for the transcription endpoint")?;
        let remote = &self.stt.remote;
        let client = LlmClient::new(&remote.base_url, &remote.api_key)?;
        let duration = duration_secs(path).await?.ceil() as u64;
        let piece_secs = (self.max_bytes() * 8 / (AUDIO_KBPS * 1000)).clamp(60, REMOTE_CHUNK_SECS);
        let mut paragraphs = Vec::new();
        let mut start = 0;
        while start < duration {
            let data = mp3_piece(path, start, piece_secs).await?;
            let text = client
                .transcribe(
                    &remote.model,
                    "audio.mp3",
                    audio_mime("mp3"),
                    data,
                    &self.stt.language,
                )
                .await;
            match text {
                Ok(text) => paragraphs.push(format!("[{}] {text}", whisper::clock(start * 1000))),
                // A stretch without speech answers empty; the rest still counts.
                Err(Error::Unavailable(message)) if message.contains("is empty") => {}
                Err(e) => return Err(e),
            }
            start += piece_secs;
        }
        if paragraphs.is_empty() {
            return Err(Error::unavailable("the transcription is empty"));
        }
        Ok(paragraphs.join("\n\n"))
    }

    /// Who speaks and what is shared in the video at `path`, from an earlier
    /// look when there was one.
    async fn watched(
        &self,
        path: &Path,
        length_secs: f64,
        chat: &LlmClient,
        progress: &(dyn Fn(u8) + Send + Sync),
    ) -> Result<Vec<Shot>> {
        if let Some(kept) = &self.watched {
            if let Some(shots) = callvideo::kept(kept).await {
                return Ok(shots);
            }
        }
        let shots = callvideo::watch(path, length_secs, chat, &self.llm.model, progress).await?;
        if let Some(kept) = &self.watched {
            if let Err(e) = callvideo::keep(kept, &shots).await {
                tracing::warn!("could not keep what {} shows: {e}", path.display());
            }
        }
        Ok(shots)
    }

    /// The speech of `path` by the configured speech-to-text; `None` in chat
    /// mode, where the audio itself goes to the chat model. `video_secs` is
    /// the length of a video: its picture may name who speaks.
    async fn spoken(
        &self,
        path: &Path,
        video_secs: Option<f64>,
        progress: &(dyn Fn(u8) + Send + Sync),
    ) -> Result<Option<Spoken>> {
        match self.stt.mode {
            SttMode::Chat => Ok(None),
            SttMode::Remote => {
                self.stage(Stage::Cleaning);
                self.stage(Stage::Listening);
                Ok(Some(Spoken {
                    text: self.remote_transcript(path).await?,
                    model: self.stt.remote.model.clone(),
                    speakers: Vec::new(),
                    names: BTreeMap::new(),
                    note: String::new(),
                }))
            }
            SttMode::Local => {
                self.stage(Stage::Cleaning);
                let model = &self.stt.local.model;
                let mut model_label = format!("whisper {model}");

                // A recorded call writes the name of whoever speaks on their
                // tile. It is looked at first: those names are spellings
                // whisper should know, and they say who speaks more surely
                // than voices do, which stay the way for a video that names
                // nobody and for audio.
                let named = match (video_secs, self.chat.as_ref()) {
                    (Some(length_secs), Some(chat)) if self.stt.speakers => {
                        let watching = |percent: u8| progress(percent / 10);
                        match self.watched(path, length_secs, chat, &watching).await {
                            Ok(shots) => callvideo::speakers(&shots, (length_secs * 1000.0) as u64),
                            Err(e) => {
                                tracing::warn!(
                                    "the speakers of {} were not read off the video: {e}",
                                    path.display()
                                );
                                None
                            }
                        }
                    }
                    _ => None,
                };
                let people = named
                    .as_ref()
                    .map_or(&[][..], |named| named.names.as_slice());
                let told = terms::prompt(&self.terms, people);

                // One after the other: on the same cores listening and
                // telling voices apart are slower together than in turn
                // (measured: whisper fell to a quarter of its speed).
                let from = if named.is_some() { 10 } else { 0 };
                let upto: u16 = if self.stt.speakers { 80 } else { 100 };
                let listening = |percent: u8| {
                    progress((from + u16::from(percent) * (upto - from) / 100) as u8);
                };
                self.stage(Stage::Listening);
                let (transcript, noise) =
                    self.heard(path, &told, &listening).await?.without_noise();
                let mut note = noise_note(noise);
                if !self.stt.speakers {
                    return Ok(Some(Spoken {
                        text: transcript.to_text(),
                        model: model_label,
                        speakers: Vec::new(),
                        names: BTreeMap::new(),
                        note,
                    }));
                }
                self.stage(Stage::Telling);
                let telling = |percent: u8| progress(80 + percent / 5);

                if let Some(named) = named {
                    // A tile comes late; a voice says where a turn begins.
                    let voices = match diarize::fine_turns_of(path, &telling).await {
                        Ok(voices) => voices,
                        Err(e) => {
                            tracing::warn!(
                                "the voices of {} were not told apart, the tiles alone say who speaks: {e}",
                                path.display()
                            );
                            Vec::new()
                        }
                    };
                    let turns = callvideo::by_sentence(&named, &transcript.segments, &voices);
                    let (text, speakers, names) =
                        diarize::label_named(&transcript, &turns, &named.names);
                    model_label.push_str(" + ");
                    model_label.push_str(NAMES_FROM_VIDEO);
                    return Ok(Some(Spoken {
                        text,
                        model: model_label,
                        speakers,
                        names,
                        note,
                    }));
                }

                let turns = diarize::turns_of(path, &telling).await;
                Ok(Some(match turns {
                    Ok(turns) => {
                        let (text, speakers) = diarize::label(&transcript, &turns);
                        model_label.push_str(" + speaker recognition");
                        Spoken {
                            text,
                            model: model_label,
                            speakers,
                            names: BTreeMap::new(),
                            note,
                        }
                    }
                    // The transcript is still worth having without them.
                    Err(e) => {
                        note.push_str(&format!("\n\n> The speakers were not told apart: {e}"));
                        Spoken {
                            text: transcript.to_text(),
                            model: model_label,
                            speakers: Vec::new(),
                            names: BTreeMap::new(),
                            note,
                        }
                    }
                }))
            }
        }
    }

    /// `spoken` with its spelling put right, and the spellings left for a
    /// person to check. The ways the workspace's terms were misheard before
    /// are corrected first. Then, with a chat model, a first reading names
    /// the words speech recognition misspelled and the sentences it made up;
    /// a second reading checks each correction against the passages it
    /// would change. Only what the second reading is sure of is corrected.
    async fn respelled(&self, name: &str, mut spoken: Spoken) -> (Spoken, Vec<Suggestion>) {
        let from_terms = terms::corrections(&self.terms);
        let (text, made) = spelling::apply(&spoken.text, &from_terms);
        spoken.text = text;
        spoken.note.push_str(&spelling::note(
            &from_terms,
            &made,
            "the terms of this workspace",
        ));
        let Some(chat) = self.chat.as_ref() else {
            return (spoken, Vec::new());
        };
        self.stage(Stage::Checking);
        // A video's own screen spells its people and what they talk about.
        let shots = match &self.watched {
            Some(kept) => callvideo::kept(kept).await.unwrap_or_default(),
            None => Vec::new(),
        };
        let mut people: Vec<String> = Vec::new();
        let mut shown: Vec<String> = Vec::new();
        for shot in &shots {
            if !shot.speaker.is_empty() && !people.contains(&shot.speaker) {
                people.push(shot.speaker.clone());
            }
            if !shot.screen.is_empty() && !shown.contains(&shot.screen) && shown.len() < 60 {
                shown.push(shot.screen.clone());
            }
        }
        let terms: Vec<String> = self.terms.iter().map(|term| term.term.clone()).collect();
        let known = spelling::Known {
            people: &people,
            shown: &shown,
            terms: &terms,
        };
        let model = &self.llm.model;
        let readable = diarize::render(&spoken.text, &spoken.speakers, &spoken.names);
        let (cut_note, excerpt) = summary_input(&readable);
        let first = spelling::prompt(name, known, cut_note, &excerpt);
        let answer = match chat
            .chat(model, spelling::SYSTEM, &[Part::Text(first)])
            .await
        {
            Ok(answer) => answer,
            Err(e) => {
                tracing::warn!("the spelling of {name} was not checked: {e}");
                return (spoken, Vec::new());
            }
        };
        let made_up = spelling::parse_noise(&answer);
        let (text, taken) = spelling::without(&spoken.text, &made_up);
        spoken.text = text;
        spoken.note.push_str(&spelling::noise_note(taken, model));

        let readable = diarize::render(&spoken.text, &spoken.speakers, &spoken.names);
        let candidates = spelling::candidates(&readable, &spelling::parse(&answer));
        if candidates.is_empty() {
            return (spoken, Vec::new());
        }
        let second = spelling::check_prompt(name, known, &candidates);
        let verdicts = match chat
            .chat(model, spelling::SYSTEM, &[Part::Text(second)])
            .await
        {
            Ok(answer) => spelling::parse_verdicts(&answer, &candidates),
            // Unchecked, nothing is sure: a person decides.
            Err(e) => {
                tracing::warn!("the corrections of {name} were not checked a second time: {e}");
                vec![spelling::Verdict::Unsure; candidates.len()]
            }
        };
        let mut sure = Vec::new();
        let mut unsure = Vec::new();
        for (candidate, verdict) in candidates.iter().zip(verdicts) {
            match verdict {
                spelling::Verdict::Typo => sure.push(candidate.correction.clone()),
                spelling::Verdict::Unsure => unsure.push(candidate.suggestion()),
                spelling::Verdict::Term => {}
            }
        }
        let (text, made) = spelling::apply(&spoken.text, &sure);
        spoken.text = text;
        spoken.note.push_str(&spelling::note(&sure, &made, model));
        spoken.note.push_str(&spelling::review_note(unsure.len()));
        (spoken, unsure)
    }

    /// A summary and keywords of a transcript, when a chat model is there.
    async fn summary(&self, name: &str, spoken: &Spoken) -> Option<String> {
        let chat = self.chat.as_ref()?;
        self.stage(Stage::Summary);
        let readable = diarize::render(&spoken.text, &spoken.speakers, &spoken.names);
        let (cut_note, excerpt) = summary_input(&readable);
        let prompt = format!(
            "This is the transcript of a recording (file name: {name}).{cut_note}\n\n\
             ## Summary\nThree to six sentences: what it is, who takes part as far as the transcript tells, \
             what it is about and what came out of it.\n\n\
             ## Keywords\n5 to 15 comma-separated search keywords: topics, names, products, places.\n\n\
             Transcript:\n{excerpt}"
        );
        match chat
            .chat(&self.llm.model, &self.system(), &[Part::Text(prompt)])
            .await
        {
            Ok(answer) => Some(answer),
            Err(e) => {
                tracing::warn!("no summary for {name}: {e}");
                None
            }
        }
    }

    async fn audio(
        &self,
        path: &Path,
        name: &str,
        progress: &(dyn Fn(u8) + Send + Sync),
    ) -> Result<Described> {
        let Some(spoken) = self.spoken(path, None, progress).await? else {
            return self.audio_by_chat(path, name).await;
        };
        let (spoken, suggestions) = self.respelled(name, spoken).await;
        let summary = self.summary(name, &spoken).await;
        let model = match &summary {
            Some(_) => format!("{} + {}", spoken.model, self.llm.model),
            None => spoken.model.clone(),
        };
        let lead = summary.map(|s| format!("{s}\n\n")).unwrap_or_default();
        Ok(Described {
            text: format!("{lead}## Transcript\n\n{}{}", spoken.text, spoken.note),
            model,
            speakers: spoken.speakers,
            names: spoken.names,
            suggestions,
        })
    }

    async fn audio_by_chat(&self, path: &Path, name: &str) -> Result<Described> {
        let chat = self.chat()?;
        self.stage(Stage::Listening);
        let audio = self.prepare_audio(path, &["mp3", "wav"]).await?;
        let note = Self::truncation_note(audio.truncated_at);
        let prompt = format!(
            "Transcribe and describe this audio recording (file name: {name}).\n\n\
             ## Summary\nOne or two sentences: what it is and what it is about.\n\n\
             ## Transcript\nThe spoken words verbatim, with speaker labels when several people speak. \
             For music or sounds without speech, describe what is heard.\n\n\
             ## Keywords\n5 to 10 comma-separated search keywords."
        );
        let parts = [
            Part::Text(prompt),
            Part::Audio {
                format: audio.format,
                data: audio.data,
            },
        ];
        let answer = chat.chat(&self.llm.model, &self.system(), &parts).await?;
        Ok(Described {
            text: format!("{answer}{note}"),
            model: self.llm.model.clone(),
            speakers: Vec::new(),
            names: BTreeMap::new(),
            suggestions: Vec::new(),
        })
    }

    async fn video(
        &self,
        path: &Path,
        name: &str,
        progress: &(dyn Fn(u8) + Send + Sync),
    ) -> Result<Described> {
        match self.llm.video_strategy {
            VideoStrategy::VideoUrl => Ok(Described {
                text: self.video_whole(path, name).await?,
                model: self.llm.model.clone(),
                speakers: Vec::new(),
                names: BTreeMap::new(),
                suggestions: Vec::new(),
            }),
            VideoStrategy::Frames => self.video_frames(path, name, progress).await,
        }
    }

    fn video_prompt(intro: &str) -> String {
        format!(
            "{intro}\n\n\
             ## Summary\nOne or two sentences.\n\n\
             ## Description\nWhat happens, in order: scenes, people (do not identify real people), actions, setting.\n\n\
             ## Text\nVisible text (titles, slides, captions, signs), verbatim. Write \"None\" when there is none.\n\n\
             ## Transcript\nThe speech, as far as the audio allows. Write \"None\" when there is no audio or no speech.\n\n\
             ## Keywords\n5 to 10 comma-separated search keywords."
        )
    }

    async fn video_whole(&self, path: &Path, name: &str) -> Result<String> {
        let chat = self.chat()?;
        self.stage(Stage::Watching);
        let size = tokio::fs::metadata(path).await?.len();
        if size > self.max_bytes() {
            return Err(Error::invalid(format!(
                "the video is larger than {} MB; raise the limit or use the frames strategy",
                self.llm.max_file_mb
            )));
        }
        let mime = match paths::ext(&path.to_string_lossy()).as_str() {
            "webm" => "video/webm",
            "mov" => "video/quicktime",
            "mkv" => "video/x-matroska",
            "avi" => "video/x-msvideo",
            "mpeg" | "mpg" => "video/mpeg",
            _ => "video/mp4",
        };
        let prompt = Self::video_prompt(&format!("Describe this video (file name: {name})."));
        let parts = [
            Part::Text(prompt),
            Part::Video {
                mime: mime.into(),
                data: tokio::fs::read(path).await?,
            },
        ];
        chat.chat(&self.llm.model, &self.system(), &parts).await
    }

    async fn frames(&self, path: &Path, duration: f64) -> Result<Vec<Part>> {
        let count = self.llm.video_frames.max(1);
        let dir = tempfile::tempdir()?;
        let mut frames = Vec::new();
        for i in 0..count {
            let at = duration * (f64::from(i) + 0.5) / f64::from(count);
            let out = dir.path().join(format!("frame-{i}.jpg"));
            let extracted = run(Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-ss", &format!("{at:.3}"), "-i"])
                .arg(path)
                .args([
                    "-frames:v",
                    "1",
                    "-vf",
                    "scale='min(1024,iw)':-2",
                    "-q:v",
                    "5",
                ])
                .arg(&out))
            .await;
            // A seek past the last key frame yields no picture; the other frames still count.
            if extracted.is_ok() {
                if let Ok(data) = tokio::fs::read(&out).await {
                    frames.push(Part::Image {
                        mime: "image/jpeg".into(),
                        data,
                    });
                }
            }
        }
        if frames.is_empty() {
            return Err(Error::invalid("no frame could be extracted from the video"));
        }
        Ok(frames)
    }

    async fn video_frames(
        &self,
        path: &Path,
        name: &str,
        progress: &(dyn Fn(u8) + Send + Sync),
    ) -> Result<Described> {
        need_ffmpeg("Processing a video")?;
        if self.chat.is_some() {
            self.stage(Stage::Watching);
        }
        let duration = duration_secs(path).await?;
        let spoken = if has_audio_stream(path).await {
            self.spoken(path, Some(duration), progress).await?
        } else {
            None
        };
        let (spoken, suggestions) = match spoken {
            Some(spoken) => {
                let (spoken, suggestions) = self.respelled(name, spoken).await;
                (Some(spoken), suggestions)
            }
            None => (None, Vec::new()),
        };
        // Without a chat model the picture stays undescribed, but what is said is still found.
        let Some(chat) = self.chat.as_ref() else {
            let spoken = spoken.ok_or_else(no_chat_model)?;
            return Ok(Described {
                text: format!("## Transcript\n\n{}{}", spoken.text, spoken.note),
                model: spoken.model,
                speakers: spoken.speakers,
                names: spoken.names,
                suggestions,
            });
        };
        let frames = self.frames(path, duration).await?;
        self.stage(Stage::Summary);
        let intro = format!(
            "These are {} frames taken at regular intervals, in order, from a video (file name: {name}, duration {}).",
            frames.len(),
            format_duration(duration)
        );
        let system = self.system();
        let model = &self.llm.model;

        if let Some(spoken) = spoken {
            let readable = diarize::render(&spoken.text, &spoken.speakers, &spoken.names);
            let (cut_note, excerpt) = summary_input(&readable);
            let prompt = Self::video_prompt(&format!(
                "{intro} A transcript of its audio track follows; under \"Transcript\" write only \"See the full transcript below\".{cut_note}\n\nAudio transcript:\n{excerpt}"
            ));
            let mut parts = vec![Part::Text(prompt)];
            parts.extend(frames);
            let answer = chat.chat(model, &system, &parts).await?;
            return Ok(Described {
                text: format!(
                    "{answer}\n\n## Full transcript\n\n{}{}",
                    spoken.text, spoken.note
                ),
                model: format!("{model} + {}", spoken.model),
                speakers: spoken.speakers,
                names: spoken.names,
                suggestions,
            });
        }

        let chat_only = |text: String| Described {
            text,
            model: model.clone(),
            speakers: Vec::new(),
            names: BTreeMap::new(),
            suggestions: Vec::new(),
        };
        if !has_audio_stream(path).await {
            let mut parts = vec![Part::Text(Self::video_prompt(&format!(
                "{intro} The video has no audio track."
            )))];
            parts.extend(frames);
            return Ok(chat_only(chat.chat(model, &system, &parts).await?));
        }
        let audio = self.prepare_audio(path, &[]).await?;
        let note = Self::truncation_note(audio.truncated_at);
        let prompt = Self::video_prompt(&format!("{intro} Its audio track follows the frames."));
        let mut parts = vec![Part::Text(prompt)];
        parts.extend(frames.iter().cloned());
        parts.push(Part::Audio {
            format: audio.format,
            data: audio.data,
        });
        match chat.chat(model, &system, &parts).await {
            Ok(answer) => Ok(chat_only(format!("{answer}{note}"))),
            // Many vision models refuse audio input: the frames alone are still worth indexing.
            Err(audio_error) => {
                let prompt =
                    Self::video_prompt(&format!("{intro} The audio track is not available."));
                let mut parts = vec![Part::Text(prompt)];
                parts.extend(frames);
                let answer = chat.chat(model, &system, &parts).await?;
                Ok(chat_only(format!(
                    "{answer}\n\n> The audio track was not analysed: {audio_error}"
                )))
            }
        }
    }
}

/// Where what was read off the video with this content is kept, in the
/// folder of the kept transcripts.
pub fn watched_file(dir: &Path, content_hash: &str) -> PathBuf {
    dir.join(format!("{content_hash}.call.json"))
}

/// What the reader is told about speech left out as noise.
fn noise_note(noise: whisper::Noise) -> String {
    if noise.passages == 0 {
        return String::new();
    }
    let passages = if noise.passages == 1 {
        "1 passage".to_owned()
    } else {
        format!("{} passages", noise.passages)
    };
    format!(
        "\n\n> Left out as noise: {passages} ({}) where the words could not be made out.",
        format_duration(noise.ms as f64 / 1000.0)
    )
}

/// `secs` seconds of `path` from `start`, as a mono 16 kHz mp3.
async fn mp3_piece(path: &Path, start: u64, secs: u64) -> Result<Vec<u8>> {
    let dir = tempfile::tempdir()?;
    let out = dir.path().join("audio.mp3");
    run(Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-ss", &start.to_string(), "-i"])
        .arg(path)
        .args([
            "-vn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-b:a",
            &format!("{AUDIO_KBPS}k"),
            "-t",
            &secs.to_string(),
        ])
        .arg(&out))
    .await?;
    Ok(tokio::fs::read(&out).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_store_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = DerivedStore::new(dir.path());
        assert!(store.get("abc").is_none());
        let derived = Derived {
            hash: "abc".into(),
            kind: Kind::Image,
            text: Some("a cat".into()),
            error: None,
            model: Some("m".into()),
            config: "sig".into(),
            processed_at: 5,
            speakers: Vec::new(),
            names: Default::default(),
            suggestions: Vec::new(),
        };
        store.put(&derived).unwrap();
        assert_eq!(store.get("abc").unwrap().text.as_deref(), Some("a cat"));
    }

    /// A PDF with one page per content given, set in Helvetica.
    fn pdf_of(contents: &[&[u8]]) -> Vec<u8> {
        use lopdf::{dictionary, Document, Object, Stream};
        let mut document = Document::with_version("1.5");
        let pages = document.new_object_id();
        let font = document.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        });
        let resources = document.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font },
        });
        let kids: Vec<Object> = contents
            .iter()
            .map(|content| {
                let stream = document.add_object(Stream::new(dictionary! {}, content.to_vec()));
                document
                    .add_object(dictionary! {
                        "Type" => "Page", "Parent" => pages, "Contents" => stream,
                    })
                    .into()
            })
            .collect();
        document.objects.insert(
            pages,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Count" => kids.len() as i64,
                "Kids" => kids,
                "Resources" => resources,
                "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            }),
        );
        let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        document.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).unwrap();
        bytes
    }

    const WITH_IMAGE: &[u8] = b"BT /F1 12 Tf 72 720 Td (Sebelum gambar) Tj ET\n\
q 10 0 0 10 0 0 cm\nBI /W 2 /H 2 /CS /G /BPC 8 ID \x28\x28\xff\x00<<\x29 EI\nQ\n\
BT /F1 12 Tf 72 700 Td (Sesudah gambar) Tj ET";

    #[test]
    fn inline_images_are_cut_out_of_a_pages_instructions() {
        let cleaned = without_inline_images(WITH_IMAGE).expect("an inline image");
        let cleaned = String::from_utf8(cleaned).unwrap();
        assert!(
            cleaned.contains("(Sebelum gambar) Tj") && cleaned.contains("(Sesudah gambar) Tj"),
            "{cleaned}"
        );
        assert!(
            !cleaned.contains("BI") && !cleaned.contains("EI"),
            "{cleaned}"
        );
        // Nothing to cut, and an image that never ends, are left for the caller to judge.
        assert_eq!(without_inline_images(b"BT (BIEI) Tj ET"), None);
        assert_eq!(without_inline_images(b"q\nBI /W 2 ID \x00\x01"), None);
    }

    /// One page with an inline image used to cost the whole file its text. Its text is now
    /// read, and a page that cannot be read at all is named while the others are kept.
    #[tokio::test]
    async fn a_pdf_keeps_its_text_when_a_page_holds_an_inline_image_or_cannot_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let first: &[u8] = b"BT /F1 12 Tf 72 720 Td (Halaman pertama) Tj ET";
        let broken: &[u8] = b"BT /F1 12 Tf 72 720 Td (Hilang) Tj ET\nBI /W 2 /H 2 ID \x00\x01";

        let path = dir.path().join("image.pdf");
        std::fs::write(&path, pdf_of(&[first, WITH_IMAGE])).unwrap();
        let text = pdf_text(&path).await.unwrap();
        for wanted in ["Halaman pertama", "Sebelum gambar", "Sesudah gambar"] {
            assert!(text.contains(wanted), "{wanted}: {text}");
        }
        assert!(!text.contains("could not be read"), "{text}");

        let path = dir.path().join("broken.pdf");
        std::fs::write(&path, pdf_of(&[first, broken, WITH_IMAGE])).unwrap();
        let text = pdf_text(&path).await.unwrap();
        assert!(text.contains("Halaman pertama"), "{text}");
        assert!(text.contains("[Page 2 could not be read.]"), "{text}");
        assert!(text.contains("Sesudah gambar"), "{text}");

        let path = dir.path().join("none.pdf");
        std::fs::write(&path, pdf_of(&[broken])).unwrap();
        let error = pdf_text(&path).await.unwrap_err();
        assert!(error.to_string().contains("could not be parsed"), "{error}");
    }

    #[tokio::test]
    async fn file_hash_is_sha256_of_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.bin");
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(
            file_hash(&path).await.unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn a_long_transcript_is_read_from_its_beginning_to_its_end() {
        let short = "[00:00:01] One\n\n[00:00:09] Two";
        assert_eq!(spread(short, 1000, 6), vec![short]);

        let paragraphs: Vec<String> = (0..400)
            .map(|i| format!("[{i:04}] {}", "kata é ".repeat(20)))
            .collect();
        let long = paragraphs.join("\n\n");
        let pieces = spread(&long, 6000, 6);
        assert_eq!(pieces.len(), 6);
        assert!(pieces.iter().map(|p| p.len()).sum::<usize>() <= 6000);
        assert!(pieces[0].starts_with("[0000]"));
        assert!(pieces[5].ends_with(paragraphs[399].as_str()));
        // Whole paragraphs only, in order, none twice.
        let seen: Vec<&str> = pieces.iter().flat_map(|p| p.split("\n\n")).collect();
        let mut expected = paragraphs
            .iter()
            .map(String::as_str)
            .filter(|p| seen.contains(p));
        assert!(seen.iter().all(|p| expected.next() == Some(*p)));
        assert!(seen.len() > 20);
    }

    #[test]
    fn durations_and_caps() {
        assert_eq!(format_duration(3725.4), "1:02:05");
        let capped = cap_text("é".repeat(MAX_TEXT_CHARS));
        assert!(capped.len() <= MAX_TEXT_CHARS);
    }

    #[tokio::test]
    async fn a_job_lists_only_the_stages_that_will_run() {
        use crate::settings::{SttMode, SttSettings};
        let chat = LlmSettings {
            base_url: "http://127.0.0.1:9/v1".into(),
            model: "vision".into(),
            ..LlmSettings::default()
        };
        let no_chat = LlmSettings {
            base_url: String::new(),
            ..chat.clone()
        };
        let local = SttSettings {
            mode: SttMode::Local,
            speakers: true,
            ..SttSettings::default()
        };
        let nowhere = Path::new("/nonexistent/recording.mp3");
        assert_eq!(
            planned_stages(Kind::Audio, nowhere, &chat, &local).await,
            [
                Stage::Cleaning,
                Stage::Listening,
                Stage::Telling,
                Stage::Checking,
                Stage::Summary
            ]
        );
        // Without speakers and without a chat model: transcript only.
        let plain = SttSettings {
            speakers: false,
            ..local.clone()
        };
        assert_eq!(
            planned_stages(Kind::Audio, nowhere, &no_chat, &plain).await,
            [Stage::Cleaning, Stage::Listening]
        );
        // Chat mode: the model listens itself.
        let by_chat = SttSettings {
            mode: SttMode::Chat,
            ..local.clone()
        };
        assert_eq!(
            planned_stages(Kind::Audio, nowhere, &chat, &by_chat).await,
            [Stage::Listening]
        );
        assert_eq!(
            planned_stages(Kind::Image, nowhere, &chat, &local).await,
            [Stage::Describing]
        );
        assert_eq!(
            planned_stages(Kind::Pdf, nowhere, &chat, &local).await,
            [Stage::Reading]
        );
        assert_eq!(
            planned_stages(Kind::Document, nowhere, &no_chat, &local).await,
            [Stage::Reading]
        );
        // A video without audio that the model does not look at runs nothing.
        assert!(planned_stages(Kind::Video, nowhere, &no_chat, &local)
            .await
            .is_empty());
    }
}
