//! `otake server init`, the terminal conversation that sets up a server
//! instance, and `otake doctor`, the requirement table.
//!
//! The conversation reads answers from any `BufRead` and writes to any
//! `Write`, so a test can drive it with a script. Nothing is written to disk
//! until every question is answered; a Ctrl-C before that leaves the previous
//! `instance.toml` intact.

use std::io::{self, BufRead, IsTerminal, Write};
use std::net::IpAddr;
use std::path::PathBuf;

use otake_core::diarize::DiarizeProbe;
use otake_core::whisper::{self, WhisperProbe};
use otake_uteke::install::UtekeProbe;

use crate::instance::{normalize_url, Instance, ModelSection, Role, ServerSection, TokenEntry};

const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 7878;
const DEFAULT_ROOT_TEXT: &str = "~/otake";
const DEFAULT_CHAT_URL: &str = "https://api.openai.com/v1";
const DEFAULT_CHAT_MODEL: &str = "gpt-4o-mini";
const DEFAULT_STT_MODEL: &str = "whisper-1";
const MIN_TOKEN_LEN: usize = 16;
const FFMPEG_HINT: &str = "Otake never installs ffmpeg. Debian/Ubuntu: sudo apt install ffmpeg; Fedora: sudo dnf install ffmpeg (RPM Fusion); macOS: brew install ffmpeg";
const BUILD_TOOLS_HINT: &str = "Debian/Ubuntu: sudo apt install cmake build-essential; Fedora: sudo dnf install cmake gcc-c++ make; macOS: brew install cmake";
const NO_TLS_WARNING: &str = "Listening beyond this machine: the server speaks plain HTTP, without TLS. Put a TLS reverse proxy in front of it for any network you do not fully trust.";
const NO_KEY_REASON: &str =
    "this address needs an API key: only a loopback address works without one";

/// Flags of `otake server init`. Each one given is the answer to its question
/// and the default when `yes` takes every default.
#[derive(Debug, Default)]
pub struct InitOptions {
    /// The instance file; the default location when not given.
    pub config: Option<PathBuf>,
    pub root: Option<PathBuf>,
    pub host: Option<String>,
    pub port: Option<u16>,
    /// An admin secret given instead of a generated one.
    pub token: Option<String>,
    pub whisper_model: Option<String>,
    /// Do not build whisper.cpp, download its model or install diarization.
    pub no_whisper: bool,
    /// Take every default and ask nothing.
    pub yes: bool,
}

/// The state of every requirement, probed once and updated after each install.
struct Requirements {
    uteke: UtekeProbe,
    ffmpeg: bool,
    whisper: WhisperProbe,
    diarize: DiarizeProbe,
}

impl Requirements {
    async fn gather() -> Requirements {
        Requirements {
            uteke: otake_uteke::install::probe("").await,
            ffmpeg: otake_core::media::ffmpeg_available(),
            whisper: whisper::probe().await,
            diarize: otake_core::diarize::probe().await,
        }
    }
}

/// How speech to text is done; `Off` leaves audio without transcripts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Speech {
    Local,
    Remote,
    Chat,
    Off,
}

impl Speech {
    fn mode(self) -> Option<&'static str> {
        match self {
            Speech::Local => Some("local"),
            Speech::Remote => Some("remote"),
            Speech::Chat => Some("chat"),
            Speech::Off => None,
        }
    }
}

/// What the conversation decided. `commit` writes it.
#[derive(Debug)]
struct Choices {
    root: PathBuf,
    host: String,
    port: u16,
    whisper_model: String,
    stt: Speech,
    chat: bool,
    speakers: bool,
    /// A generated admin secret, shown once after the file is saved.
    new_secret: Option<String>,
}

pub async fn server_init(options: InitOptions) -> Result<(), String> {
    validate_options(&options)?;
    let path = match &options.config {
        Some(path) => path.clone(),
        None => Instance::default_path().map_err(|e| e.to_string())?,
    };
    let mut instance = Instance::load(&path).map_err(|e| e.to_string())?;
    let terminal = io::stdin().is_terminal();
    if !options.yes && !terminal {
        return Err("`otake server init` asks its questions on a terminal. In a script, pass --yes with the flags you need: --root, --host, --port, --token, --whisper-model, --no-whisper".into());
    }
    let mut req = Requirements::gather().await;
    // Hiding typed input needs a terminal and `stty`; elsewhere it is shown.
    let hide_input = terminal && cfg!(unix);
    let mut session = Session::new(io::stdin().lock(), io::stdout(), options.yes, hide_input);
    let choices = session.converse(&mut instance, &mut req, &options).await?;
    commit(&mut instance, &choices)?;
    session.summary(&instance, &choices)
}

pub async fn doctor() -> Result<(), String> {
    let req = Requirements::gather().await;
    let path = Instance::default_path().map_err(|e| e.to_string())?;
    let instance = Instance::load(&path).map_err(|e| e.to_string())?;
    let mut out = io::stdout();
    writeln!(out, "Otake requirements ({})", path.display()).map_err(io_error)?;
    write_rows(&mut out, &requirement_rows(&req, &instance))
}

fn validate_options(options: &InitOptions) -> Result<(), String> {
    if let Some(host) = &options.host {
        parse_host(host)?;
    }
    if let Some(port) = options.port {
        parse_port(&port.to_string())?;
    }
    if let Some(token) = &options.token {
        parse_admin_token(token)?;
    }
    if let Some(model) = &options.whisper_model {
        parse_model(model)?;
        if options.no_whisper {
            return Err("--whisper-model and --no-whisper cannot be combined".into());
        }
    }
    if let Some(root) = &options.root {
        parse_root(&root.to_string_lossy())?;
    }
    Ok(())
}

/// The conversation: numbered steps, each question shows its default in
/// brackets, Enter accepts it, and an invalid answer is asked again.
struct Session<R, W> {
    input: R,
    out: W,
    /// `--yes`: every question takes its default without reading input.
    assume_yes: bool,
    /// Typed secrets are not echoed; only true on a Unix terminal.
    hide_input: bool,
}

impl<R: BufRead, W: Write> Session<R, W> {
    fn new(input: R, out: W, assume_yes: bool, hide_input: bool) -> Self {
        Session {
            input,
            out,
            assume_yes,
            hide_input,
        }
    }

    fn say(&mut self, text: &str) -> Result<(), String> {
        writeln!(self.out, "{text}").map_err(io_error)
    }

    fn heading(&mut self, title: &str) -> Result<(), String> {
        self.say("")?;
        self.say(title)
    }

    fn prompt(&mut self, text: &str) -> Result<(), String> {
        write!(self.out, "{text}").map_err(io_error)?;
        self.out.flush().map_err(io_error)
    }

    fn read_line(&mut self, hidden: bool) -> Result<String, String> {
        let echo = (hidden && self.hide_input).then(EchoOff::new);
        let mut line = String::new();
        let read = self.input.read_line(&mut line);
        drop(echo);
        if read.map_err(io_error)? == 0 {
            return Err("the input ended before the setup was finished; nothing was saved".into());
        }
        if hidden && self.hide_input {
            // The newline was typed but not shown, so end the line here.
            self.say("")?;
        }
        Ok(line.trim().to_string())
    }

    fn ask<T>(
        &mut self,
        label: &str,
        default: Option<&str>,
        parse: impl Fn(&str) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.assume_yes {
            let value = default
                .ok_or_else(|| format!("{label} has no default: pass its flag with --yes"))?;
            self.say(&format!("{label}: {value}"))?;
            return parse(value).map_err(|reason| format!("{label}: {reason}"));
        }
        let shown = default.map(|d| format!(" [{d}]")).unwrap_or_default();
        loop {
            self.prompt(&format!("{label}{shown}: "))?;
            let typed = self.read_line(false)?;
            let answer: &str = if typed.is_empty() {
                default.unwrap_or_default()
            } else {
                &typed
            };
            if answer.is_empty() {
                self.say("  a value is needed")?;
                continue;
            }
            match parse(answer) {
                Ok(value) => return Ok(value),
                Err(reason) => self.say(&format!("  {reason}"))?,
            }
        }
    }

    /// A secret: Enter keeps the stored one when there is one. `required`
    /// names why an empty answer is refused; `None` allows no key at all.
    fn ask_secret(
        &mut self,
        label: &str,
        keep: Option<&str>,
        required: Option<&str>,
        parse: impl Fn(&str) -> Result<String, String>,
    ) -> Result<String, String> {
        if self.assume_yes {
            return match (keep, required) {
                (Some(kept), _) => Ok(kept.to_string()),
                (None, None) => Ok(String::new()),
                (None, Some(_)) => Err(format!("{label} is needed: pass its flag with --yes")),
            };
        }
        if !self.hide_input {
            self.say("  (what you type is shown on screen)")?;
        }
        let shown = if keep.is_some() {
            " [Enter keeps the stored one]"
        } else {
            ""
        };
        loop {
            self.prompt(&format!("{label}{shown}: "))?;
            let typed = self.read_line(true)?;
            if typed.is_empty() {
                if let Some(kept) = keep {
                    return Ok(kept.to_string());
                }
                match required {
                    None => return Ok(String::new()),
                    Some(reason) => self.say(&format!("  {reason}"))?,
                }
                continue;
            }
            match parse(&typed) {
                Ok(value) => return Ok(value),
                Err(reason) => self.say(&format!("  {reason}"))?,
            }
        }
    }

    fn confirm(&mut self, question: &str, default: bool) -> Result<bool, String> {
        let hint = if default { "[Y/n]" } else { "[y/N]" };
        if self.assume_yes {
            let answer = if default { "yes" } else { "no" };
            self.say(&format!("{question} {hint} {answer}"))?;
            return Ok(default);
        }
        loop {
            self.prompt(&format!("{question} {hint}: "))?;
            let typed = self.read_line(false)?.to_ascii_lowercase();
            match typed.as_str() {
                "" => return Ok(default),
                "y" | "yes" => return Ok(true),
                "n" | "no" => return Ok(false),
                _ => self.say("  answer y or n")?,
            }
        }
    }

    /// A numbered menu; returns the index of the chosen option.
    fn choose(&mut self, label: &str, options: &[&str], default: usize) -> Result<usize, String> {
        let default = default.min(options.len().saturating_sub(1));
        if self.assume_yes {
            let picked = options.get(default).copied().unwrap_or_default();
            self.say(&format!("{label}: {picked}"))?;
            return Ok(default);
        }
        self.say(label)?;
        for (i, option) in options.iter().enumerate() {
            self.say(&format!("  {}) {option}", i + 1))?;
        }
        loop {
            self.prompt(&format!("Choose 1-{} [{}]: ", options.len(), default + 1))?;
            let typed = self.read_line(false)?;
            if typed.is_empty() {
                return Ok(default);
            }
            match typed.parse::<usize>() {
                Ok(n) if (1..=options.len()).contains(&n) => return Ok(n - 1),
                _ => self.say(&format!("  enter a number from 1 to {}", options.len()))?,
            }
        }
    }

    async fn converse(
        &mut self,
        instance: &mut Instance,
        req: &mut Requirements,
        options: &InitOptions,
    ) -> Result<Choices, String> {
        self.say(
            "Otake server setup. Press Ctrl-C at any time: nothing is saved until the last step.",
        )?;
        let root = self.step_root(options)?;
        let (host, port) = self.step_listen(options)?;
        let new_secret = self.step_admin(instance, options)?;
        let whisper_model = self.step_requirements(instance, req, options).await?;
        let stt = self.step_speech(instance, req, &whisper_model)?;
        let chat = self.step_chat(instance, stt)?;
        Ok(Choices {
            root,
            host,
            port,
            whisper_model,
            stt,
            chat,
            speakers: req.diarize.ready,
            new_secret,
        })
    }

    fn step_root(&mut self, options: &InitOptions) -> Result<PathBuf, String> {
        self.heading("1. Workspaces")?;
        self.say("Workspaces are folders of notes on this machine. A missing folder is created at the end.")?;
        let default = options.root.as_ref().map_or_else(
            || DEFAULT_ROOT_TEXT.to_string(),
            |root| root.display().to_string(),
        );
        self.ask(
            "Folder for the workspaces",
            Some(default.as_str()),
            parse_root,
        )
    }

    fn step_listen(&mut self, options: &InitOptions) -> Result<(String, u16), String> {
        self.heading("2. Listen address")?;
        let host = self.ask(
            "Address to listen on",
            Some(options.host.as_deref().unwrap_or(DEFAULT_HOST)),
            parse_host,
        )?;
        let port_default = options.port.unwrap_or(DEFAULT_PORT).to_string();
        let port = self.ask("Port", Some(port_default.as_str()), parse_port)?;
        if !is_loopback(&host) {
            self.say(NO_TLS_WARNING)?;
        }
        Ok((host, port))
    }

    /// Returns the generated secret, when one was generated.
    fn step_admin(
        &mut self,
        instance: &mut Instance,
        options: &InitOptions,
    ) -> Result<Option<String>, String> {
        self.heading("3. Admin token")?;
        self.say(
            "The admin token manages tokens, settings and requirements. Only its hash is stored.",
        )?;
        let old_admins: Vec<String> = instance
            .file()
            .tokens
            .iter()
            .filter(|t| t.role == Role::Admin)
            .map(|t| t.id.clone())
            .collect();
        if !old_admins.is_empty() {
            self.say(&format!(
                "This instance already has {} admin token(s).",
                old_admins.len()
            ))?;
            if options.token.is_none() && self.confirm("Keep the existing admin token?", true)? {
                return Ok(None);
            }
        }
        let given = if let Some(token) = &options.token {
            Some(token.trim().to_string())
        } else if self.confirm("Generate the admin token? (no: type your own)", true)? {
            None
        } else {
            Some(self.ask_secret(
                "Admin token (at least 16 characters)",
                None,
                Some("an admin token is needed"),
                parse_admin_token,
            )?)
        };
        // The new token is added before the old ones are removed, so the
        // last admin token is never removed.
        let name = admin_name(instance.file().tokens.as_slice());
        let (_, secret) = instance
            .add_token(&name, Role::Admin, given.as_deref())
            .map_err(|e| e.to_string())?;
        for id in &old_admins {
            instance.revoke_token(id).map_err(|e| e.to_string())?;
        }
        if !old_admins.is_empty() {
            self.say("The previous admin token stops working when the setup is saved.")?;
        }
        Ok(given.is_none().then_some(secret))
    }

    /// Shows the requirements, offers the installs, and returns the whisper
    /// model the rest of the setup uses.
    async fn step_requirements(
        &mut self,
        instance: &Instance,
        req: &mut Requirements,
        options: &InitOptions,
    ) -> Result<String, String> {
        self.heading("4. Requirements")?;
        write_rows(&mut self.out, &requirement_rows(req, instance))?;
        let progress = |step: &str| println!("    {step}");

        if !req.uteke.ok {
            if req.uteke.installable {
                let question = format!(
                    "Install uteke {} now? (downloads the pinned release)",
                    req.uteke.pinned_version
                );
                if self.confirm(&question, true)? {
                    match otake_uteke::install::install().await {
                        Ok(probe) => {
                            req.uteke = probe;
                            self.say(&format!("  uteke {} installed", req.uteke.pinned_version))?;
                        }
                        Err(e) => self.say(&format!("  the uteke install failed: {e}"))?,
                    }
                }
            } else {
                self.say(&format!(
                    "  uteke has no release for this platform: install uteke-serve {} or newer by hand",
                    req.uteke.min_version
                ))?;
            }
        }

        if options.no_whisper {
            return Ok(options
                .whisper_model
                .clone()
                .unwrap_or_else(|| whisper::DEFAULT_MODEL.to_string()));
        }

        if req.whisper.binary.is_none() {
            if req.whisper.buildable {
                self.say("whisper.cpp is built from source with cmake and a C++ compiler. This takes a few minutes.")?;
                if self.confirm("Build whisper.cpp now?", true)? {
                    match whisper::install_binary(&progress).await {
                        Ok(()) => {
                            req.whisper = whisper::probe().await;
                            self.say("  whisper.cpp built")?;
                        }
                        Err(e) => self.say(&format!("  the whisper.cpp build failed: {e}"))?,
                    }
                }
            } else {
                self.say(&format!(
                    "  whisper.cpp cannot be built here; missing: {}",
                    req.whisper.missing_build_tools.join(", ")
                ))?;
                self.say(&format!(
                    "  install them, then run this again: {BUILD_TOOLS_HINT}"
                ))?;
            }
        }

        self.say("")?;
        self.say("Whisper models, for speech to text on this machine:")?;
        for model in whisper::MODELS {
            self.say(&format!(
                "  {:<8} {:>5} MB  {}",
                model.name, model.size_mb, model.note
            ))?;
        }
        let default_model = options
            .whisper_model
            .clone()
            .unwrap_or_else(|| whisper::DEFAULT_MODEL.to_string());
        let model = self.ask("Whisper model", Some(default_model.as_str()), parse_model)?;
        if !model_installed(req, &model) {
            if req.whisper.binary.is_some() {
                let question = format!(
                    "Download the {model} model ({} MB) now?",
                    model_size(&model)
                );
                if self.confirm(&question, true)? {
                    match whisper::install_model(&model, &progress).await {
                        Ok(()) => req.whisper = whisper::probe().await,
                        Err(e) => self.say(&format!("  the model download failed: {e}"))?,
                    }
                }
            } else {
                self.say(
                    "  the model is downloaded once whisper.cpp is installed: run this setup again",
                )?;
            }
        }

        if req.diarize.ready {
            self.say("Speaker diarization: installed")?;
        } else if req.diarize.installable {
            self.say("Speaker diarization tells the speakers of a recording apart (about 480 MB to download).")?;
            let default = req.whisper.binary.is_some();
            if self.confirm("Install speaker diarization now?", default)? {
                match otake_core::diarize::install(&progress).await {
                    Ok(()) => req.diarize = otake_core::diarize::probe().await,
                    Err(e) => {
                        self.say(&format!("  the speaker diarization install failed: {e}"))?
                    }
                }
            }
        } else {
            self.say(&format!(
                "  speaker diarization is not available on this platform: {}",
                req.diarize.detail
            ))?;
        }
        Ok(model)
    }

    fn step_speech(
        &mut self,
        instance: &mut Instance,
        req: &Requirements,
        whisper_model: &str,
    ) -> Result<Speech, String> {
        self.heading("5. Speech to text")?;
        self.say("Speech to text turns the audio of recordings into text for search and minutes.")?;
        let local_ready = req.whisper.binary.is_some() && model_installed(req, whisper_model);
        let mut menu: Vec<(Speech, String)> = Vec::new();
        if local_ready {
            menu.push((
                Speech::Local,
                format!("local: whisper.cpp on this machine, model {whisper_model}"),
            ));
        }
        menu.push((
            Speech::Remote,
            "remote: an OpenAI-compatible transcription endpoint of your own".to_string(),
        ));
        menu.push((
            Speech::Chat,
            "chat: the chat model of the next step takes the audio".to_string(),
        ));
        menu.push((
            Speech::Off,
            "none: audio files stay without transcripts".to_string(),
        ));
        let texts: Vec<&str> = menu.iter().map(|(_, text)| text.as_str()).collect();
        let preferred = if local_ready {
            Speech::Local
        } else {
            Speech::Off
        };
        let default = menu
            .iter()
            .position(|(speech, _)| *speech == preferred)
            .unwrap_or(0);
        let picked = self.choose("How is speech turned into text?", &texts, default)?;
        let stt = menu.get(picked).map_or(Speech::Off, |(speech, _)| *speech);

        if stt == Speech::Remote {
            let existing = instance.file().stt.clone();
            let base_default = (!existing.base_url.is_empty()).then(|| existing.base_url.clone());
            let base = self.ask(
                "Endpoint base URL (e.g. https://api.openai.com/v1)",
                base_default.as_deref(),
                parse_url,
            )?;
            let keep = if existing.base_url == base {
                Some(existing.api_key.as_str()).filter(|k| !k.is_empty())
            } else {
                None
            };
            let required = if is_loopback_url(&base) {
                None
            } else {
                Some(NO_KEY_REASON)
            };
            let api_key = self.ask_secret("API key", keep, required, |key| Ok(key.to_string()))?;
            let model_default = if existing.model.is_empty() {
                DEFAULT_STT_MODEL
            } else {
                existing.model.as_str()
            };
            let model = self.ask("Transcription model", Some(model_default), parse_name)?;
            instance.file_mut().stt = ModelSection {
                base_url: base,
                api_key,
                model,
            };
        }
        Ok(stt)
    }

    fn step_chat(&mut self, instance: &mut Instance, stt: Speech) -> Result<bool, String> {
        self.heading("6. Chat model")?;
        self.say(
            "The chat model writes image and video descriptions, summaries and meeting minutes.",
        )?;
        if let Some((model, base_url)) = chat_from_environment() {
            self.say(&format!(
                "The environment sets it (OTAKE_LLM_*): {model} at {base_url}. Start `otake serve` with the same variables."
            ))?;
            return Ok(true);
        }
        let existing = instance.file().llm.clone();
        let configured = !existing.base_url.is_empty() || !existing.model.is_empty();
        let chat = if stt == Speech::Chat {
            self.say("Speech to text uses the chat model, so it is set up here.")?;
            true
        } else {
            self.confirm("Configure a chat model now?", configured)?
        };
        if !chat {
            instance.file_mut().llm = ModelSection::default();
            self.say("Without a chat model, image and video descriptions, summaries and meeting minutes stay off.")?;
            return Ok(false);
        }
        let base_default = if existing.base_url.is_empty() {
            DEFAULT_CHAT_URL.to_string()
        } else {
            existing.base_url.clone()
        };
        let base = self.ask("Endpoint base URL", Some(base_default.as_str()), parse_url)?;
        let keep = if existing.base_url == base {
            Some(existing.api_key.as_str()).filter(|k| !k.is_empty())
        } else {
            None
        };
        let required = if is_loopback_url(&base) {
            None
        } else {
            Some(NO_KEY_REASON)
        };
        let api_key = self.ask_secret("API key", keep, required, |key| Ok(key.to_string()))?;
        let model_default = if existing.model.is_empty() {
            DEFAULT_CHAT_MODEL
        } else {
            existing.model.as_str()
        };
        let model = self.ask("Chat model (multimodal)", Some(model_default), parse_name)?;
        instance.file_mut().llm = ModelSection {
            base_url: base,
            api_key,
            model,
        };
        Ok(true)
    }

    fn summary(&mut self, instance: &Instance, choices: &Choices) -> Result<(), String> {
        let file = instance.file();
        let speech = match choices.stt {
            Speech::Local => format!(
                "local, whisper.cpp with the {} model",
                choices.whisper_model
            ),
            Speech::Remote => format!("remote endpoint {}", file.stt.base_url),
            Speech::Chat => format!("the chat model {}", file.llm.model),
            Speech::Off => "off: audio stays without transcripts".to_string(),
        };
        let chat = if let Some((model, base_url)) = chat_from_environment() {
            format!("{model} at {base_url}, from the environment (OTAKE_LLM_*)")
        } else if choices.chat {
            format!("{} at {}", file.llm.model, file.llm.base_url)
        } else {
            "not set: image and video descriptions, summaries and meeting minutes are off"
                .to_string()
        };
        let speakers = if choices.speakers && choices.stt == Speech::Local {
            "on"
        } else {
            "off"
        };
        let url = format!("http://{}:{}", host_for_url(&choices.host), choices.port);
        self.say("")?;
        self.say("Otake is set up.")?;
        self.say(&format!("  config       {}", instance.path().display()))?;
        self.say(&format!("  workspaces   {}", choices.root.display()))?;
        self.say(&format!("  listens on   {url}"))?;
        self.say(&format!("  speech       {speech}"))?;
        self.say(&format!("  chat model   {chat}"))?;
        self.say(&format!("  speakers     {speakers}"))?;
        if let Some(secret) = &choices.new_secret {
            self.say("")?;
            self.say("Admin token, shown once. Store it now; only its hash is kept:")?;
            self.say(&format!("  {secret}"))?;
        }
        self.say("")?;
        self.say("Start the server:     otake serve")?;
        self.say("Add a device token:   otake server token add <name>")?;
        self.say(&format!("MCP endpoint:           {url}/mcp"))?;
        Ok(())
    }
}

/// Turns terminal echo off while a secret is typed; it comes back on drop.
struct EchoOff;

impl EchoOff {
    fn new() -> Self {
        set_echo(false);
        EchoOff
    }
}

impl Drop for EchoOff {
    fn drop(&mut self) {
        set_echo(true);
    }
}

#[cfg(unix)]
fn set_echo(on: bool) {
    let _ = std::process::Command::new("stty")
        .arg(if on { "echo" } else { "-echo" })
        .status();
}

#[cfg(not(unix))]
fn set_echo(_on: bool) {}

fn commit(instance: &mut Instance, choices: &Choices) -> Result<(), String> {
    std::fs::create_dir_all(&choices.root)
        .map_err(|e| format!("cannot create {}: {e}", choices.root.display()))?;
    let file = instance.file_mut();
    file.server = ServerSection {
        host: choices.host.clone(),
        port: choices.port,
        root: choices.root.to_string_lossy().into_owned(),
        // Set by hand; running the setup again keeps it.
        public_url: std::mem::take(&mut file.server.public_url),
    };
    // The default model is stored as "" so a later change of the default
    // applies to this instance too.
    file.whisper_model = if choices.whisper_model == whisper::DEFAULT_MODEL {
        String::new()
    } else {
        choices.whisper_model.clone()
    };
    let defaults = std::mem::take(&mut file.defaults);
    file.defaults = defaults_for(defaults, choices);
    instance.save().map_err(|e| e.to_string())
}

/// The defaults new workspaces start from. Only the keys the setup owns are
/// set or removed; everything else the table holds is kept.
fn defaults_for(mut defaults: toml::Table, choices: &Choices) -> toml::Table {
    defaults.insert("setup_done".into(), toml::Value::Boolean(true));

    let mut media = take_table(&mut defaults, "media");
    media.insert("image".into(), media_mode(choices.chat));
    media.insert("audio".into(), media_mode(choices.stt != Speech::Off));
    media.insert("video".into(), media_mode(choices.chat));
    defaults.insert("media".into(), toml::Value::Table(media));

    let mut stt = take_table(&mut defaults, "stt");
    match choices.stt.mode() {
        Some(mode) => {
            stt.insert("mode".into(), toml::Value::String(mode.to_string()));
        }
        None => {
            stt.remove("mode");
        }
    }
    if choices.speakers && choices.stt == Speech::Local {
        stt.insert("speakers".into(), toml::Value::Boolean(true));
    } else {
        stt.remove("speakers");
    }
    let mut local = take_table(&mut stt, "local");
    local.insert(
        "model".into(),
        toml::Value::String(choices.whisper_model.clone()),
    );
    stt.insert("local".into(), toml::Value::Table(local));
    defaults.insert("stt".into(), toml::Value::Table(stt));
    defaults
}

/// The chat model the environment fixes for this instance, if it does.
fn chat_from_environment() -> Option<(String, String)> {
    let fixed = otake_core::settings::Fixed::read().llm;
    fixed.model.zip(fixed.base_url)
}

fn media_mode(advanced: bool) -> toml::Value {
    let mode = if advanced { "advanced" } else { "reference" };
    toml::Value::String(mode.to_string())
}

fn take_table(table: &mut toml::Table, key: &str) -> toml::Table {
    match table.remove(key) {
        Some(toml::Value::Table(inner)) => inner,
        _ => toml::Table::new(),
    }
}

/// `admin`, or `admin-2`, `admin-3`… when the name is taken.
fn admin_name(tokens: &[TokenEntry]) -> String {
    let taken = |name: &str| tokens.iter().any(|t| t.name.eq_ignore_ascii_case(name));
    if !taken("admin") {
        return "admin".to_string();
    }
    (2..)
        .map(|n| format!("admin-{n}"))
        .find(|name| !taken(name.as_str()))
        .unwrap_or_default()
}

fn model_installed(req: &Requirements, model: &str) -> bool {
    req.whisper.models.iter().any(|m| m.as_str() == model)
}

fn model_size(name: &str) -> u32 {
    whisper::MODELS
        .iter()
        .find(|m| m.name == name)
        .map_or(0, |m| m.size_mb)
}

fn expand_home(text: &str) -> Result<PathBuf, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("enter a folder".into());
    }
    let home = || {
        dirs::home_dir()
            .ok_or_else(|| "this user has no home folder: enter a full path".to_string())
    };
    if trimmed == "~" {
        return home();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return Ok(home()?.join(rest));
    }
    Ok(PathBuf::from(trimmed))
}

fn parse_root(input: &str) -> Result<PathBuf, String> {
    let path = expand_home(input)?;
    let path = std::path::absolute(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if path.exists() {
        if !path.is_dir() {
            return Err(format!("{} is not a folder", path.display()));
        }
        // Writes a probe file: an existing folder that cannot take the
        // workspaces fails here, not after every question.
        let probe = path.join(format!(".otake-setup-{}", uuid::Uuid::new_v4().simple()));
        std::fs::write(&probe, b"")
            .map_err(|e| format!("{} is not writable: {e}", path.display()))?;
        let _ = std::fs::remove_file(&probe);
    }
    Ok(path)
}

fn parse_host(input: &str) -> Result<String, String> {
    let host = input.trim();
    if host.parse::<IpAddr>().is_ok() {
        return Ok(host.to_string());
    }
    let valid_label = |label: &str| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    if host.len() <= 253 && host.split('.').all(valid_label) {
        Ok(host.to_string())
    } else {
        Err("use an IP address or a host name, such as 127.0.0.1, 0.0.0.0 or example.com (no port, no scheme)".into())
    }
}

fn parse_port(input: &str) -> Result<u16, String> {
    input
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|port| *port > 0)
        .ok_or_else(|| "the port is a number from 1 to 65535".to_string())
}

fn parse_admin_token(input: &str) -> Result<String, String> {
    let token = input.trim();
    if token.chars().count() < MIN_TOKEN_LEN {
        return Err(format!(
            "the admin token is at least {MIN_TOKEN_LEN} characters"
        ));
    }
    if token.chars().any(char::is_whitespace) {
        return Err("the admin token has no spaces".into());
    }
    Ok(token.to_string())
}

fn parse_model(input: &str) -> Result<String, String> {
    let name = input.trim();
    if whisper::MODELS.iter().any(|m| m.name == name) {
        return Ok(name.to_string());
    }
    let names: Vec<&str> = whisper::MODELS.iter().map(|m| m.name).collect();
    Err(format!("choose one of: {}", names.join(", ")))
}

fn parse_url(input: &str) -> Result<String, String> {
    normalize_url(input).map_err(|e| e.to_string())
}

fn parse_name(input: &str) -> Result<String, String> {
    let name = input.trim();
    if name.is_empty() {
        Err("a name is needed".into())
    } else {
        Ok(name.to_string())
    }
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// The host part of an `http(s)://` URL, without userinfo, port or path.
fn url_host(url: &str) -> Option<&str> {
    let after_scheme = url.split_once("://")?.1;
    let authority = after_scheme.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    if let Some(bracketed) = host_port.strip_prefix('[') {
        return bracketed.split(']').next();
    }
    host_port.split(':').next()
}

fn is_loopback_url(url: &str) -> bool {
    url_host(url).is_some_and(is_loopback)
}

/// An IPv6 literal needs brackets in a URL.
fn host_for_url(host: &str) -> String {
    if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

fn io_error(error: io::Error) -> String {
    format!("cannot read or write the terminal: {error}")
}

/// One line of the requirement table.
struct Row {
    title: &'static str,
    status: &'static str,
    detail: String,
    hint: Option<String>,
}

fn requirement_rows(req: &Requirements, instance: &Instance) -> Vec<Row> {
    let file = instance.file();
    let model = if file.whisper_model.is_empty() {
        whisper::DEFAULT_MODEL
    } else {
        file.whisper_model.as_str()
    };
    let uteke = &req.uteke;
    let whisper_probe = &req.whisper;
    let installed = model_installed(req, model);
    let admins = file.tokens.iter().filter(|t| t.role == Role::Admin).count();
    let chat = if file.llm.base_url.is_empty() && file.llm.model.is_empty() {
        "no chat model".to_string()
    } else {
        format!("chat model {} at {}", file.llm.model, file.llm.base_url)
    };

    vec![
        Row {
            title: "uteke",
            status: if uteke.ok {
                "ok"
            } else if uteke.found {
                "outdated"
            } else {
                "missing"
            },
            detail: match &uteke.path {
                Some(path) => format!(
                    "{path} ({}), version {}",
                    uteke.source.unwrap_or("unknown"),
                    uteke.version.as_deref().unwrap_or("unknown")
                ),
                None => "not found".to_string(),
            },
            hint: if uteke.ok {
                None
            } else if uteke.installable {
                Some(format!(
                    "otake uteke install (downloads uteke {})",
                    uteke.pinned_version
                ))
            } else {
                Some(format!(
                    "install uteke-serve {} or newer and put it on PATH",
                    uteke.min_version
                ))
            },
        },
        Row {
            title: "ffmpeg",
            status: if req.ffmpeg { "ok" } else { "missing" },
            detail: if req.ffmpeg {
                "ffmpeg and ffprobe on PATH".to_string()
            } else {
                "not found on PATH".to_string()
            },
            hint: (!req.ffmpeg).then(|| FFMPEG_HINT.to_string()),
        },
        Row {
            title: "whisper.cpp",
            status: if whisper_probe.binary.is_some() {
                "ok"
            } else {
                "missing"
            },
            detail: match &whisper_probe.binary {
                Some(binary) => format!(
                    "{binary} ({}), version {}",
                    whisper_probe.source.unwrap_or("unknown"),
                    whisper_probe.version.as_deref().unwrap_or("unknown")
                ),
                None if whisper_probe.missing_build_tools.is_empty() => "not found".to_string(),
                None => format!(
                    "not found; missing build tools: {}",
                    whisper_probe.missing_build_tools.join(", ")
                ),
            },
            hint: if whisper_probe.binary.is_some() {
                None
            } else if whisper_probe.buildable {
                Some("`otake server init` builds it from source (a few minutes)".to_string())
            } else {
                Some(format!(
                    "install the build tools, then run it again: {BUILD_TOOLS_HINT}"
                ))
            },
        },
        Row {
            title: "whisper model",
            status: if installed { "ok" } else { "missing" },
            detail: if installed {
                format!("{model} installed")
            } else {
                format!("{model} not installed")
            },
            hint: if installed {
                None
            } else {
                Some(
                    "`otake server init` downloads it, or install it from the requirements page"
                        .to_string(),
                )
            },
        },
        Row {
            title: "speaker diarization",
            status: if req.diarize.ready { "ok" } else { "missing" },
            detail: req.diarize.detail.clone(),
            hint: if req.diarize.ready {
                None
            } else if req.diarize.installable {
                Some("`otake server init` installs it (about 480 MB)".to_string())
            } else {
                Some("not available on this platform".to_string())
            },
        },
        Row {
            title: "credentials",
            status: if admins > 0 { "ok" } else { "missing" },
            detail: format!(
                "{admins} admin token{}; {chat}",
                if admins == 1 { "" } else { "s" }
            ),
            hint: if admins > 0 {
                None
            } else {
                Some("`otake server init` creates an admin token".to_string())
            },
        },
    ]
}

fn write_rows(out: &mut impl Write, rows: &[Row]) -> Result<(), String> {
    for row in rows {
        writeln!(out, "  {:<20} {:<9} {}", row.title, row.status, row.detail).map_err(io_error)?;
        if let Some(hint) = &row.hint {
            writeln!(out, "  {:<20} {:<9} -> {hint}", "", "").map_err(io_error)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::testing::{empty_instance, scratch_dir};

    fn script(lines: &[&str]) -> String {
        lines.iter().map(|line| format!("{line}\n")).collect()
    }

    fn missing_requirements() -> Requirements {
        Requirements {
            uteke: UtekeProbe {
                found: false,
                path: None,
                version: None,
                ok: false,
                min_version: "0.24.0".into(),
                source: None,
                installable: true,
                pinned_version: "0.24.2",
            },
            ffmpeg: false,
            whisper: WhisperProbe {
                binary: None,
                source: None,
                version: None,
                models: Vec::new(),
                vad: false,
                missing_build_tools: vec!["cmake"],
                buildable: false,
                acceleration: None,
            },
            diarize: DiarizeProbe {
                ready: false,
                detail: "not installed".into(),
                installable: true,
            },
        }
    }

    fn choices(stt: Speech, chat: bool, speakers: bool) -> Choices {
        Choices {
            root: PathBuf::from("/srv/otake"),
            host: "127.0.0.1".into(),
            port: 7878,
            whisper_model: "small".into(),
            stt,
            chat,
            speakers,
            new_secret: None,
        }
    }

    #[test]
    fn ports_are_numbers_from_one() {
        assert_eq!(parse_port(" 7878 "), Ok(7878));
        assert!(parse_port("0").is_err());
        assert!(parse_port("65536").is_err());
        assert!(parse_port("http").is_err());
    }

    #[test]
    fn hosts_are_addresses_or_names() {
        for ok in [
            "127.0.0.1",
            "0.0.0.0",
            "::1",
            "example.com",
            "otake-1.local",
        ] {
            assert!(parse_host(ok).is_ok(), "{ok} should be accepted");
        }
        for bad in [
            "",
            "http://example.com",
            "host:80",
            "-bad.example",
            "a b",
            "a..b",
        ] {
            assert!(parse_host(bad).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn admin_tokens_are_at_least_sixteen_characters_without_spaces() {
        assert!(parse_admin_token("short").is_err());
        assert!(parse_admin_token("0123456789abcdef").is_ok());
        assert!(parse_admin_token("has a space in it here").is_err());
    }

    #[test]
    fn loopback_is_judged_from_the_url_host() {
        assert!(is_loopback_url("http://127.0.0.1:8080/v1"));
        assert!(is_loopback_url("http://localhost"));
        assert!(is_loopback_url("http://[::1]:9/x"));
        assert!(is_loopback_url("http://user:pw@127.0.0.1/"));
        assert!(!is_loopback_url("https://api.openai.com/v1"));
        assert!(!is_loopback_url("https://127.0.0.1.example.com"));
    }

    #[test]
    fn admin_names_skip_taken_ones() {
        let mut instance = empty_instance();
        assert_eq!(admin_name(instance.file().tokens.as_slice()), "admin");
        instance.add_token("admin", Role::Device, None).unwrap();
        assert_eq!(admin_name(instance.file().tokens.as_slice()), "admin-2");
        instance.add_token("Admin-2", Role::Device, None).unwrap();
        assert_eq!(admin_name(instance.file().tokens.as_slice()), "admin-3");
    }

    #[test]
    fn defaults_follow_the_answers() {
        let local = defaults_for(toml::Table::new(), &choices(Speech::Local, true, true));
        assert_eq!(local["setup_done"].as_bool(), Some(true));
        assert_eq!(local["media"]["audio"].as_str(), Some("advanced"));
        assert_eq!(local["media"]["image"].as_str(), Some("advanced"));
        assert_eq!(local["media"]["video"].as_str(), Some("advanced"));
        assert_eq!(local["stt"]["mode"].as_str(), Some("local"));
        assert_eq!(local["stt"]["speakers"].as_bool(), Some(true));
        assert_eq!(local["stt"]["local"]["model"].as_str(), Some("small"));

        let remote = defaults_for(toml::Table::new(), &choices(Speech::Remote, false, true));
        assert_eq!(remote["media"]["audio"].as_str(), Some("advanced"));
        assert_eq!(remote["media"]["image"].as_str(), Some("reference"));
        assert_eq!(remote["stt"]["mode"].as_str(), Some("remote"));
        assert!(remote["stt"].get("speakers").is_none());

        let none = defaults_for(toml::Table::new(), &choices(Speech::Off, false, false));
        assert_eq!(none["media"]["audio"].as_str(), Some("reference"));
        assert_eq!(none["media"]["video"].as_str(), Some("reference"));
        assert!(none["stt"].get("mode").is_none());
    }

    #[test]
    fn defaults_drop_speech_keys_that_no_longer_apply_and_keep_the_rest() {
        let stale: toml::Table = toml::from_str(
            "[stt]\nmode = \"local\"\nspeakers = true\nlanguage = \"nl\"\n[media]\naudio = \"advanced\"\n[minutes]\nfolder = \"Notes\"\n",
        )
        .unwrap();
        let out = defaults_for(stale, &choices(Speech::Off, false, false));
        assert!(out["stt"].get("mode").is_none());
        assert!(out["stt"].get("speakers").is_none());
        assert_eq!(out["stt"]["language"].as_str(), Some("nl"));
        assert_eq!(out["media"]["audio"].as_str(), Some("reference"));
        assert_eq!(out["minutes"]["folder"].as_str(), Some("Notes"));
    }

    #[test]
    fn the_wizard_reads_a_pinned_script_and_writes_its_answers() {
        // Installs declined: uteke, the whisper model download, and diarization.
        let dir = scratch_dir();
        let path = dir.join("instance.toml");
        let root = dir.join("workspaces");
        let mut instance = Instance::load(&path).unwrap();
        let options = InitOptions {
            config: Some(path.clone()),
            root: Some(root.clone()),
            ..InitOptions::default()
        };
        let mut req = missing_requirements();
        let answers = [
            "",  // workspace folder
            "",  // address
            "",  // port
            "",  // generate the admin token
            "n", // install uteke
            "",  // whisper model
            "n", // speaker diarization
            "",  // speech to text: none
            "n", // chat model
        ];
        let input = script(&answers);
        let mut session = Session::new(input.as_bytes(), Vec::new(), false, false);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let picked = runtime
            .block_on(session.converse(&mut instance, &mut req, &options))
            .unwrap();
        assert_eq!(picked.stt, Speech::Off);
        assert!(!picked.chat);
        assert!(!picked.speakers);
        assert_eq!(picked.whisper_model, whisper::DEFAULT_MODEL);
        assert!(picked.new_secret.is_some());

        commit(&mut instance, &picked).unwrap();
        let saved = Instance::load(&path).unwrap();
        let file = saved.file();
        assert_eq!(file.server.host, "127.0.0.1");
        assert_eq!(file.server.port, 7878);
        assert_eq!(file.server.root, root.display().to_string());
        assert_eq!(file.whisper_model, "");
        assert_eq!(file.tokens.len(), 1);
        assert!(saved.has_admin());
        assert!(file.llm.model.is_empty());
        assert!(root.is_dir());
        assert_eq!(file.defaults["setup_done"].as_bool(), Some(true));
        assert_eq!(file.defaults["media"]["audio"].as_str(), Some("reference"));
        assert_eq!(file.defaults["media"]["image"].as_str(), Some("reference"));
        assert_eq!(
            file.defaults["stt"]["local"]["model"].as_str(),
            Some(whisper::DEFAULT_MODEL)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_answers_are_asked_again_with_the_reason() {
        let dir = scratch_dir();
        let mut instance = empty_instance();
        let options = InitOptions {
            root: Some(dir.join("workspaces")),
            ..InitOptions::default()
        };
        let mut req = missing_requirements();
        let answers = ["", "", "x", "7879", "", "n", "", "n", "", "n"];
        let input = script(&answers);
        let mut session = Session::new(input.as_bytes(), Vec::new(), false, false);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let picked = runtime
            .block_on(session.converse(&mut instance, &mut req, &options))
            .unwrap();
        assert_eq!(picked.port, 7879);
        let transcript = String::from_utf8(session.out).unwrap();
        assert!(transcript.contains("the port is a number from 1 to 65535"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_closed_input_ends_the_setup_without_a_choice() {
        let mut instance = empty_instance();
        let options = InitOptions::default();
        let mut req = missing_requirements();
        let input = script(&[""]);
        let mut session = Session::new(input.as_bytes(), Vec::new(), false, false);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let result = runtime.block_on(session.converse(&mut instance, &mut req, &options));
        assert!(result.is_err_and(|e| e.contains("ended")));
        assert!(!instance.has_admin());
    }
}
