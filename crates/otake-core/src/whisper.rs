//! Local speech to text with whisper.cpp.
//!
//! whisper.cpp publishes no prebuilt binaries for Linux or macOS, so Otake
//! builds `whisper-cli` from the pinned source tag into its data directory.
//! A `whisper-cli` on `PATH` is used when Otake has not built one. Models are
//! ggml files downloaded next to it, plus the Silero VAD model that trims
//! silence before recognition.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::{Error, Result};

/// The whisper.cpp release Otake builds.
pub const PINNED_VERSION: &str = "1.9.6";
/// The model used when the instance does not choose one.
pub const DEFAULT_MODEL: &str = "small";

const BINARY: &str = if cfg!(windows) {
    "whisper-cli.exe"
} else {
    "whisper-cli"
};
const MODELS_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";
const VAD_URL: &str =
    "https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v5.1.2.bin";
const VAD_FILE: &str = "ggml-silero-v5.1.2.bin";
/// Size of the VAD model as published; anything else is a truncated download.
const VAD_BYTES: u64 = 885_098;

/// A C++ build with one job per core exhausts memory on large machines.
const MAX_BUILD_JOBS: usize = 8;
/// Overrides the number of threads a transcription uses.
const THREADS_ENV: &str = "OTAKE_WHISPER_THREADS";
/// Output kept from a failed build or transcription for the error message.
const LOG_TAIL_LINES: usize = 20;
const REPORT_EVERY: Duration = Duration::from_secs(1);
/// The canonical 16 kHz, 16-bit, mono WAV layout as ffmpeg writes it.
const WAV_HEADER_BYTES: u64 = 44;
const WAV_BYTES_PER_SECOND: u64 = 16_000 * 2;
/// A transcript is shown in paragraphs of about this much speech.
const PARAGRAPH_MS: u64 = 60_000;
/// Floor of the transcription deadline, for short clips and model loading.
const BASE_DEADLINE: Duration = Duration::from_secs(600);
/// Allowance per second of audio. CPU transcription of the larger models runs
/// slower than real time; a deadline that generous only catches a hang.
const SLOWEST_REALTIME_FACTOR: u64 = 6;
/// What every recording goes through before it is listened to: the band
/// speech lives in. Below it is rumble and hum, above it hiss. Measured on a
/// meeting with a room far from its microphone: sentences made up from the
/// room's murmur went away, and over ten minutes of plain talk the segments
/// whisper was sure of (0.9 and up) went from 58 to 100 with nothing lost.
const SPEECH_BAND: &str = "highpass=f=100,lowpass=f=7500";
/// A segment whisper is less sure of than this is noise: words made up from
/// murmur, a cough, a door. In the same measurements made-up sentences came
/// with 0.34 to 0.55, speech with 0.8 to 1.0.
const NOISE_CONFIDENCE: f32 = 0.6;
/// In Otake's build directory: what the build computes on (`Metal`, `CUDA`, `CPU`).
const ACCELERATION_FILE: &str = "acceleration";

/// A model whisper.cpp publishes for download.
#[derive(Debug, Clone, Serialize)]
pub struct ModelInfo {
    pub name: &'static str,
    pub size_mb: u32,
    pub note: &'static str,
}

/// The multilingual models Otake offers, smallest first.
pub const MODELS: &[ModelInfo] = &[
    ModelInfo {
        name: "tiny",
        size_mb: 75,
        note: "Fastest and least accurate; fine for clear speech",
    },
    ModelInfo {
        name: "base",
        size_mb: 142,
        note: "Fast; misses words in noisy or accented speech",
    },
    ModelInfo {
        name: "small",
        size_mb: 466,
        note: "Good balance of speed and accuracy on a laptop CPU (default)",
    },
    ModelInfo {
        name: "medium",
        size_mb: 1500,
        note: "More accurate than small; several times slower on a CPU",
    },
    ModelInfo {
        name: "large-v3-turbo-q5_0",
        size_mb: 547,
        note: "Close to the largest model at a smaller size; slow on a CPU",
    },
    ModelInfo {
        name: "large-v3-turbo",
        size_mb: 1600,
        note: "Close to the most accurate at half its time; slow on a CPU without a GPU",
    },
    ModelInfo {
        name: "large-v3",
        size_mb: 3100,
        note: "Most accurate, above all for names and terms; twice as slow as large-v3-turbo, for a GPU",
    },
];

/// What is installed for local speech to text.
#[derive(Debug, Clone, Serialize)]
pub struct WhisperProbe {
    /// A usable `whisper-cli`: Otake's own build first, else one on `PATH`.
    pub binary: Option<String>,
    /// `"otake"` or `"path"`.
    pub source: Option<&'static str>,
    /// [`PINNED_VERSION`] for Otake's build; `None` for one on `PATH`.
    pub version: Option<String>,
    /// Installed model names, in [`MODELS`] order.
    pub models: Vec<String>,
    /// The VAD model is installed.
    pub vad: bool,
    /// Of `"cmake"`, `"c++ compiler"`, `"make or ninja"`: the ones not on `PATH`.
    pub missing_build_tools: Vec<&'static str>,
    /// Unix, and no build tool is missing.
    pub buildable: bool,
    /// What Otake's own build computes on: `Metal` or `CUDA` (a GPU), or `CPU`.
    pub acceleration: Option<String>,
}

/// Look for a usable `whisper-cli` and the models installed next to it.
pub async fn probe() -> WhisperProbe {
    let found = find_binary();
    let source = found.as_ref().map(|(_, source)| *source);
    let version = (source == Some("otake")).then(|| PINNED_VERSION.to_owned());
    let acceleration = match (source, build_dir()) {
        (Some("otake"), Ok(dir)) => Some(
            tokio::fs::read_to_string(dir.join(ACCELERATION_FILE))
                .await
                .map(|kept| kept.trim().to_owned())
                // A build from before this was written down: whisper.cpp
                // computes on Metal on Apple silicon without being asked.
                .unwrap_or_else(|_| match gpu_for_build() {
                    Some((name, None)) => name.to_owned(),
                    _ => "CPU".to_owned(),
                }),
        ),
        _ => None,
    };
    let missing_build_tools = missing_build_tools();
    let buildable = cfg!(unix) && missing_build_tools.is_empty();

    let dir = models_dir().ok();
    let models = MODELS
        .iter()
        .filter(|model| {
            dir.as_ref()
                .is_some_and(|dir| model_path(dir, model.name).is_file())
        })
        .map(|model| model.name.to_owned())
        .collect();
    let vad = dir.is_some_and(|dir| dir.join(VAD_FILE).is_file());

    WhisperProbe {
        binary: found.map(|(path, _)| path.to_string_lossy().into_owned()),
        source,
        version,
        models,
        vad,
        missing_build_tools,
        buildable,
        acceleration,
    }
}

/// Download the pinned source, build `whisper-cli` and install it under
/// Otake's data directory. The build happens in a temporary directory inside
/// the data directory and is renamed into place only when it succeeded, so a
/// failed build leaves any earlier install untouched.
pub async fn install_binary(step: &(dyn Fn(&str) + Send + Sync)) -> Result<()> {
    if !cfg!(unix) {
        return Err(Error::unavailable(
            "whisper.cpp is built from source, which Otake does on Linux and macOS only; \
             put a whisper-cli built from whisper.cpp on PATH instead",
        ));
    }
    let missing = missing_build_tools();
    if !missing.is_empty() {
        return Err(Error::unavailable(format!(
            "cannot build whisper.cpp, missing: {}. On Ubuntu: `sudo apt install cmake g++ make`; \
             on macOS: `brew install cmake` and the Xcode command line tools",
            missing.join(", ")
        )));
    }

    let root = root()?;
    tokio::fs::create_dir_all(&root).await?;
    let work = tempfile::Builder::new()
        .prefix("build-")
        .tempdir_in(&root)?;

    let http = http_client()?;
    let archive = work.path().join("whisper.cpp.tar.gz");
    download(
        &http,
        &source_url(),
        &archive,
        &format!("whisper.cpp {PINNED_VERSION}"),
        step,
    )
    .await?;

    let src = work.path().join("src");
    tokio::fs::create_dir_all(&src).await?;
    unpack(&archive, &src).await?;

    let log = work.path().join("build.log");
    let acceleration = match gpu_for_build() {
        Some((name, flag)) => {
            step(&format!(
                "Building for the GPU ({name}) (this takes a few minutes)"
            ));
            match build(&src, &log, flag).await {
                Ok(()) => name,
                // A GPU whose toolkit the build does not accept still gets speech to text.
                Err(e) if flag.is_some() => {
                    tracing::warn!("the {name} build of whisper.cpp failed: {e}");
                    step("The GPU build failed; building for the CPU (this takes a few minutes)");
                    build(&src, &log, None).await?;
                    "CPU"
                }
                Err(e) => return Err(e),
            }
        }
        None => {
            step("Building (this takes a few minutes)");
            build(&src, &log, None).await?;
            "CPU"
        }
    };

    let built = src.join("build").join("bin").join(BINARY);
    if !built.is_file() {
        return Err(Error::unavailable(
            "the build finished without producing whisper-cli",
        ));
    }

    let target = root.join(format!("v{PINNED_VERSION}"));
    let staging = root.join(format!("v{PINNED_VERSION}.partial"));
    if staging.exists() {
        tokio::fs::remove_dir_all(&staging).await?;
    }
    tokio::fs::create_dir_all(&staging).await?;
    tokio::fs::rename(&built, staging.join(BINARY)).await?;
    tokio::fs::write(staging.join(ACCELERATION_FILE), acceleration).await?;
    if target.exists() {
        tokio::fs::remove_dir_all(&target).await?;
    }
    tokio::fs::rename(&staging, &target).await?;
    Ok(())
}

/// The GPU whisper.cpp can be built for on this machine: its name, and the
/// cmake switch when it is not on by default. Apple silicon computes on Metal
/// without being asked; an NVIDIA card needs the CUDA toolkit to build for.
fn gpu_for_build() -> Option<(&'static str, Option<&'static str>)> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return Some(("Metal", None));
    }
    (on_path("nvidia-smi").is_some() && on_path("nvcc").is_some())
        .then_some(("CUDA", Some("-DGGML_CUDA=ON")))
}

/// Configure and compile `whisper-cli` in `src/build`, from nothing.
async fn build(src: &Path, log: &Path, gpu_flag: Option<&str>) -> Result<()> {
    let out = src.join("build");
    if out.exists() {
        tokio::fs::remove_dir_all(&out).await?;
    }
    let jobs = cores().min(MAX_BUILD_JOBS).to_string();
    // The verified build uses Makefiles; with only ninja installed, ask cmake for it.
    let mut configure = vec![
        "-B",
        "build",
        "-DCMAKE_BUILD_TYPE=Release",
        "-DBUILD_SHARED_LIBS=OFF",
        "-DWHISPER_BUILD_TESTS=OFF",
        "-DWHISPER_BUILD_EXAMPLES=ON",
    ];
    configure.extend(gpu_flag);
    if on_path("make").is_none() {
        configure.extend(["-G", "Ninja"]);
    }
    run_logged("cmake", &configure, src, log).await?;
    let compile = [
        "--build",
        "build",
        "-j",
        jobs.as_str(),
        "--target",
        "whisper-cli",
    ];
    run_logged("cmake", &compile, src, log).await
}

/// Download one model, and the VAD model when it is missing. Downloads resume
/// from a `.partial` file left by an earlier attempt.
pub async fn install_model(name: &str, step: &(dyn Fn(&str) + Send + Sync)) -> Result<()> {
    let model = model_info(name)?;
    let dir = models_dir()?;
    tokio::fs::create_dir_all(&dir).await?;
    let http = http_client()?;

    let file = model_path(&dir, model.name);
    if file.is_file() {
        step(&format!("{} is already installed", model.name));
    } else {
        let url = format!("{MODELS_URL}/ggml-{}.bin", model.name);
        download(&http, &url, &file, model.name, step).await?;
    }

    let vad = dir.join(VAD_FILE);
    if !vad.is_file() {
        download(&http, VAD_URL, &vad, "VAD model", step).await?;
        let size = tokio::fs::metadata(&vad).await?.len();
        if size != VAD_BYTES {
            tokio::fs::remove_file(&vad).await?;
            return Err(Error::unavailable(format!(
                "the VAD model is {size} bytes, expected {VAD_BYTES}; run the install again"
            )));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    /// How sure whisper is of the words, 0 to 1: the mean probability of
    /// their tokens. `None` for a transcript made before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub language: String,
    pub segments: Vec<Segment>,
}

/// What was left out of a transcript as noise.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Noise {
    pub passages: usize,
    pub ms: u64,
}

impl Transcript {
    /// The transcript without the segments whisper was not sure of, and what
    /// that left out. Runs of such segments count as one passage.
    pub fn without_noise(&self) -> (Transcript, Noise) {
        let mut noise = Noise::default();
        let mut in_noise = false;
        let mut segments = Vec::with_capacity(self.segments.len());
        for segment in &self.segments {
            if segment
                .confidence
                .is_some_and(|confidence| confidence < NOISE_CONFIDENCE)
            {
                noise.ms += segment.end_ms.saturating_sub(segment.start_ms);
                if !in_noise {
                    noise.passages += 1;
                }
                in_noise = true;
            } else {
                in_noise = false;
                segments.push(segment.clone());
            }
        }
        let transcript = Transcript {
            language: self.language.clone(),
            segments,
        };
        (transcript, noise)
    }

    /// Readable text for search and for a reader: paragraphs of about a minute
    /// of speech, each starting with `[hh:mm:ss]`. Segments are joined with
    /// single spaces, and a segment repeating the one before it is dropped,
    /// because whisper often loops on the same phrase through silence.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        // Starts at the threshold so that the first segment opens a paragraph.
        let mut speech_in_paragraph = PARAGRAPH_MS;
        let mut previous: Option<&str> = None;
        for segment in &self.segments {
            let text = segment.text.trim();
            if text.is_empty() || previous == Some(text) {
                continue;
            }
            previous = Some(text);
            if speech_in_paragraph >= PARAGRAPH_MS {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push('[');
                out.push_str(&clock(segment.start_ms));
                out.push_str("] ");
                speech_in_paragraph = 0;
            } else {
                out.push(' ');
            }
            out.push_str(text);
            speech_in_paragraph += segment.end_ms.saturating_sub(segment.start_ms);
        }
        out
    }
}

/// Transcribe any audio or video file ffmpeg can read. `language` is an
/// ISO 639-1 code, or `""` to detect it. `vad` runs Silero voice activity
/// detection first, so only speech reaches the model: faster on recordings
/// with pauses, and silence is where whisper invents words. `terms` are
/// spellings whisper should know (names, products, abbreviations), as one
/// line of text; Otake's own build reads them before every stretch it
/// listens to. `progress` receives 0 to 100.
pub async fn transcribe(
    input: &Path,
    model: &str,
    language: &str,
    vad: bool,
    terms: &str,
    progress: &(dyn Fn(u8) + Send + Sync),
) -> Result<Transcript> {
    let model = model_info(model)?;
    let (binary, source) = find_binary().ok_or_else(|| {
        Error::unavailable(
            "whisper is not installed: install it from Requirements or run `otake whisper install`",
        )
    })?;
    let dir = models_dir()?;
    let model_file = model_path(&dir, model.name);
    if !model_file.is_file() {
        return Err(Error::unavailable(format!(
            "the model `{}` is not installed: install it from Requirements or run `otake whisper install --model {}`",
            model.name, model.name
        )));
    }
    let vad_file = dir.join(VAD_FILE);
    if vad && !vad_file.is_file() {
        return Err(Error::unavailable(
            "the voice activity model is not installed: install a whisper model from Requirements, which fetches it too",
        ));
    }
    if on_path("ffmpeg").is_none() {
        return Err(Error::unavailable(
            "local transcription needs ffmpeg on the server's PATH; install it with your package manager, e.g. `sudo apt install ffmpeg`",
        ));
    }
    if !input.is_file() {
        return Err(Error::not_found(format!(
            "{} is not a file",
            input.display()
        )));
    }

    progress(0);
    let scratch = tempfile::Builder::new()
        .prefix("otake-whisper-")
        .tempdir()?;
    let wav = scratch.path().join("audio.wav");
    to_wav(input, &wav).await?;
    let audio_seconds = wav_seconds(&wav).await?;

    let language = language.trim();
    let language = if language.is_empty() {
        "auto"
    } else {
        language
    };
    let output_prefix = scratch.path().join("transcript");
    let output_json = scratch.path().join("transcript.json");
    let mut command = Command::new(&binary);
    command
        .arg("-m")
        .arg(&model_file)
        .arg("-f")
        .arg(&wav)
        .arg("-l")
        .arg(language)
        .arg("-t")
        .arg(threads().to_string())
        .arg("-ojf")
        .arg("-of")
        .arg(&output_prefix)
        .arg("-pp");
    if vad {
        command.arg("--vad").arg("-vm").arg(&vad_file);
    }
    // A whisper-cli found on PATH may be too old to know the second switch.
    if !terms.trim().is_empty() && source == "otake" {
        command
            .arg("--prompt")
            .arg(terms.trim())
            .arg("--carry-initial-prompt");
    }
    run_whisper(command, deadline(audio_seconds), progress).await?;

    let json = tokio::fs::read(&output_json)
        .await
        .map_err(|_| Error::internal("whisper-cli finished without writing a transcript"))?;
    let transcript = parse_output(&json)?;
    progress(100);
    Ok(transcript)
}

/// Where whisper-cli is found: Otake's own build, else one on `PATH`.
fn find_binary() -> Option<(PathBuf, &'static str)> {
    if let Some(path) = build_dir()
        .ok()
        .map(|dir| dir.join(BINARY))
        .filter(|p| p.is_file())
    {
        return Some((path, "otake"));
    }
    on_path(BINARY).map(|path| (path, "path"))
}

fn missing_build_tools() -> Vec<&'static str> {
    let mut missing = Vec::new();
    if on_path("cmake").is_none() {
        missing.push("cmake");
    }
    if !["c++", "g++", "clang++"]
        .iter()
        .any(|compiler| on_path(compiler).is_some())
    {
        missing.push("c++ compiler");
    }
    if on_path("make").is_none() && on_path("ninja").is_none() {
        missing.push("make or ninja");
    }
    missing
}

pub(crate) fn on_path(tool: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(tool))
        .find(|candidate| candidate.is_file())
}

fn root() -> Result<PathBuf> {
    dirs::data_dir()
        .map(|dir| dir.join("otake").join("whisper"))
        .ok_or_else(|| Error::internal("no data directory for this user"))
}

fn build_dir() -> Result<PathBuf> {
    Ok(root()?.join(format!("v{PINNED_VERSION}")))
}

fn models_dir() -> Result<PathBuf> {
    Ok(root()?.join("models"))
}

fn model_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("ggml-{name}.bin"))
}

fn model_info(name: &str) -> Result<&'static ModelInfo> {
    MODELS
        .iter()
        .find(|model| model.name == name)
        .ok_or_else(|| {
            let names: Vec<&str> = MODELS.iter().map(|model| model.name).collect();
            Error::invalid(format!(
                "unknown whisper model `{name}`; use one of: {}",
                names.join(", ")
            ))
        })
}

fn source_url() -> String {
    format!("https://github.com/ggml-org/whisper.cpp/archive/refs/tags/v{PINNED_VERSION}.tar.gz")
}

pub(crate) fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// Threads for a transcription on a machine with `cores` logical cores:
/// all of a small machine, half of a larger one, between 4 and 8. Half,
/// because logical cores are often hyperthreads or a share of a busy host,
/// and whisper's worker threads spin while they wait: measured on a 10-core
/// virtual machine, 6 threads were 1.3 times faster than 4, and 8 to 10
/// threads two to three times slower.
fn threads_for(cores: usize) -> usize {
    if cores <= 4 {
        cores.max(1)
    } else {
        (cores / 2).clamp(4, 8)
    }
}

pub(crate) fn threads() -> usize {
    std::env::var(THREADS_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|threads| (1..=64).contains(threads))
        .unwrap_or_else(|| threads_for(cores()))
}

fn deadline(audio_seconds: u64) -> Duration {
    BASE_DEADLINE + Duration::from_secs(audio_seconds.saturating_mul(SLOWEST_REALTIME_FACTOR))
}

/// No overall request timeout: the models are over a gigabyte.
pub(crate) fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| Error::internal(e.to_string()))
}

fn partial_path(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_owned();
    name.push(".partial");
    PathBuf::from(name)
}

/// Download `url` to `dest`, resuming a `.partial` file when the server
/// honours a range request, and rename it into place once complete.
pub(crate) async fn download(
    http: &reqwest::Client,
    url: &str,
    dest: &Path,
    label: &str,
    step: &(dyn Fn(&str) + Send + Sync),
) -> Result<()> {
    step(&format!("Downloading {label}"));
    let partial = partial_path(dest);
    let mut offset = tokio::fs::metadata(&partial)
        .await
        .map(|meta| meta.len())
        .unwrap_or(0);
    let mut response = send_from(http, url, offset, label).await?;
    if offset > 0 && response.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        // The partial file is at least as long as the file on the server, so
        // it cannot be a prefix of it. Start over.
        tokio::fs::remove_file(&partial).await?;
        offset = 0;
        response = send_from(http, url, 0, label).await?;
    }
    let mut response = response
        .error_for_status()
        .map_err(|e| download_failed(label, e))?;
    let resumed = offset > 0 && response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
    if !resumed {
        offset = 0;
    }
    let total = response.content_length().map(|len| len + offset);

    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(&partial)
        .await?;
    let mut done = offset;
    let mut last_report: Option<Instant> = None;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| download_failed(label, e))?
    {
        file.write_all(&chunk).await?;
        done += chunk.len() as u64;
        if last_report.is_none_or(|at| at.elapsed() >= REPORT_EVERY) {
            last_report = Some(Instant::now());
            step(&progress_line(label, done, total));
        }
    }
    file.flush().await?;
    file.sync_all().await?;

    if let Some(total) = total.filter(|total| done != *total) {
        return Err(Error::unavailable(format!(
            "the download of {label} stopped at {done} of {total} bytes; run the install again to resume"
        )));
    }
    tokio::fs::rename(&partial, dest).await?;
    Ok(())
}

async fn send_from(
    http: &reqwest::Client,
    url: &str,
    offset: u64,
    label: &str,
) -> Result<reqwest::Response> {
    let mut request = http.get(url);
    if offset > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={offset}-"));
    }
    request.send().await.map_err(|e| download_failed(label, e))
}

fn download_failed(label: &str, error: reqwest::Error) -> Error {
    Error::unavailable(format!("download of {label} failed: {error}"))
}

fn progress_line(label: &str, done: u64, total: Option<u64>) -> String {
    match total {
        Some(total) => format!(
            "Downloading {label}: {} of {} MB",
            megabytes(done),
            megabytes(total)
        ),
        None => format!("Downloading {label}: {} MB", megabytes(done)),
    }
}

/// One decimal below 10 MB, so that the VAD model does not read as "0 MB".
fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb < 10.0 {
        format!("{mb:.1}")
    } else {
        format!("{mb:.0}")
    }
}

/// The last non-empty line of a tool's output, for error messages.
pub(crate) fn last_line(text: &str) -> &str {
    text.lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("no output")
        .trim()
}

async fn unpack(archive: &Path, dest: &Path) -> Result<()> {
    let output = Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("--strip-components=1")
        .arg("-C")
        .arg(dest)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| Error::unavailable(format!("could not run tar to unpack whisper.cpp: {e}")))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(Error::unavailable(format!(
        "could not unpack whisper.cpp: {}",
        last_line(&stderr)
    )))
}

/// Run one build step with stdout and stderr appended to `log`, so that the
/// output stays on disk rather than in memory.
async fn run_logged(program: &str, args: &[&str], dir: &Path, log: &Path) -> Result<()> {
    let open = || {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
    };
    let status = Command::new(program)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(open()?))
        .stderr(Stdio::from(open()?))
        .kill_on_drop(true)
        .status()
        .await
        .map_err(|e| Error::unavailable(format!("could not run {program}: {e}")))?;
    if status.success() {
        return Ok(());
    }
    let tail = log_tail(log).await;
    Err(Error::unavailable(format!(
        "{program} failed ({status}). The last lines of its output:\n{tail}"
    )))
}

async fn log_tail(path: &Path) -> String {
    let bytes = tokio::fs::read(path).await.unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.lines().rev().take(LOG_TAIL_LINES).collect();
    lines.reverse();
    lines.join("\n")
}

/// Length of a WAV file as [`to_wav`] writes it.
pub(crate) async fn wav_seconds(wav: &Path) -> Result<u64> {
    let bytes = tokio::fs::metadata(wav).await?.len();
    Ok(bytes.saturating_sub(WAV_HEADER_BYTES) / WAV_BYTES_PER_SECOND)
}

/// Convert any media file to the 16 kHz mono WAV whisper reads reliably,
/// keeping the band of speech only (see [`SPEECH_BAND`]).
pub(crate) async fn to_wav(input: &Path, wav: &Path) -> Result<()> {
    let output = Command::new("ffmpeg")
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(input)
        .args(["-vn", "-af", SPEECH_BAND])
        .args(["-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le"])
        .arg(wav)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| Error::unavailable(format!("could not run ffmpeg: {e}")))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(Error::invalid(format!(
        "ffmpeg could not read {}: {}",
        input.display(),
        last_line(&stderr)
    )))
}

/// Run whisper-cli, following its progress lines on stderr. Output is read
/// line by line and only its last lines are kept, so a recording of any
/// length uses bounded memory. The child is killed when the future is dropped.
async fn run_whisper(
    mut command: Command,
    deadline: Duration,
    progress: &(dyn Fn(u8) + Send + Sync),
) -> Result<()> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| Error::unavailable(format!("could not start whisper-cli: {e}")))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| Error::internal("whisper-cli has no stderr pipe"))?;

    let follow = async {
        let mut reader = BufReader::new(stderr);
        let mut raw = Vec::new();
        let mut tail: VecDeque<String> = VecDeque::with_capacity(LOG_TAIL_LINES);
        let mut last_percent = None;
        loop {
            raw.clear();
            if reader.read_until(b'\n', &mut raw).await? == 0 {
                break;
            }
            let line = String::from_utf8_lossy(&raw);
            let line = line.trim_end();
            if let Some(percent) = parse_progress(line) {
                if last_percent != Some(percent) {
                    last_percent = Some(percent);
                    progress(percent);
                }
            }
            if !line.trim().is_empty() {
                if tail.len() == LOG_TAIL_LINES {
                    tail.pop_front();
                }
                tail.push_back(line.to_owned());
            }
        }
        let status: ExitStatus = child.wait().await?;
        Ok::<_, Error>((status, tail))
    };

    let (status, tail) = match tokio::time::timeout(deadline, follow).await {
        Ok(outcome) => outcome?,
        Err(_) => {
            return Err(Error::unavailable(format!(
                "whisper-cli did not finish within {} minutes",
                deadline.as_secs() / 60
            )))
        }
    };
    if !status.success() {
        let last: Vec<&str> = tail.iter().rev().take(5).map(String::as_str).collect();
        let detail = last.into_iter().rev().collect::<Vec<_>>().join("\n");
        return Err(Error::internal(format!(
            "whisper-cli failed ({status}):\n{detail}"
        )));
    }
    Ok(())
}

/// The percentage on a whisper.cpp progress line, `progress =  42%`.
fn parse_progress(line: &str) -> Option<u8> {
    let rest = line.split_once("progress =")?.1.trim_start();
    let percent = rest.split_once('%')?.0.trim();
    let value = percent.parse::<u32>().ok()?.min(100);
    u8::try_from(value).ok()
}

#[derive(Deserialize)]
struct RawOutput {
    #[serde(default)]
    result: RawResult,
    #[serde(default)]
    transcription: Vec<RawSegment>,
}

#[derive(Deserialize, Default)]
struct RawResult {
    #[serde(default)]
    language: String,
}

#[derive(Deserialize)]
struct RawSegment {
    offsets: RawOffsets,
    text: String,
    #[serde(default)]
    tokens: Vec<RawToken>,
}

#[derive(Deserialize)]
struct RawToken {
    #[serde(default)]
    text: String,
    #[serde(default)]
    p: f32,
}

/// The mean probability of a segment's words. Tokens like `[_BEG_]` and
/// `[_TT_150]` mark time, not speech.
fn confidence(tokens: &[RawToken]) -> Option<f32> {
    let (sum, count) = tokens
        .iter()
        .filter(|token| !token.text.starts_with("[_"))
        .fold((0.0_f32, 0_u32), |(sum, count), token| {
            (sum + token.p, count + 1)
        });
    (count > 0).then_some(sum / count as f32)
}

#[derive(Deserialize)]
struct RawOffsets {
    from: u64,
    to: u64,
}

/// Read the JSON that `whisper-cli -ojf` writes. Offsets are milliseconds.
/// Segments with no text are dropped.
fn parse_output(json: &[u8]) -> Result<Transcript> {
    let raw: RawOutput = serde_json::from_slice(json)
        .map_err(|e| Error::internal(format!("whisper-cli wrote an unreadable transcript: {e}")))?;
    let segments = raw
        .transcription
        .into_iter()
        .filter_map(|segment| {
            let text = segment.text.trim();
            (!text.is_empty()).then(|| Segment {
                start_ms: segment.offsets.from,
                end_ms: segment.offsets.to,
                text: text.to_owned(),
                confidence: confidence(&segment.tokens),
            })
        })
        .collect();
    Ok(Transcript {
        language: raw.result.language,
        segments,
    })
}

/// `hh:mm:ss` for a time in milliseconds; hours are not capped at 23.
pub fn clock(ms: u64) -> String {
    let seconds = ms / 1000;
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        (seconds / 60) % 60,
        seconds % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transcription_takes_all_of_a_small_machine_and_half_of_a_large_one() {
        let chosen: Vec<usize> = [1, 2, 4, 6, 8, 10, 12, 16, 64]
            .into_iter()
            .map(threads_for)
            .collect();
        assert_eq!(chosen, [1, 2, 4, 4, 4, 5, 6, 8, 8]);
    }

    fn segment(start_ms: u64, end_ms: u64, text: &str) -> Segment {
        Segment {
            start_ms,
            end_ms,
            text: text.to_owned(),
            confidence: None,
        }
    }

    #[test]
    fn parses_whisper_json_and_drops_blank_segments() {
        let json = r#"{"result":{"language":"id"},"transcription":[
            {"timestamps":{"from":"00:00:00,000","to":"00:00:05,000"},"offsets":{"from":0,"to":5000},"text":" Selamat pagi."},
            {"timestamps":{"from":"00:00:05,000","to":"00:00:07,000"},"offsets":{"from":5000,"to":7000},"text":"   "}
        ]}"#;
        let transcript = parse_output(json.as_bytes()).unwrap();
        assert_eq!(
            transcript,
            Transcript {
                language: "id".into(),
                segments: vec![segment(0, 5000, "Selamat pagi.")],
            }
        );
    }

    #[test]
    fn empty_transcript_has_no_text() {
        let json = br#"{"result":{"language":"en"},"transcription":[]}"#;
        let transcript = parse_output(json).unwrap();
        assert!(transcript.segments.is_empty());
        assert_eq!(transcript.to_text(), "");
    }

    #[test]
    fn unreadable_output_is_an_error() {
        assert!(parse_output(b"not json").is_err());
    }

    #[test]
    fn paragraphs_of_about_a_minute_start_with_their_time() {
        let transcript = Transcript {
            language: "en".into(),
            segments: vec![
                segment(0, 20_000, "A"),
                segment(20_000, 40_000, "B"),
                segment(40_000, 60_000, "C"),
                segment(60_000, 80_000, "D"),
            ],
        };
        assert_eq!(transcript.to_text(), "[00:00:00] A B C\n\n[00:01:00] D");
    }

    #[test]
    fn repeated_consecutive_segments_collapse_to_one() {
        let transcript = Transcript {
            language: "en".into(),
            segments: vec![
                segment(0, 1000, "Thanks."),
                segment(1000, 2000, "Thanks."),
                segment(2000, 3000, "Thanks."),
                segment(3000, 4000, "Next question"),
                segment(4000, 5000, "Thanks."),
            ],
        };
        assert_eq!(
            transcript.to_text(),
            "[00:00:00] Thanks. Next question Thanks."
        );
    }

    #[test]
    fn hours_are_part_of_the_paragraph_time() {
        let transcript = Transcript {
            language: "en".into(),
            segments: vec![segment(3_723_000, 3_725_000, "Late")],
        };
        assert_eq!(transcript.to_text(), "[01:02:03] Late");
    }

    #[test]
    fn reads_percent_from_progress_line() {
        assert_eq!(
            parse_progress("whisper_print_progress_callback: progress =  42%"),
            Some(42)
        );
        assert_eq!(parse_progress("progress = 100%"), Some(100));
        assert_eq!(parse_progress("progress = abc%"), None);
        assert_eq!(parse_progress("loading model"), None);
    }

    #[test]
    fn segments_whisper_is_unsure_of_are_left_out_as_noise() {
        // How sure whisper is comes from the words, not from the time marks.
        let json = r#"{"result":{"language":"id"},"transcription":[
            {"offsets":{"from":0,"to":4000},"text":" Selamat pagi.","tokens":[
                {"text":"[_BEG_]","p":0.1},{"text":" Selamat","p":0.9},{"text":" pagi","p":1.0},{"text":"[_TT_200]","p":0.2}]},
            {"offsets":{"from":4000,"to":6000},"text":" Panak Yesus.","tokens":[{"text":" Panak","p":0.3},{"text":" Yesus","p":0.4}]},
            {"offsets":{"from":6000,"to":9000},"text":" Menolong-nolong.","tokens":[{"text":" Menolong","p":0.5}]},
            {"offsets":{"from":9000,"to":12000},"text":" Kita mulai.","tokens":[{"text":" Kita","p":0.8},{"text":" mulai","p":0.9}]},
            {"offsets":{"from":12000,"to":13000},"text":" Hm.","tokens":[{"text":" Hm","p":0.2}]}
        ]}"#;
        let heard = parse_output(json.as_bytes()).unwrap();
        assert_eq!(heard.segments[0].confidence, Some(0.95));
        let (clean, noise) = heard.without_noise();
        let kept: Vec<&str> = clean.segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(kept, ["Selamat pagi.", "Kita mulai."]);
        // Two unsure segments in a row are one passage.
        assert_eq!(
            noise,
            Noise {
                passages: 2,
                ms: 6000
            }
        );

        // A transcript kept before confidence was is taken as it is.
        let old = Transcript {
            language: "id".into(),
            segments: vec![segment(0, 1000, "Pagi.")],
        };
        assert_eq!(old.without_noise(), (old.clone(), Noise::default()));
    }
}
