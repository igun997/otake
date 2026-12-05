//! Turning non-text files into indexable text: PDF text extraction, and
//! descriptions or transcripts of images, audio and video from a multimodal
//! model. Results are cached by content hash, so a file is processed once
//! however often it is moved or renamed.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::kind::Kind;
use crate::llm::{LlmClient, Part};
use crate::settings::{AudioStrategy, LlmSettings, VideoStrategy};
use crate::{paths, Error, Result};

const MAX_TEXT_CHARS: usize = 1_500_000;
const PDF_TIMEOUT: Duration = Duration::from_secs(180);
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(900);
/// Bitrate of audio converted for the model (mono, 16 kHz).
const AUDIO_KBPS: u64 = 48;

/// Text derived from one file's content.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Derived {
    pub hash: String,
    pub kind: Kind,
    pub text: Option<String>,
    pub error: Option<String>,
    pub model: Option<String>,
    /// [`LlmSettings::signature`] at processing time (`""` for PDF text).
    pub config: String,
    pub processed_at: i64,
}

/// `<vault>/.otake/derived/<hash>.json`.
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

/// The text layer of a PDF. A scanned PDF has none and yields an error.
pub async fn pdf_text(path: &Path) -> Result<String> {
    let path = path.to_path_buf();
    let task = tokio::task::spawn_blocking(move || -> Result<String> {
        let bytes = std::fs::read(&path)?;
        pdf_extract::extract_text_from_mem(&bytes)
            .map_err(|e| Error::invalid(format!("PDF text extraction failed: {e}")))
    });
    let text = match tokio::time::timeout(PDF_TIMEOUT, task).await {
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

async fn run(command: &mut Command) -> Result<Vec<u8>> {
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

async fn duration_secs(path: &Path) -> Result<f64> {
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

/// Describes one image, audio or video file with the configured model.
pub struct MediaProcessor {
    llm: LlmSettings,
    client: LlmClient,
}

/// Audio ready to be sent: the bytes, their container, and how much of the
/// recording they cover.
struct PreparedAudio {
    data: Vec<u8>,
    format: String,
    truncated_at: Option<f64>,
}

impl MediaProcessor {
    /// `llm` must already be [`LlmSettings::effective`].
    pub fn new(llm: LlmSettings) -> Result<MediaProcessor> {
        let client = LlmClient::new(&llm.base_url, &llm.api_key)?;
        Ok(MediaProcessor { llm, client })
    }

    pub fn model(&self) -> &str {
        &self.llm.model
    }

    fn max_bytes(&self) -> u64 {
        self.llm.max_file_mb * 1024 * 1024
    }

    fn system(&self) -> String {
        let language = self.llm.language.trim();
        if language.is_empty() {
            SYSTEM.to_string()
        } else {
            format!("{SYSTEM} Write in {language}.")
        }
    }

    /// The Markdown text to index for `path`.
    pub async fn describe(&self, kind: Kind, path: &Path) -> Result<String> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let text = match kind {
            Kind::Image => self.image(path, &name).await?,
            Kind::Audio => self.audio(path, &name).await?,
            Kind::Video => self.video(path, &name).await?,
            _ => {
                return Err(Error::invalid(
                    "only image, audio and video files are sent to the model",
                ))
            }
        };
        Ok(cap_text(text))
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
        let prompt = format!(
            "Describe this image (file name: {name}).\n\n\
             ## Summary\nOne or two sentences.\n\n\
             ## Description\nWhat is shown: objects, people (do not identify real people), setting, layout; \
             for charts, diagrams or screenshots, their content and data.\n\n\
             ## Text\nEvery piece of visible text, transcribed verbatim. Write \"None\" when there is none.\n\n\
             ## Keywords\n5 to 10 comma-separated search keywords."
        );
        let parts = [Part::Text(prompt), self.image_part(path).await?];
        self.client
            .chat(&self.llm.model, &self.system(), &parts)
            .await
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
        let dir = tempfile::tempdir()?;
        let out = dir.path().join("audio.mp3");
        run(Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-i"])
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
                &max_secs.to_string(),
            ])
            .arg(&out))
        .await?;
        Ok(PreparedAudio {
            data: tokio::fs::read(&out).await?,
            format: "mp3".into(),
            truncated_at: (duration > max_secs as f64).then_some(max_secs as f64),
        })
    }

    async fn transcribe(&self, audio: PreparedAudio) -> Result<String> {
        let mime = match audio.format.as_str() {
            "mp3" | "mpeg" | "mpga" => "audio/mpeg",
            "wav" => "audio/wav",
            "m4a" | "mp4" => "audio/mp4",
            "ogg" | "oga" => "audio/ogg",
            "flac" => "audio/flac",
            "webm" => "audio/webm",
            _ => "application/octet-stream",
        };
        let file_name = format!("audio.{}", audio.format);
        self.client
            .transcribe(
                &self.llm.transcription_model,
                &file_name,
                mime,
                audio.data,
                self.llm.language.trim(),
            )
            .await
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

    async fn audio(&self, path: &Path, name: &str) -> Result<String> {
        match self.llm.audio_strategy {
            AudioStrategy::Transcription => {
                let accepted = [
                    "mp3", "mp4", "mpeg", "mpga", "m4a", "wav", "webm", "ogg", "flac",
                ];
                let audio = self.prepare_audio(path, &accepted).await?;
                let note = Self::truncation_note(audio.truncated_at);
                let transcript = self.transcribe(audio).await?;
                Ok(format!("## Transcript\n\n{transcript}{note}"))
            }
            AudioStrategy::Chat => {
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
                let answer = self
                    .client
                    .chat(&self.llm.model, &self.system(), &parts)
                    .await?;
                Ok(format!("{answer}{note}"))
            }
        }
    }

    async fn video(&self, path: &Path, name: &str) -> Result<String> {
        match self.llm.video_strategy {
            VideoStrategy::VideoUrl => self.video_whole(path, name).await,
            VideoStrategy::Frames => self.video_frames(path, name).await,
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
        self.client
            .chat(&self.llm.model, &self.system(), &parts)
            .await
    }

    async fn video_frames(&self, path: &Path, name: &str) -> Result<String> {
        need_ffmpeg("Extracting video frames")?;
        let duration = duration_secs(path).await?;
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

        let intro = format!(
            "These are {} frames taken at regular intervals, in order, from a video (file name: {name}, duration {}).",
            frames.len(),
            format_duration(duration)
        );
        let system = self.system();
        if !has_audio_stream(path).await {
            let mut parts = vec![Part::Text(Self::video_prompt(&format!(
                "{intro} The video has no audio track."
            )))];
            parts.extend(frames);
            return self.client.chat(&self.llm.model, &system, &parts).await;
        }

        let audio = self.prepare_audio(path, &[]).await?;
        let note = Self::truncation_note(audio.truncated_at);
        match self.llm.audio_strategy {
            AudioStrategy::Transcription => {
                let transcript = self.transcribe(audio).await?;
                let prompt = Self::video_prompt(&format!(
                    "{intro} A transcript of its audio track follows.\n\nAudio transcript:\n{transcript}"
                ));
                let mut parts = vec![Part::Text(prompt)];
                parts.extend(frames);
                let answer = self.client.chat(&self.llm.model, &system, &parts).await?;
                Ok(format!(
                    "{answer}\n\n## Full transcript\n\n{transcript}{note}"
                ))
            }
            AudioStrategy::Chat => {
                let prompt =
                    Self::video_prompt(&format!("{intro} Its audio track follows the frames."));
                let mut parts = vec![Part::Text(prompt)];
                parts.extend(frames.iter().cloned());
                parts.push(Part::Audio {
                    format: audio.format,
                    data: audio.data,
                });
                match self.client.chat(&self.llm.model, &system, &parts).await {
                    Ok(answer) => Ok(format!("{answer}{note}")),
                    // Many vision models refuse audio input: the frames alone are still worth indexing.
                    Err(audio_error) => {
                        let prompt = Self::video_prompt(&format!(
                            "{intro} The audio track is not available."
                        ));
                        let mut parts = vec![Part::Text(prompt)];
                        parts.extend(frames);
                        let answer = self.client.chat(&self.llm.model, &system, &parts).await?;
                        Ok(format!(
                            "{answer}\n\n> The audio track was not analysed: {audio_error}"
                        ))
                    }
                }
            }
        }
    }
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
        };
        store.put(&derived).unwrap();
        assert_eq!(store.get("abc").unwrap().text.as_deref(), Some("a cat"));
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
    fn durations_and_caps() {
        assert_eq!(format_duration(3725.4), "1:02:05");
        let capped = cap_text("é".repeat(MAX_TEXT_CHARS));
        assert!(capped.len() <= MAX_TEXT_CHARS);
    }
}
