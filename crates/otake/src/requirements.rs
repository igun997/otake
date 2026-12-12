//! What this instance needs installed, and the installs Otake runs itself.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use otake_core::{diarize, soffice, whisper, Error};
use serde_json::{json, Value};

use crate::http::ApiError;
use crate::state::{AppEvent, AppState};

const FFMPEG_HINT: &str =
    "Install ffmpeg with your package manager: `sudo apt install ffmpeg`, `brew install ffmpeg` or `winget install ffmpeg`";

#[derive(Debug, Clone, Default)]
struct Job {
    running: bool,
    progress: String,
    error: Option<String>,
}

/// The installs started from the API, by requirement id.
#[derive(Default)]
pub struct Installs {
    jobs: Mutex<HashMap<String, Job>>,
}

impl Installs {
    fn get(&self, id: &str) -> Job {
        self.jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .cloned()
            .unwrap_or_default()
    }

    fn update(&self, id: &str, change: impl FnOnce(&mut Job)) {
        let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        change(jobs.entry(id.to_owned()).or_default());
    }

    /// Mark `id` as running unless it already is.
    fn claim(&self, id: &str) -> bool {
        let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        let job = jobs.entry(id.to_owned()).or_default();
        if job.running {
            return false;
        }
        *job = Job {
            running: true,
            progress: "Starting".into(),
            error: None,
        };
        true
    }
}

/// The whisper model the instance uses unless a workspace chooses another.
pub fn default_model(state: &AppState) -> String {
    let chosen = state.instance().file().whisper_model.clone();
    if chosen.is_empty() {
        whisper::DEFAULT_MODEL.to_owned()
    } else {
        chosen
    }
}

struct Row {
    id: &'static str,
    title: &'static str,
    purpose: &'static str,
    /// `ok`, `missing` or `outdated`, before an install's state is laid over it.
    status: &'static str,
    detail: String,
    installable: bool,
    hint: String,
    models: Option<Value>,
}

impl Row {
    fn json(self, job: &Job) -> Value {
        let (status, detail) = if job.running {
            ("installing", self.detail)
        } else if let (Some(error), true) = (&job.error, self.status != "ok") {
            ("failed", error.clone())
        } else {
            (self.status, self.detail)
        };
        let mut value = json!({
            "id": self.id,
            "title": self.title,
            "purpose": self.purpose,
            "status": status,
            "detail": detail,
            "installable": self.installable,
            "hint": self.hint,
            "progress": job.running.then(|| job.progress.clone()),
        });
        if let (Some(models), Some(object)) = (self.models, value.as_object_mut()) {
            object.insert("models".into(), models);
        }
        value
    }
}

pub async fn list(state: &AppState) -> Vec<Value> {
    let uteke = otake_uteke::install::probe("").await;
    let ffmpeg = otake_core::media::ffmpeg_available();
    let speech = whisper::probe().await;
    let speakers = diarize::probe().await;
    let office = soffice::probe().await;
    let browser_config = state.instance().file().browser.clone();
    let browser = crate::browser::engine::probe(&browser_config).await;
    let selected = default_model(state);

    let models: Vec<Value> = whisper::MODELS
        .iter()
        .map(|model| {
            json!({
                "name": model.name,
                "size_mb": model.size_mb,
                "note": model.note,
                "installed": speech.models.iter().any(|name| name == model.name),
                "selected": model.name == selected,
            })
        })
        .collect();
    let selected_installed = speech.models.contains(&selected);

    let rows = vec![
        Row {
            id: "uteke",
            title: "uteke",
            purpose: "The knowledge engine: without it search finds words only, not meaning, and similar notes are off.",
            status: if uteke.ok {
                "ok"
            } else if uteke.found {
                "outdated"
            } else {
                "missing"
            },
            detail: match (&uteke.path, &uteke.version) {
                (Some(path), version) => format!(
                    "{} at {path}{}",
                    version.as_deref().unwrap_or("unknown version"),
                    if uteke.ok {
                        String::new()
                    } else {
                        format!(" (needs {} or newer)", uteke.min_version)
                    }
                ),
                (None, _) => "Not found".to_owned(),
            },
            installable: uteke.installable,
            hint: format!(
                "`otake uteke install` downloads uteke {}, or put uteke-serve {} or newer on the PATH",
                uteke.pinned_version, uteke.min_version
            ),
            models: None,
        },
        Row {
            id: "ffmpeg",
            title: "ffmpeg",
            purpose: "Reads audio and video: without it recordings cannot be transcribed and videos give no key frames.",
            status: if ffmpeg { "ok" } else { "missing" },
            detail: if ffmpeg {
                "ffmpeg and ffprobe are on the PATH".to_owned()
            } else {
                "Not found on the PATH".to_owned()
            },
            installable: false,
            hint: FFMPEG_HINT.to_owned(),
            models: None,
        },
        Row {
            id: "whisper",
            title: "whisper.cpp",
            purpose: "Speech to text on this machine: without it recordings need a remote transcription service.",
            status: if speech.binary.is_some() {
                "ok"
            } else {
                "missing"
            },
            detail: match (&speech.binary, &speech.version) {
                (Some(path), Some(version)) => format!(
                    "{version} at {path}{}",
                    match speech.acceleration.as_deref() {
                        Some("CPU") => ", computes on the CPU".to_owned(),
                        Some(gpu) => format!(", computes on the GPU ({gpu})"),
                        None => String::new(),
                    }
                ),
                (Some(path), None) => format!("Found at {path}"),
                (None, _) if speech.missing_build_tools.is_empty() => {
                    "Not installed. Installing builds it from source, which takes a few minutes".to_owned()
                }
                (None, _) => format!(
                    "Not installed, and building it needs {}",
                    speech.missing_build_tools.join(", ")
                ),
            },
            installable: speech.buildable,
            hint: format!(
                "`otake whisper install` builds whisper.cpp {}; it needs cmake and a C++ compiler (`sudo apt install cmake g++ make`)",
                whisper::PINNED_VERSION
            ),
            models: None,
        },
        Row {
            id: "whisper_model",
            title: "Whisper model",
            purpose: "What local speech to text listens with: larger models hear better and take longer.",
            status: if selected_installed { "ok" } else { "missing" },
            detail: if selected_installed {
                format!(
                    "{selected}{}",
                    if speech.vad {
                        ", with Silero VAD to skip silence"
                    } else {
                        ""
                    }
                )
            } else {
                format!("The model {selected} is not downloaded")
            },
            installable: true,
            hint: format!("`otake whisper install --model {selected}` downloads it"),
            models: Some(Value::Array(models)),
        },
        Row {
            id: "diarization",
            title: "Speaker recognition",
            purpose: "Tells the voices of a recording apart, so a transcript and its minutes say who said what.",
            status: if speakers.ready { "ok" } else { "missing" },
            detail: speakers.detail,
            installable: speakers.installable,
            hint: "`otake speakers install` downloads sherpa-onnx and its two models".to_owned(),
            models: None,
        },
        Row {
            id: "libreoffice",
            title: "LibreOffice",
            purpose: "Draws Word and PowerPoint files as their pages: without it they are shown as their text only.",
            status: match (&office.starts, &office.installing) {
                (Some(Ok(_)), _) => "ok",
                (_, Some(_)) => "installing",
                _ => "missing",
            },
            detail: match (&office.binary, &office.starts, &office.installing) {
                (Some(path), Some(Ok(version)), _) => format!(
                    "{version} at {path}{}",
                    if office.own {
                        ", installed by Otake"
                    } else {
                        ""
                    }
                ),
                (_, _, Some(step)) => step.clone(),
                (Some(path), Some(Err(reason)), _) => {
                    format!("Found at {path}, but it does not start: {reason}")
                }
                _ if office.installable => {
                    "Not installed. Otake installs its own copy when a Word or PowerPoint file is first opened, or now: about 300 MB to download, 700 MB on disk".to_owned()
                }
                _ => "Not installed".to_owned(),
            },
            installable: office.installable && office.binary.is_none(),
            hint: format!(
                "`otake office install` downloads LibreOffice {} into Otake's data folder. Or install LibreOffice yourself: `brew install --cask libreoffice`, `sudo apt install libreoffice-writer libreoffice-impress`",
                soffice::PINNED_VERSION
            ),
            models: None,
        },
        Row {
            id: "browser",
            title: "Browser for the agent",
            purpose: "Lets the agent open web pages, sign in with the secrets of the vault and do what a request asks there. Each workspace switches it on in its settings.",
            status: if browser.path.is_some() { "ok" } else { "missing" },
            detail: match (&browser.path, &browser.version, browser.engine) {
                (Some(path), version, engine) => format!(
                    "{} {} at {path}{}",
                    if engine == "chrome" { "Chrome" } else { "Obscura" },
                    version.as_deref().unwrap_or("of an unknown version"),
                    if browser.own { ", installed by Otake" } else { "" }
                ),
                (None, _, "chrome") => "No Chrome or Chromium was found".to_owned(),
                (None, _, _) => "Not installed. Otake downloads Obscura, a browser that needs no Chrome: about 70 MB".to_owned(),
            },
            installable: browser.installable && browser.path.is_none(),
            hint: format!(
                "Otake downloads Obscura {} into its data folder. To use an installed Chrome or Chromium instead, set `engine = \"chrome\"` under `[browser]` in instance.toml",
                crate::browser::engine::PINNED_VERSION
            ),
            models: None,
        },
    ];
    rows.into_iter()
        .map(|row| {
            let job = state.installs.get(row.id);
            row.json(&job)
        })
        .collect()
}

/// Make `model` the instance's whisper model: new workspaces start with it,
/// and open ones that point at a model that is not installed switch to it.
async fn select_model(state: &AppState, model: &str) -> Result<(), Error> {
    {
        let mut instance = state.instance();
        let file = instance.file_mut();
        file.whisper_model = model.to_owned();
        let stt = file
            .defaults
            .entry("stt")
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if let Some(stt) = stt.as_table_mut() {
            let local = stt
                .entry("local")
                .or_insert_with(|| toml::Value::Table(toml::Table::new()));
            if let Some(local) = local.as_table_mut() {
                local.insert("model".into(), toml::Value::String(model.to_owned()));
            }
        }
        instance.save()?;
    }
    let installed = whisper::probe().await.models;
    for session in state.open_sessions().await {
        let mut settings = session.settings_view();
        let current = settings["stt"]["local"]["model"]
            .as_str()
            .unwrap_or_default();
        if installed.iter().any(|name| name == current) {
            continue;
        }
        settings["stt"]["local"]["model"] = json!(model);
        if let Err(e) = session.update_settings(settings).await {
            tracing::warn!(
                "could not switch {} to the model {model}: {e}",
                session.workspace().name()
            );
        }
    }
    Ok(())
}

async fn run(state: &Arc<AppState>, id: &str, model: Option<String>) -> Result<(), Error> {
    let step = |text: &str| {
        state
            .installs
            .update(id, |job| job.progress = text.to_owned());
        state.notify(AppEvent::Requirements);
    };
    match id {
        "uteke" => {
            step("Downloading uteke");
            otake_uteke::install::install().await?;
            // The adapters that could not find uteke can start now.
            for session in state.open_sessions().await {
                session.reload_adapter().await;
            }
        }
        "whisper" => whisper::install_binary(&step).await?,
        "whisper_model" => {
            let model = model.unwrap_or_else(|| default_model(state));
            whisper::install_model(&model, &step).await?;
            select_model(state, &model).await?;
        }
        "diarization" => diarize::install(&step).await?,
        "libreoffice" => soffice::install(&step).await?,
        "browser" => {
            step("Downloading Obscura");
            crate::browser::engine::install().await?;
        }
        _ => return Err(Error::not_found("no such requirement")),
    }
    Ok(())
}

/// Start installing a requirement in the background.
pub async fn start(state: &Arc<AppState>, id: &str, model: Option<String>) -> Result<(), ApiError> {
    let rows = list(state).await;
    let row = rows
        .iter()
        .find(|row| row["id"] == id)
        .ok_or_else(|| ApiError::from(Error::not_found("no such requirement")))?;
    if row["installable"] != true {
        return Err(ApiError::invalid(format!(
            "Otake cannot install this itself here. {}",
            row["hint"].as_str().unwrap_or_default()
        )));
    }
    if let Some(model) = &model {
        if id != "whisper_model" {
            return Err(ApiError::invalid("only the whisper model takes `model`"));
        }
        if !whisper::MODELS.iter().any(|known| known.name == model) {
            return Err(ApiError::invalid(format!(
                "`{model}` is not a whisper model Otake knows"
            )));
        }
    }
    if !state.installs.claim(id) {
        return Err(Error::conflict("this install is already running").into());
    }
    state.notify(AppEvent::Requirements);
    let state = state.clone();
    let id = id.to_owned();
    tokio::spawn(async move {
        let outcome = run(&state, &id, model).await;
        if let Err(e) = &outcome {
            tracing::warn!("installing {id} failed: {e}");
        }
        state.installs.update(&id, |job| {
            job.running = false;
            job.error = outcome.err().map(|e| e.to_string());
        });
        state.notify(AppEvent::Requirements);
    });
    Ok(())
}
