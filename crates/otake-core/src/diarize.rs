//! Telling speakers apart in a recording (speaker diarization), locally.
//!
//! The work is done by sherpa-onnx's diarization tool: a pyannote
//! segmentation model finds who speaks when, a speaker-embedding model turns
//! each stretch of speech into a voice print, and clustering groups the
//! prints into speakers. Nothing learns who the voices belong to: speakers
//! are numbered in the order they first speak and named by the user.
//!
//! The tool groups voice prints so that no two prints of a speaker are far
//! apart. Over ten minutes that holds; over hours one voice drifts far
//! enough to come out as several speakers. A long recording is therefore
//! told apart window by window, and a second run over a few clear stretches
//! of every window's voices says which of them are the same person.
//!
//! Like whisper, the tool is fetched into Otake's own data directory and
//! never touches a system installation.

use std::collections::BTreeMap;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncSeekExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::whisper::{self, Segment, Transcript};
use crate::{Error, Result};

pub const PINNED_VERSION: &str = "2.0.3";
const RELEASES: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download";
const BINARY: &str = "sherpa-onnx-offline-speaker-diarization";
const SEGMENTATION_DIR: &str = "sherpa-onnx-pyannote-segmentation-3-0";
const SEGMENTATION_FILE: &str = "segmentation.onnx";
const EMBEDDING_FILE: &str = "nemo_en_titanet_small.onnx";
/// Voice prints closer than this are one speaker. Lower splits one person
/// into several speakers, higher merges different people.
const CLUSTER_THRESHOLD: &str = "0.9";
/// The threshold when something else names the voices (the tiles of a
/// recorded call): a person comes out as several voices, but two people
/// seldom as one. Measured on a meeting of six: at 0.9 two men who spoke
/// most were one voice, at 0.5 nine in ten voices were one person's.
const FINE_THRESHOLD: &str = "0.5";
/// Room for the voices of one window in the numbering of [`fine_turns_of`].
const VOICES_PER_WINDOW: u32 = 1000;
/// Diarization runs at several times realtime; this leaves room for a slow
/// machine before a hung process is given up on.
const DEADLINE_FACTOR: u64 = 2;
const BASE_DEADLINE: Duration = Duration::from_secs(600);
/// A paragraph of one speaker is broken after about this much speech.
const PARAGRAPH_MS: u64 = 60_000;
/// A "speaker" heard for less than this, and for less than `MINOR_SHARE` of
/// the recording, is clustering noise: a cough, an echo, two people at once.
const MINOR_MS: u64 = 20_000;
const MINOR_SHARE: u64 = 50;
const NAME_MAX_CHARS: usize = 60;
/// A recording up to this long is told apart in one run.
const SINGLE_RUN_MS: u64 = 15 * 60_000;
/// A longer one in windows of about this length.
const WINDOW_MS: u64 = 10 * 60_000;
/// What the linking run hears of each voice of a window: this many of its
/// longest turns, this much from the middle of each.
const SAMPLE_PIECES: usize = 2;
const SAMPLE_PIECE_MS: u64 = 6_000;
/// A turn shorter than this is too little to recognise a voice by.
const SAMPLE_MIN_MS: u64 = 2_000;
/// Silence between two samples.
const SAMPLE_GAP_MS: u64 = 1_000;
/// Share of the progress the windows take; the linking run takes the rest.
const WINDOWS_PERCENT: u64 = 85;
/// Bytes per millisecond of the audio `whisper::to_wav` writes (16 kHz,
/// mono, 16 bit).
const BYTES_PER_MS: u64 = 32;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DiarizeProbe {
    pub ready: bool,
    pub detail: String,
    pub installable: bool,
}

/// One speaker of a recording as stored: `id` is `S1`, `S2`, … in the order
/// of first speech.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeakerInfo {
    pub id: String,
    pub seconds: u64,
}

/// A speaker as the API shows it: `name` is empty until someone names the
/// voice (the text then reads `Speaker N`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SpeakerView {
    pub id: String,
    pub name: String,
    pub seconds: u64,
}

/// A stretch of speech by one speaker, as the tool reports it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turn {
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker: u32,
}

fn root() -> Result<PathBuf> {
    dirs::data_dir()
        .map(|dir| dir.join("otake").join("diarization"))
        .ok_or_else(|| Error::internal("no data directory for this user"))
}

fn version_dir() -> Result<PathBuf> {
    Ok(root()?.join(format!("v{PINNED_VERSION}")))
}

/// The release archive holding the tool for this platform.
fn platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("linux-x64-static"),
        ("linux", "aarch64") => Some("linux-aarch64-static"),
        ("macos", _) => Some("osx-universal2-static"),
        _ => None,
    }
}

struct Files {
    binary: PathBuf,
    segmentation: PathBuf,
    embedding: PathBuf,
}

fn files() -> Result<Files> {
    let dir = version_dir()?;
    Ok(Files {
        binary: dir.join(BINARY),
        segmentation: dir.join(SEGMENTATION_FILE),
        embedding: dir.join(EMBEDDING_FILE),
    })
}

impl Files {
    fn missing(&self) -> Vec<&'static str> {
        [
            (&self.binary, "the diarization tool"),
            (&self.segmentation, "the segmentation model"),
            (&self.embedding, "the voice model"),
        ]
        .into_iter()
        .filter(|(path, _)| !path.is_file())
        .map(|(_, name)| name)
        .collect()
    }
}

pub async fn probe() -> DiarizeProbe {
    let installable = platform().is_some() && whisper::on_path("tar").is_some();
    let Ok(files) = files() else {
        return DiarizeProbe {
            ready: false,
            detail: "no data directory for this user".into(),
            installable: false,
        };
    };
    let missing = files.missing();
    if missing.is_empty() {
        return DiarizeProbe {
            ready: true,
            detail: format!(
                "sherpa-onnx {PINNED_VERSION} with pyannote segmentation 3.0 and a TitaNet voice model"
            ),
            installable,
        };
    }
    let detail = if platform().is_none() {
        "Speaker recognition is not available for this platform yet".to_owned()
    } else if missing.len() == 3 {
        "Not installed. Installing downloads about 460 MB once and keeps 80 MB".to_owned()
    } else {
        format!("Incomplete: {} missing", missing.join(", "))
    };
    DiarizeProbe {
        ready: false,
        detail,
        installable,
    }
}

/// Fetch the tool and its two models. Safe to run again: finished parts are
/// kept and an interrupted download resumes.
pub async fn install(step: &(dyn Fn(&str) + Send + Sync)) -> Result<()> {
    let platform = platform().ok_or_else(|| {
        Error::unavailable("speaker recognition is not available for this platform yet")
    })?;
    if whisper::on_path("tar").is_none() {
        return Err(Error::unavailable(
            "installing speaker recognition needs `tar` on the PATH",
        ));
    }
    let files = files()?;
    let dir = version_dir()?;
    tokio::fs::create_dir_all(&dir).await?;
    let http = whisper::http_client()?;

    if !files.embedding.is_file() {
        let url = format!("{RELEASES}/speaker-recongition-models/{EMBEDDING_FILE}");
        whisper::download(&http, &url, &files.embedding, "the voice model", step).await?;
    }
    if !files.segmentation.is_file() {
        let archive = dir.join("segmentation.tar.bz2");
        let url = format!("{RELEASES}/speaker-segmentation-models/{SEGMENTATION_DIR}.tar.bz2");
        whisper::download(&http, &url, &archive, "the segmentation model", step).await?;
        extract(
            &archive,
            &format!("{SEGMENTATION_DIR}/model.onnx"),
            &files.segmentation,
        )
        .await?;
        let _ = tokio::fs::remove_file(&archive).await;
    }
    if !files.binary.is_file() {
        let name = format!("sherpa-onnx-v{PINNED_VERSION}-{platform}");
        let archive = dir.join("sherpa-onnx.tar.bz2");
        let url = format!("{RELEASES}/v{PINNED_VERSION}/{name}.tar.bz2");
        whisper::download(&http, &url, &archive, "the diarization tool", step).await?;
        step("Unpacking the diarization tool (a few minutes)");
        extract(&archive, &format!("{name}/bin/{BINARY}"), &files.binary).await?;
        let _ = tokio::fs::remove_file(&archive).await;
        make_executable(&files.binary).await?;
    }
    step("Speaker recognition is ready");
    Ok(())
}

/// Take the one file `member` out of a `.tar.bz2` archive and put it at `dest`.
async fn extract(archive: &Path, member: &str, dest: &Path) -> Result<()> {
    let scratch = tempfile::Builder::new()
        .prefix("otake-unpack-")
        .tempdir_in(dest.parent().unwrap_or(Path::new(".")))?;
    // Stop reading at the file: the archive is large and the rest of it is
    // of no use. GNU tar and bsdtar spell that differently.
    let version = Command::new("tar").arg("--version").output().await;
    let gnu = version.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).contains("GNU tar"));
    let stop_at_first = if gnu { "--occurrence=1" } else { "-q" };
    let output = Command::new("tar")
        .arg("-xjf")
        .arg(archive)
        .arg("-C")
        .arg(scratch.path())
        .arg(stop_at_first)
        .arg(member)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| Error::unavailable(format!("could not run tar: {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(Error::unavailable(format!(
            "could not unpack {member}: {}",
            whisper::last_line(&stderr)
        )));
    }
    tokio::fs::rename(scratch.path().join(member), dest).await?;
    Ok(())
}

#[cfg(unix)]
async fn make_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).await?;
    Ok(())
}

#[cfg(not(unix))]
async fn make_executable(_path: &Path) -> Result<()> {
    Ok(())
}

/// Who speaks when in any audio or video file ffmpeg can read. `progress`
/// receives 0 to 100.
pub async fn turns_of(input: &Path, progress: &(dyn Fn(u8) + Send + Sync)) -> Result<Vec<Turn>> {
    let scratch = tempfile::Builder::new()
        .prefix("otake-speakers-")
        .tempdir()?;
    let wav = scratch.path().join("audio.wav");
    whisper::to_wav(input, &wav).await?;
    let seconds = whisper::wav_seconds(&wav).await?;
    turns(&wav, seconds, progress).await
}

/// Voices told apart finely, for a recording whose speakers something else
/// names. Every window of about ten minutes numbers its voices on its own:
/// `speaker` is unique across the windows, and nothing says which voices
/// of two windows are one person. `progress` receives 0 to 100.
pub async fn fine_turns_of(
    input: &Path,
    progress: &(dyn Fn(u8) + Send + Sync),
) -> Result<Vec<Turn>> {
    let scratch = tempfile::Builder::new().prefix("otake-voices-").tempdir()?;
    let wav = scratch.path().join("audio.wav");
    whisper::to_wav(input, &wav).await?;
    let audio = Pcm::open(&wav).await?;
    let piece = scratch.path().join("piece.wav");
    let windows = windows(audio.ms());
    let mut turns = Vec::new();
    for (index, (start, end)) in windows.iter().enumerate() {
        write_wav(&piece, &[audio.read(*start, *end).await?]).await?;
        let within = |percent: u8| {
            let done = index as u64 * 100 + u64::from(percent);
            progress((done / windows.len() as u64) as u8);
        };
        let seconds = (end - start).div_ceil(1000);
        for turn in run_tool(&piece, seconds, FINE_THRESHOLD, &within).await? {
            turns.push(Turn {
                start_ms: start + turn.start_ms,
                end_ms: start + turn.end_ms,
                speaker: index as u32 * VOICES_PER_WINDOW + turn.speaker,
            });
        }
    }
    turns.sort_by_key(|turn| turn.start_ms);
    Ok(turns)
}

/// The percentage on one of the tool's progress lines, `progress 42.10%`.
fn parse_progress(line: &str) -> Option<u8> {
    let percent = line.trim().strip_prefix("progress ")?.strip_suffix('%')?;
    Some(percent.parse::<f32>().ok()?.clamp(0.0, 100.0) as u8)
}

/// Who speaks when in `wav`, a 16 kHz mono WAV file of `audio_seconds`.
pub async fn turns(
    wav: &Path,
    audio_seconds: u64,
    progress: &(dyn Fn(u8) + Send + Sync),
) -> Result<Vec<Turn>> {
    if audio_seconds * 1000 <= SINGLE_RUN_MS {
        return run_tool(wav, audio_seconds, CLUSTER_THRESHOLD, progress).await;
    }
    let audio = Pcm::open(wav).await?;
    let scratch = tempfile::Builder::new()
        .prefix("otake-speakers-")
        .tempdir()?;
    let piece = scratch.path().join("piece.wav");

    // Every window on its own: the voices of one window are numbered
    // without regard to the other windows.
    let windows = windows(audio.ms());
    let mut heard: Vec<Vec<Turn>> = Vec::with_capacity(windows.len());
    for (index, (start, end)) in windows.iter().enumerate() {
        write_wav(&piece, &[audio.read(*start, *end).await?]).await?;
        let within = |percent: u8| {
            let done = index as u64 * 100 + u64::from(percent);
            progress((done * WINDOWS_PERCENT / (windows.len() as u64 * 100)) as u8);
        };
        heard.push(
            run_tool(
                &piece,
                (end - start).div_ceil(1000),
                CLUSTER_THRESHOLD,
                &within,
            )
            .await?,
        );
    }

    // One recording of samples of every voice, and where each sample is in it.
    let silence = vec![0u8; (SAMPLE_GAP_MS * BYTES_PER_MS) as usize];
    let mut parts: Vec<Vec<u8>> = Vec::new();
    let mut placed: Vec<Sample> = Vec::new();
    let mut at = 0;
    for (index, turns) in heard.iter().enumerate() {
        for sample in samples(index, turns) {
            let offset = windows[index].0;
            let sound = audio
                .read(offset + sample.start_ms, offset + sample.end_ms)
                .await?;
            let length = sound.len() as u64 / BYTES_PER_MS;
            placed.push(Sample {
                start_ms: at,
                end_ms: at + length,
                ..sample
            });
            at += length + SAMPLE_GAP_MS;
            parts.push(sound);
            parts.push(silence.clone());
        }
    }
    let linked = if placed.is_empty() {
        Vec::new()
    } else {
        write_wav(&piece, &parts).await?;
        drop(parts);
        let linking = |percent: u8| {
            progress((WINDOWS_PERCENT + u64::from(percent) * (100 - WINDOWS_PERCENT) / 100) as u8);
        };
        run_tool(&piece, at.div_ceil(1000), CLUSTER_THRESHOLD, &linking).await?
    };
    Ok(joined(&windows, &heard, &link(&placed, &linked)))
}

/// A voice of one window of a long recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Voice {
    window: usize,
    speaker: u32,
}

/// A stretch of speech that shows what a voice sounds like.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample {
    voice: Voice,
    start_ms: u64,
    end_ms: u64,
}

/// The windows a recording of `total_ms` is told apart in: equal parts of
/// at most [`WINDOW_MS`], so that the last one is not a leftover of seconds.
fn windows(total_ms: u64) -> Vec<(u64, u64)> {
    let count = total_ms.div_ceil(WINDOW_MS).max(1);
    let length = total_ms.div_ceil(count);
    (0..count)
        .map(|index| (index * length, ((index + 1) * length).min(total_ms)))
        .collect()
}

/// The samples of the voices of one window: of each voice its longest
/// turns, where it is least likely that somebody else is heard too.
fn samples(window: usize, turns: &[Turn]) -> Vec<Sample> {
    let mut by_voice: BTreeMap<u32, Vec<&Turn>> = BTreeMap::new();
    for turn in turns {
        by_voice.entry(turn.speaker).or_default().push(turn);
    }
    let mut samples = Vec::new();
    for (speaker, mut turns) in by_voice {
        turns.sort_by_key(|turn| std::cmp::Reverse(turn.end_ms - turn.start_ms));
        for turn in turns.into_iter().take(SAMPLE_PIECES) {
            let length = turn.end_ms - turn.start_ms;
            if length < SAMPLE_MIN_MS {
                break;
            }
            let start_ms = turn.start_ms + length.saturating_sub(SAMPLE_PIECE_MS) / 2;
            samples.push(Sample {
                voice: Voice { window, speaker },
                start_ms,
                end_ms: start_ms + length.min(SAMPLE_PIECE_MS),
            });
        }
    }
    samples
}

/// Which speaker of the linking run each voice is: the one heard for most
/// of its samples. `placed` are the samples as they lie in the recording of
/// samples, `linked` the turns found in it.
fn link(placed: &[Sample], linked: &[Turn]) -> BTreeMap<Voice, u32> {
    let mut votes: BTreeMap<Voice, BTreeMap<u32, u64>> = BTreeMap::new();
    for sample in placed {
        for turn in linked {
            let shared = turn
                .end_ms
                .min(sample.end_ms)
                .saturating_sub(turn.start_ms.max(sample.start_ms));
            if shared > 0 {
                *votes
                    .entry(sample.voice)
                    .or_default()
                    .entry(turn.speaker)
                    .or_default() += shared;
            }
        }
    }
    votes
        .into_iter()
        .filter_map(|(voice, heard)| {
            let (speaker, _) = heard.into_iter().max_by_key(|(_, shared)| *shared)?;
            Some((voice, speaker))
        })
        .collect()
}

/// The turns of the whole recording from the turns of its windows. A voice
/// the linking run did not place stays a speaker of its own.
fn joined(
    windows: &[(u64, u64)],
    heard: &[Vec<Turn>],
    speakers: &BTreeMap<Voice, u32>,
) -> Vec<Turn> {
    let mut next = speakers.values().max().map_or(0, |max| max + 1);
    let mut unplaced: BTreeMap<Voice, u32> = BTreeMap::new();
    let mut turns = Vec::new();
    for (window, (found, (offset, _))) in heard.iter().zip(windows).enumerate() {
        for turn in found {
            let voice = Voice {
                window,
                speaker: turn.speaker,
            };
            let speaker = speakers.get(&voice).copied().unwrap_or_else(|| {
                *unplaced.entry(voice).or_insert_with(|| {
                    next += 1;
                    next - 1
                })
            });
            turns.push(Turn {
                start_ms: offset + turn.start_ms,
                end_ms: offset + turn.end_ms,
                speaker,
            });
        }
    }
    turns.sort_by_key(|turn| turn.start_ms);
    turns
}

/// The samples of a WAV file as `whisper::to_wav` writes it.
struct Pcm {
    path: PathBuf,
    offset: u64,
    bytes: u64,
}

impl Pcm {
    /// Finds the `data` chunk: ffmpeg may put a chunk with its own name
    /// before it.
    async fn open(wav: &Path) -> Result<Pcm> {
        let unreadable = || Error::internal("the converted audio is not a WAV file");
        let mut file = tokio::fs::File::open(wav).await?;
        let length = file.metadata().await?.len();
        let mut head = [0u8; 12];
        file.read_exact(&mut head).await.map_err(|_| unreadable())?;
        if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
            return Err(unreadable());
        }
        let mut at = 12;
        loop {
            let mut chunk = [0u8; 8];
            file.seek(SeekFrom::Start(at)).await?;
            file.read_exact(&mut chunk)
                .await
                .map_err(|_| unreadable())?;
            let size = u64::from(u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
            if &chunk[..4] == b"data" {
                // A file written through a pipe has no usable size here.
                let rest = length - (at + 8);
                return Ok(Pcm {
                    path: wav.to_owned(),
                    offset: at + 8,
                    bytes: if size == 0 || size > rest { rest } else { size },
                });
            }
            at += 8 + size + size % 2;
        }
    }

    fn ms(&self) -> u64 {
        self.bytes / BYTES_PER_MS
    }

    /// The samples from `start_ms` to `end_ms`, as far as the audio goes.
    async fn read(&self, start_ms: u64, end_ms: u64) -> Result<Vec<u8>> {
        let start = (start_ms * BYTES_PER_MS).min(self.bytes);
        let end = (end_ms * BYTES_PER_MS).min(self.bytes);
        let mut file = tokio::fs::File::open(&self.path).await?;
        file.seek(SeekFrom::Start(self.offset + start)).await?;
        let mut sound = vec![0u8; (end - start) as usize];
        file.read_exact(&mut sound).await?;
        Ok(sound)
    }
}

/// Write 16 kHz mono 16-bit samples as a WAV file.
async fn write_wav(path: &Path, parts: &[Vec<u8>]) -> Result<()> {
    let bytes: usize = parts.iter().map(Vec::len).sum();
    let bytes = u32::try_from(bytes)
        .ok()
        .filter(|bytes| *bytes <= u32::MAX - 36)
        .ok_or_else(|| Error::internal("too much audio for one WAV file"))?;
    let mut header = Vec::with_capacity(44);
    header.extend_from_slice(b"RIFF");
    header.extend_from_slice(&(bytes + 36).to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes()); // PCM
    header.extend_from_slice(&1u16.to_le_bytes()); // mono
    header.extend_from_slice(&16_000u32.to_le_bytes());
    header.extend_from_slice(&32_000u32.to_le_bytes()); // bytes per second
    header.extend_from_slice(&2u16.to_le_bytes()); // bytes per sample
    header.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    header.extend_from_slice(b"data");
    header.extend_from_slice(&bytes.to_le_bytes());
    let mut file = tokio::fs::File::create(path).await?;
    file.write_all(&header).await?;
    for part in parts {
        file.write_all(part).await?;
    }
    file.flush().await?;
    Ok(())
}

/// One run of the tool over `wav`; voice prints closer than `threshold`
/// are one speaker.
async fn run_tool(
    wav: &Path,
    audio_seconds: u64,
    threshold: &str,
    progress: &(dyn Fn(u8) + Send + Sync),
) -> Result<Vec<Turn>> {
    let files = files()?;
    if !files.missing().is_empty() {
        return Err(Error::unavailable(
            "speaker recognition is not installed: install it from Requirements",
        ));
    }
    let threads = whisper::threads().to_string();
    let mut child = Command::new(&files.binary)
        .arg("--print-args=false")
        .arg(format!(
            "--segmentation.pyannote-model={}",
            files.segmentation.display()
        ))
        .arg(format!("--embedding.model={}", files.embedding.display()))
        .arg(format!("--clustering.cluster-threshold={threshold}"))
        .arg(format!("--segmentation.num-threads={threads}"))
        .arg(format!("--embedding.num-threads={threads}"))
        .arg(wav)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| Error::unavailable(format!("could not start speaker recognition: {e}")))?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(Error::internal("speaker recognition has no output pipes"));
    };

    // The tool reports its progress line by line on stderr and prints the
    // turns on stdout at the end.
    let follow = async {
        let mut lines = BufReader::new(stderr).lines();
        let mut last_line = String::new();
        let mut last_percent = None;
        while let Some(line) = lines.next_line().await? {
            match parse_progress(&line) {
                Some(percent) if last_percent != Some(percent) => {
                    last_percent = Some(percent);
                    progress(percent);
                }
                Some(_) => {}
                None if !line.trim().is_empty() => last_line = line,
                None => {}
            }
        }
        Ok::<_, Error>(last_line)
    };
    let read = async {
        let mut out = String::new();
        BufReader::new(stdout).read_to_string(&mut out).await?;
        Ok::<_, Error>(out)
    };
    let run = async {
        let (last_line, out) = tokio::try_join!(follow, read)?;
        let status = child.wait().await?;
        Ok::<_, Error>((status, last_line, out))
    };
    let deadline = BASE_DEADLINE + Duration::from_secs(audio_seconds * DEADLINE_FACTOR);
    let (status, last_line, out) = tokio::time::timeout(deadline, run).await.map_err(|_| {
        Error::unavailable(format!(
            "speaker recognition did not finish within {} minutes",
            deadline.as_secs() / 60
        ))
    })??;
    if !status.success() {
        return Err(Error::internal(format!(
            "speaker recognition failed ({status}): {last_line}"
        )));
    }
    Ok(parse_turns(&out))
}

/// The tool prints one line per turn: `12.345 -- 20.100 speaker_03`.
fn parse_turns(output: &str) -> Vec<Turn> {
    let mut turns: Vec<Turn> = output
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let start: f64 = words.next()?.parse().ok()?;
            if words.next()? != "--" {
                return None;
            }
            let end: f64 = words.next()?.parse().ok()?;
            let speaker = words.next()?.strip_prefix("speaker_")?.parse().ok()?;
            (end > start && start >= 0.0).then_some(Turn {
                start_ms: (start * 1000.0) as u64,
                end_ms: (end * 1000.0) as u64,
                speaker,
            })
        })
        .collect();
    turns.sort_by_key(|turn| turn.start_ms);
    turns
}

/// The speaker of a transcript segment: whoever speaks for most of it, or,
/// when nobody was detected during it, whoever spoke nearest to it.
fn speaker_of(segment: &Segment, turns: &[Turn]) -> Option<u32> {
    let mut overlap: BTreeMap<u32, u64> = BTreeMap::new();
    // Turns are sorted by start; the ones that can overlap start before the
    // segment ends.
    let upto = turns.partition_point(|turn| turn.start_ms < segment.end_ms);
    for turn in &turns[..upto] {
        let shared = turn
            .end_ms
            .min(segment.end_ms)
            .saturating_sub(turn.start_ms.max(segment.start_ms));
        if shared > 0 {
            *overlap.entry(turn.speaker).or_default() += shared;
        }
    }
    if let Some((speaker, _)) = overlap.into_iter().max_by_key(|(_, shared)| *shared) {
        return Some(speaker);
    }
    let middle = (segment.start_ms + segment.end_ms) / 2;
    turns
        .iter()
        .min_by_key(|turn| {
            if middle < turn.start_ms {
                turn.start_ms - middle
            } else {
                middle.saturating_sub(turn.end_ms)
            }
        })
        .map(|turn| turn.speaker)
}

/// The transcript as a dialogue. Each paragraph starts with
/// `[hh:mm:ss] {{S1}}:`; the `{{S1}}` placeholders become names in
/// [`render`], so renaming a speaker never rewrites the stored text.
/// Without turns the plain transcript is returned and no speakers.
pub fn label(transcript: &Transcript, turns: &[Turn]) -> (String, Vec<SpeakerInfo>) {
    let (text, speakers, _) = labelled(transcript, turns, true);
    (text, speakers)
}

/// [`label`] for turns that come with names (`Turn::speaker` is an index
/// into `names`): also returns the name of every speaker, by id. A name on
/// screen for a moment is a person, not clustering noise, and stays.
pub fn label_named(
    transcript: &Transcript,
    turns: &[Turn],
    names: &[String],
) -> (String, Vec<SpeakerInfo>, BTreeMap<String, String>) {
    let (text, speakers, order) = labelled(transcript, turns, false);
    let named = speakers
        .iter()
        .zip(&order)
        .filter_map(|(speaker, raw)| {
            let name = names.get(*raw as usize)?;
            Some((speaker.id.clone(), name.clone()))
        })
        .collect();
    (text, speakers, named)
}

/// The dialogue, its speakers, and the raw speaker behind each of them.
fn labelled(
    transcript: &Transcript,
    turns: &[Turn],
    fold_minor: bool,
) -> (String, Vec<SpeakerInfo>, Vec<u32>) {
    if turns.is_empty() {
        return (transcript.to_text(), Vec::new(), Vec::new());
    }
    // (segment, raw speaker), without empty and looped segments.
    let mut spoken: Vec<(&Segment, u32)> = Vec::new();
    for segment in &transcript.segments {
        let text = segment.text.trim();
        if text.is_empty()
            || spoken
                .last()
                .is_some_and(|(prev, _)| prev.text.trim() == text)
        {
            continue;
        }
        if let Some(speaker) = speaker_of(segment, turns) {
            spoken.push((segment, speaker));
        }
    }

    // Fold clustering noise into the conversation around it.
    let mut talk: BTreeMap<u32, u64> = BTreeMap::new();
    for (segment, speaker) in &spoken {
        *talk.entry(*speaker).or_default() += segment.end_ms.saturating_sub(segment.start_ms);
    }
    let total: u64 = talk.values().sum();
    let minor = |speaker: u32| {
        let ms = talk.get(&speaker).copied().unwrap_or(0);
        ms < MINOR_MS && ms * MINOR_SHARE < total
    };
    if fold_minor && talk.keys().any(|speaker| !minor(*speaker)) {
        let mut last_major = spoken.iter().map(|(_, s)| *s).find(|s| !minor(*s));
        for (_, speaker) in &mut spoken {
            if minor(*speaker) {
                if let Some(major) = last_major {
                    *speaker = major;
                }
            } else {
                last_major = Some(*speaker);
            }
        }
    }

    // Number the speakers in the order they first speak.
    let mut order: Vec<u32> = Vec::new();
    let mut seconds: Vec<u64> = Vec::new();
    let mut out = String::new();
    let mut current: Option<usize> = None;
    let mut speech_in_paragraph = 0;
    for (segment, speaker) in &spoken {
        let index = match order.iter().position(|known| known == speaker) {
            Some(index) => index,
            None => {
                order.push(*speaker);
                seconds.push(0);
                order.len() - 1
            }
        };
        let length = segment.end_ms.saturating_sub(segment.start_ms);
        seconds[index] += length;
        if current != Some(index) || speech_in_paragraph >= PARAGRAPH_MS {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&format!(
                "[{}] {{{{S{}}}}}: ",
                whisper::clock(segment.start_ms),
                index + 1
            ));
            current = Some(index);
            speech_in_paragraph = 0;
        } else {
            out.push(' ');
        }
        out.push_str(segment.text.trim());
        speech_in_paragraph += length;
    }
    let speakers = seconds
        .into_iter()
        .enumerate()
        .map(|(index, ms)| SpeakerInfo {
            id: format!("S{}", index + 1),
            seconds: ms / 1000,
        })
        .collect();
    (out, speakers, order)
}

fn default_name(id: &str) -> String {
    format!("Speaker {}", id.trim_start_matches('S'))
}

fn name_of(id: &str, names: &BTreeMap<String, String>) -> String {
    names
        .get(id)
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .map_or_else(|| default_name(id), str::to_owned)
}

/// The stored text with every speaker placeholder replaced by a name.
pub fn render(text: &str, speakers: &[SpeakerInfo], names: &BTreeMap<String, String>) -> String {
    let mut out = text.to_owned();
    for speaker in speakers {
        let placeholder = format!("{{{{{}}}}}", speaker.id);
        out = out.replace(&placeholder, &name_of(&speaker.id, names));
    }
    out
}

pub fn views(speakers: &[SpeakerInfo], names: &BTreeMap<String, String>) -> Vec<SpeakerView> {
    speakers
        .iter()
        .map(|speaker| SpeakerView {
            id: speaker.id.clone(),
            name: names
                .get(&speaker.id)
                .map(|name| name.trim().to_owned())
                .unwrap_or_default(),
            seconds: speaker.seconds,
        })
        .collect()
}

/// The names to store after the user sent `input` for these speakers:
/// unknown ids are refused, an empty name goes back to `Speaker N`.
pub fn updated_names(
    speakers: &[SpeakerInfo],
    current: &BTreeMap<String, String>,
    input: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>> {
    let mut names = current.clone();
    for (id, name) in input {
        if !speakers.iter().any(|speaker| &speaker.id == id) {
            return Err(Error::invalid(format!(
                "this recording has no speaker {id}"
            )));
        }
        let name = name.trim();
        if name.chars().count() > NAME_MAX_CHARS {
            return Err(Error::invalid(format!(
                "a speaker's name is at most {NAME_MAX_CHARS} characters"
            )));
        }
        if name.contains(['\n', '\r', '{', '}']) {
            return Err(Error::invalid(
                "a speaker's name cannot contain line breaks or braces",
            ));
        }
        if name.is_empty() {
            names.remove(id);
        } else {
            names.insert(id.clone(), name.to_owned());
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(start_s: u64, end_s: u64, text: &str) -> Segment {
        Segment {
            start_ms: start_s * 1000,
            end_ms: end_s * 1000,
            text: text.into(),
            confidence: None,
        }
    }

    fn turn(start_s: u64, end_s: u64, speaker: u32) -> Turn {
        Turn {
            start_ms: start_s * 1000,
            end_ms: end_s * 1000,
            speaker,
        }
    }

    fn transcript(segments: Vec<Segment>) -> Transcript {
        Transcript {
            language: "id".into(),
            segments,
        }
    }

    #[test]
    fn tool_output_is_parsed_and_sorted() {
        let output =
            "noise line\n30.5 -- 41.25 speaker_01\n0.318 -- 6.865 speaker_00\n9 -- 9 speaker_02\n";
        assert_eq!(
            parse_turns(output),
            vec![
                Turn {
                    start_ms: 318,
                    end_ms: 6865,
                    speaker: 0
                },
                Turn {
                    start_ms: 30500,
                    end_ms: 41250,
                    speaker: 1
                },
            ]
        );
    }

    #[test]
    fn a_long_recording_is_cut_into_equal_windows() {
        assert_eq!(windows(WINDOW_MS), vec![(0, WINDOW_MS)]);
        // 16 minutes: two windows of eight, not one of ten and one of six.
        assert_eq!(
            windows(16 * 60_000),
            vec![(0, 8 * 60_000), (8 * 60_000, 16 * 60_000)]
        );
        let cut = windows(9_725_400);
        assert_eq!(cut.len(), 17);
        assert_eq!(cut.first().map(|w| w.0), Some(0));
        assert_eq!(cut.last().map(|w| w.1), Some(9_725_400));
        assert!(cut.windows(2).all(|pair| pair[0].1 == pair[1].0));
    }

    #[test]
    fn a_voice_is_sampled_from_the_middle_of_its_longest_turns() {
        let turns = [
            turn(0, 30, 0),
            turn(30, 31, 1),
            turn(40, 44, 0),
            turn(50, 53, 0),
            turn(60, 62, 0),
        ];
        let picked = samples(4, &turns);
        let voice = Voice {
            window: 4,
            speaker: 0,
        };
        // The two longest turns of speaker 0; speaker 1 said too little.
        assert_eq!(
            picked,
            vec![
                Sample {
                    voice,
                    start_ms: 12_000,
                    end_ms: 18_000
                },
                Sample {
                    voice,
                    start_ms: 40_000,
                    end_ms: 44_000
                },
            ]
        );
    }

    #[test]
    fn voices_of_different_windows_become_one_speaker_through_their_samples() {
        let windows = [(0, 600_000), (600_000, 1_200_000)];
        // The same two people in both windows, numbered the other way round
        // in the second, where a third voice coughs once.
        let heard = vec![
            vec![turn(0, 10, 0), turn(10, 20, 1)],
            vec![turn(0, 10, 0), turn(10, 20, 1), turn(20, 21, 2)],
        ];
        let voice = |window, speaker| Voice { window, speaker };
        let sample = |voice, start_s: u64, end_s: u64| Sample {
            voice,
            start_ms: start_s * 1000,
            end_ms: end_s * 1000,
        };
        let placed = [
            sample(voice(0, 0), 0, 8),
            sample(voice(0, 1), 9, 17),
            sample(voice(1, 0), 18, 26),
            sample(voice(1, 1), 27, 35),
        ];
        // The linking run hears speaker 7 in the first and last sample and
        // speaker 3 in the two between, with a little spill-over.
        let linked = [turn(0, 9, 7), turn(9, 26, 3), turn(26, 35, 7)];
        let speakers = link(&placed, &linked);
        assert_eq!(speakers[&voice(0, 0)], 7);
        assert_eq!(speakers[&voice(0, 1)], 3);
        assert_eq!(speakers[&voice(1, 0)], 3);
        assert_eq!(speakers[&voice(1, 1)], 7);

        let turns = joined(&windows, &heard, &speakers);
        let told: Vec<(u64, u32)> = turns
            .iter()
            .map(|t| (t.start_ms / 1000, t.speaker))
            .collect();
        assert_eq!(
            told,
            vec![(0, 7), (10, 3), (600, 3), (610, 7), (620, 8)],
            "the unplaced voice is a speaker of its own"
        );
    }

    #[tokio::test]
    async fn samples_are_cut_out_of_a_wav_file_and_written_as_one() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.wav");
        // Three seconds whose every millisecond holds its own number, behind
        // the extra chunk ffmpeg writes.
        let sound: Vec<u8> = (0..3000u32)
            .flat_map(|ms| vec![(ms % 251) as u8; BYTES_PER_MS as usize])
            .collect();
        write_wav(&source, &[sound]).await.unwrap();
        let mut bytes = std::fs::read(&source).unwrap();
        let list = b"LIST\x05\x00\x00\x00INFO!\x00";
        bytes.splice(36..36, list.iter().copied());
        std::fs::write(&source, &bytes).unwrap();

        let audio = Pcm::open(&source).await.unwrap();
        assert_eq!(audio.ms(), 3000);
        let cut = audio.read(1000, 1002).await.unwrap();
        assert_eq!(cut.len(), 2 * BYTES_PER_MS as usize);
        assert!(cut[..32].iter().all(|b| *b == (1000 % 251) as u8));
        assert!(cut[32..].iter().all(|b| *b == (1001 % 251) as u8));
        assert_eq!(audio.read(2999, 9000).await.unwrap().len(), 32);

        let copy = dir.path().join("copy.wav");
        write_wav(&copy, &[cut.clone(), cut]).await.unwrap();
        assert_eq!(Pcm::open(&copy).await.unwrap().ms(), 4);
    }

    #[test]
    fn progress_lines_are_read_as_percentages() {
        assert_eq!(parse_progress("progress 22.14%"), Some(22));
        assert_eq!(parse_progress("progress 100.00%"), Some(100));
        assert_eq!(parse_progress("Started"), None);
    }

    #[test]
    fn speakers_are_numbered_by_first_speech_and_paragraphs_follow_turns() {
        // The tool's speaker 7 talks first, so it becomes S1.
        let turns = [turn(0, 60, 7), turn(60, 90, 2), turn(90, 150, 7)];
        let spoken = transcript(vec![
            segment(0, 30, "Selamat pagi."),
            segment(30, 58, "Kita mulai rapatnya."),
            segment(61, 88, "Baik, stok dulu."),
            segment(91, 149, "Setuju."),
        ]);
        let (text, speakers) = label(&spoken, &turns);
        assert_eq!(
            text,
            "[00:00:00] {{S1}}: Selamat pagi. Kita mulai rapatnya.\n\n\
             [00:01:01] {{S2}}: Baik, stok dulu.\n\n\
             [00:01:31] {{S1}}: Setuju."
        );
        assert_eq!(
            speakers,
            vec![
                SpeakerInfo {
                    id: "S1".into(),
                    seconds: 116
                },
                SpeakerInfo {
                    id: "S2".into(),
                    seconds: 27
                },
            ]
        );
    }

    #[test]
    fn a_segment_goes_to_whoever_speaks_most_of_it_or_nearest() {
        let turns = [turn(0, 10, 0), turn(10, 40, 1), turn(100, 130, 0)];
        // 4 s of speaker 0, 6 s of speaker 1.
        assert_eq!(speaker_of(&segment(6, 16, "x"), &turns), Some(1));
        // Nobody detected between 40 and 100: 90 to 95 is nearest to the turn at 100.
        assert_eq!(speaker_of(&segment(90, 95, "x"), &turns), Some(0));
        assert_eq!(speaker_of(&segment(45, 50, "x"), &turns), Some(1));
    }

    #[test]
    fn a_voice_heard_for_a_moment_joins_the_speaker_before_it() {
        let turns = [turn(0, 600, 0), turn(600, 603, 5), turn(603, 1200, 1)];
        let spoken = transcript(vec![
            segment(0, 590, "Panjang."),
            segment(600, 603, "Ehm."),
            segment(604, 1190, "Jawaban."),
        ]);
        let (text, speakers) = label(&spoken, &turns);
        assert_eq!(speakers.len(), 2, "{text}");
        assert!(text.contains("{{S1}}: Panjang."), "{text}");
        assert!(text.contains("Ehm."), "{text}");
        assert!(!text.contains("{{S3}}"), "{text}");
    }

    #[test]
    fn a_long_turn_is_broken_into_paragraphs_with_its_speaker() {
        let turns = [turn(0, 300, 0)];
        let spoken = transcript(vec![
            segment(0, 40, "Satu."),
            segment(40, 80, "Dua."),
            segment(80, 120, "Tiga."),
        ]);
        let (text, _) = label(&spoken, &turns);
        assert_eq!(
            text,
            "[00:00:00] {{S1}}: Satu. Dua.\n\n[00:01:20] {{S1}}: Tiga."
        );
    }

    #[test]
    fn without_turns_the_plain_transcript_is_kept() {
        let spoken = transcript(vec![segment(0, 5, "Halo.")]);
        let (text, speakers) = label(&spoken, &[]);
        assert_eq!(text, "[00:00:00] Halo.");
        assert!(speakers.is_empty());
    }

    #[test]
    fn names_replace_placeholders_and_default_to_speaker_n() {
        let speakers = vec![
            SpeakerInfo {
                id: "S1".into(),
                seconds: 10,
            },
            SpeakerInfo {
                id: "S10".into(),
                seconds: 5,
            },
        ];
        let names = BTreeMap::from([("S1".to_owned(), "Bu Rina".to_owned())]);
        assert_eq!(
            render("{{S1}}: a\n\n{{S10}}: b", &speakers, &names),
            "Bu Rina: a\n\nSpeaker 10: b"
        );
        let shown = views(&speakers, &names);
        assert_eq!(
            (shown[0].name.as_str(), shown[1].name.as_str()),
            ("Bu Rina", "")
        );
    }

    #[test]
    fn names_are_validated_and_an_empty_name_resets() {
        let speakers = vec![SpeakerInfo {
            id: "S1".into(),
            seconds: 10,
        }];
        let current = BTreeMap::from([("S1".to_owned(), "Old".to_owned())]);
        let set = |id: &str, name: &str| {
            updated_names(
                &speakers,
                &current,
                &BTreeMap::from([(id.to_owned(), name.to_owned())]),
            )
        };
        assert_eq!(set("S1", "  Pak Budi ").unwrap()["S1"], "Pak Budi");
        assert!(set("S1", " ").unwrap().is_empty());
        assert!(set("S2", "x").is_err());
        assert!(set("S1", "{{S1}}").is_err());
    }

    #[test]
    fn named_turns_give_every_speaker_a_name_however_briefly_they_speak() {
        let heard = transcript(vec![
            segment(0, 60, "Selamat sore semuanya, kita mulai."),
            segment(60, 63, "Dinda dari Prismatech."),
            segment(63, 400, "Baik, kita lanjut ke agenda."),
        ]);
        // Speaker 1 of the video is never heard: names follow who speaks.
        let turns = [turn(0, 60, 2), turn(60, 63, 0), turn(63, 400, 2)];
        let names = ["Adinda".to_owned(), "Deni".to_owned(), "Panji".to_owned()];
        let (text, speakers, named) = label_named(&heard, &turns, &names);
        assert_eq!(speakers.len(), 2);
        assert_eq!(named["S1"], "Panji");
        assert_eq!(named["S2"], "Adinda");
        assert!(
            render(&text, &speakers, &named).contains("[00:01:00] Adinda: Dinda dari Prismatech."),
            "{text}"
        );
        // The same turns as voices: three seconds of a voice are noise.
        assert_eq!(label(&heard, &turns).1.len(), 1);
    }
}
