//! The command line: the desktop app (a local server plus a window on it),
//! the headless server, and the MCP server agents talk to.

use std::future::Future;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand, ValueEnum};
use otake_core::app::AppStore;
use otake_core::{diarize, soffice, whisper};

use crate::instance::{Instance, Role};
use crate::state::{AppState, Mode, VERSION};
use crate::{http, mcp, running, setup, update, window};

const DEFAULT_PORT: u16 = 7878;

#[derive(Parser)]
#[command(
    name = "otake",
    version,
    about = "A knowledge base of plain Markdown files over a pluggable knowledge engine"
)]
pub struct Cli {
    /// Workspace folder to register and open at start (repeatable)
    #[arg(long, global = true, value_name = "FOLDER")]
    workspace: Vec<PathBuf>,
    /// Address to listen on (default: 127.0.0.1, or the one `otake server init` stored)
    #[arg(long, global = true)]
    host: Option<String>,
    /// Port to listen on (0 picks a free one). Default: 7878; the desktop
    /// app takes a free one when 7878 is in use
    #[arg(long, global = true)]
    port: Option<u16>,
    /// An admin token for this run. The desktop app generates one; `otake
    /// serve` uses the stored tokens and accepts this one on top
    #[arg(long, global = true, env = "OTAKE_TOKEN", hide_env_values = true)]
    token: Option<String>,
    /// The instance configuration file (default: instance.toml in Otake's
    /// config directory). The list of workspaces is kept next to it
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,
    /// Do not open a window or the browser
    #[arg(long, global = true)]
    no_open: bool,
    /// Open the default browser instead of an app window
    #[arg(long, global = true)]
    browser: bool,
    /// Log more
    #[arg(short, long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run headless: a knowledge base reachable over HTTP and MCP, with access tokens
    Serve {
        /// The folder workspaces are created in (default: the one `otake server init` stored)
        #[arg(long, value_name = "DIR")]
        root: Option<PathBuf>,
    },
    /// Set up and administer the headless server
    Server {
        #[command(subcommand)]
        action: ServerAction,
    },
    /// Check what this machine has of what Otake needs
    Doctor,
    /// Install the newest release of Otake; with --check only say whether there is one
    Update {
        /// Only report whether a newer release exists; install nothing
        #[arg(long)]
        check: bool,
    },
    /// Speak the Model Context Protocol on stdin and stdout, for agents.
    /// Uses the Otake on this machine, or with --url and --token an Otake server
    Mcp {
        /// Bridge to this Otake server; --token is its access token
        #[arg(long, value_name = "URL")]
        url: Option<String>,
    },
    /// Manage the uteke knowledge engine Otake runs
    Uteke {
        #[command(subcommand)]
        action: ToolAction,
    },
    /// Manage whisper.cpp, the local speech to text
    Whisper {
        #[command(subcommand)]
        action: WhisperAction,
    },
    /// Manage speaker recognition (who speaks when in a recording)
    Speakers {
        #[command(subcommand)]
        action: ToolAction,
    },
    /// Manage LibreOffice, which draws Word and PowerPoint files as their pages
    Office {
        #[command(subcommand)]
        action: ToolAction,
    },
    /// Manage Obscura, the browser the agent drives
    Browser {
        #[command(subcommand)]
        action: ToolAction,
    },
    /// Install, update and test plugins
    Plugin {
        #[command(subcommand)]
        action: crate::plugins::Command,
    },
}

#[derive(Subcommand)]
enum ServerAction {
    /// Ask what the server needs and write its configuration: workspace root,
    /// address, admin token, requirements, speech to text, chat model
    Init {
        /// The folder workspaces are created in
        #[arg(long, value_name = "DIR")]
        root: Option<PathBuf>,
        /// The whisper model to install for local speech to text
        #[arg(long, value_name = "NAME")]
        whisper_model: Option<String>,
        /// Do not install local speech to text
        #[arg(long)]
        no_whisper: bool,
        /// Take every default instead of asking
        #[arg(long)]
        yes: bool,
    },
    /// Manage access tokens
    Token {
        #[command(subcommand)]
        action: TokenAction,
    },
}

#[derive(Subcommand)]
enum TokenAction {
    /// Create a token and show its secret once
    Add {
        name: String,
        #[arg(long, value_enum, default_value_t = RoleArg::Device)]
        role: RoleArg,
    },
    /// List the tokens (never their secrets)
    List,
    /// Remove a token by id or name
    Revoke { token: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum RoleArg {
    /// Everything, including tokens, settings and installs
    Admin,
    /// Reads and writes workspaces: the UI, MCP and sync
    Device,
    /// Reads and searches; changes nothing
    Readonly,
}

#[derive(Subcommand)]
enum ToolAction {
    /// Show what is installed
    Status,
    /// Download the pinned release into Otake's data directory
    Install,
}

#[derive(Subcommand)]
enum WhisperAction {
    /// Show what is installed
    Status,
    /// Build whisper.cpp (when missing) and download a model
    Install {
        /// tiny, base, small, medium, large-v3-turbo-q5_0 or large-v3-turbo
        #[arg(long, default_value = whisper::DEFAULT_MODEL)]
        model: String,
    },
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn random_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

async fn shutdown_signal() {
    let interrupt = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut terminate =
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(signal) => signal,
                Err(_) => {
                    let _ = interrupt.await;
                    return;
                }
            };
        tokio::select! {
            _ = interrupt => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = interrupt.await;
    }
}

fn print_uteke(probe: &otake_uteke::install::UtekeProbe) {
    match (&probe.path, &probe.version) {
        (Some(path), version) => println!(
            "uteke-serve: {path} ({}), version {}",
            probe.source.unwrap_or("unknown"),
            version.as_deref().unwrap_or("unknown")
        ),
        (None, _) => println!("uteke-serve: not found"),
    }
    println!("required:    {} or newer", probe.min_version);
    println!("usable:      {}", if probe.ok { "yes" } else { "no" });
    if !probe.ok && probe.installable {
        println!(
            "install:     otake uteke install   (downloads uteke {})",
            probe.pinned_version
        );
    }
}

async fn print_whisper() {
    let probe = whisper::probe().await;
    match (&probe.binary, &probe.version) {
        (Some(path), Some(version)) => println!("whisper-cli: {path} (whisper.cpp {version})"),
        (Some(path), None) => println!("whisper-cli: {path}"),
        (None, _) if probe.missing_build_tools.is_empty() => {
            println!("whisper-cli: not installed (`otake whisper install` builds it)");
        }
        (None, _) => println!(
            "whisper-cli: not installed; building it needs {}",
            probe.missing_build_tools.join(", ")
        ),
    }
    let models = if probe.models.is_empty() {
        "none".to_owned()
    } else {
        probe.models.join(", ")
    };
    println!("models:      {models}");
    println!(
        "Silero VAD:  {}",
        if probe.vad {
            "installed"
        } else {
            "not installed"
        }
    );
}

async fn print_speakers() {
    let probe = diarize::probe().await;
    println!(
        "speaker recognition: {}",
        if probe.ready { "ready" } else { "not ready" }
    );
    println!("{}", probe.detail);
}

fn step(text: &str) {
    println!("{text}");
}

async fn tool_command(command: Command) -> Result<(), String> {
    let text = |e: otake_core::Error| e.to_string();
    match command {
        Command::Uteke { action } => {
            let probe = match action {
                ToolAction::Status => otake_uteke::install::probe("").await,
                ToolAction::Install => otake_uteke::install::install().await.map_err(text)?,
            };
            print_uteke(&probe);
        }
        Command::Whisper { action } => {
            if let WhisperAction::Install { model } = action {
                if whisper::probe().await.binary.is_none() {
                    whisper::install_binary(&step).await.map_err(text)?;
                }
                whisper::install_model(&model, &step).await.map_err(text)?;
            }
            print_whisper().await;
        }
        Command::Speakers { action } => {
            if matches!(action, ToolAction::Install) {
                diarize::install(&step).await.map_err(text)?;
            }
            print_speakers().await;
        }
        Command::Office { action } => {
            if matches!(action, ToolAction::Install) && soffice::binary().is_none() {
                soffice::install(&step).await.map_err(text)?;
            }
            let probe = soffice::probe().await;
            match (&probe.binary, &probe.starts) {
                (Some(path), Some(Ok(version))) => println!("{version} at {path}"),
                (Some(path), Some(Err(reason))) => {
                    println!("LibreOffice at {path} does not start: {reason}");
                }
                _ => println!("LibreOffice: not installed"),
            }
        }
        Command::Browser { action } => {
            let obscura = crate::browser::engine::BrowserSection::default();
            let found = crate::browser::engine::probe(&obscura).await;
            if matches!(action, ToolAction::Install) && found.path.is_none() {
                step("Downloading Obscura");
                crate::browser::engine::install().await.map_err(text)?;
            }
            let found = crate::browser::engine::probe(&obscura).await;
            match (&found.path, &found.version) {
                (Some(path), Some(version)) => println!("Obscura {version} at {path}"),
                (Some(path), None) => println!("Obscura at {path} does not start"),
                (None, _) if found.installable => println!("Obscura: not installed"),
                (None, _) => println!(
                    "Obscura: not installed, and it has no download for this machine. Use Chrome: Settings, Browser"
                ),
            }
        }
        _ => {}
    }
    Ok(())
}

fn token_command(config: &Path, action: TokenAction) -> Result<(), String> {
    let text = |e: otake_core::Error| e.to_string();
    let mut instance = Instance::load(config).map_err(text)?;
    match action {
        TokenAction::Add { name, role } => {
            let role = match role {
                RoleArg::Admin => Role::Admin,
                RoleArg::Device => Role::Device,
                RoleArg::Readonly => Role::ReadOnly,
            };
            let (entry, secret) = instance.add_token(&name, role, None).map_err(text)?;
            instance.save().map_err(text)?;
            println!("Token {} ({:?}, id {}):", entry.name, entry.role, entry.id);
            println!("{secret}");
            println!("It is shown this once: only its hash is stored. A running server accepts it after a restart.");
        }
        TokenAction::List => {
            let tokens = &instance.file().tokens;
            if tokens.is_empty() {
                println!("No tokens. `otake server token add <name> --role admin` creates one.");
            }
            for token in tokens {
                println!(
                    "{}  {:<8} {}{}",
                    token.id,
                    format!("{:?}", token.role).to_lowercase(),
                    token.name,
                    if token.last_used.is_some() {
                        ""
                    } else {
                        "  (never used)"
                    }
                );
            }
        }
        TokenAction::Revoke { token } => {
            let removed = instance.revoke_token(&token).map_err(text)?;
            instance.save().map_err(text)?;
            println!(
                "Removed the token {}. A running server stops accepting it after a restart.",
                removed.name
            );
        }
    }
    Ok(())
}

/// The registry of workspaces that belongs to an instance file: next to it.
fn store_for(config: &Path, name: &str) -> AppStore {
    AppStore::at(&config.with_file_name(name))
}

struct Listening {
    listener: tokio::net::TcpListener,
    url: String,
}

async fn listen(host: &str, port: Option<u16>, fall_back: bool) -> Result<Listening, String> {
    let wanted = port.unwrap_or(DEFAULT_PORT);
    let listener = match tokio::net::TcpListener::bind((host, wanted)).await {
        // A second Otake next to a running one: any free port will do.
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && port.is_none() && fall_back => {
            tokio::net::TcpListener::bind((host, 0)).await
        }
        bound => bound,
    }
    .map_err(|e| format!("cannot listen on {host}:{wanted}: {e}"))?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let shown_host = if is_loopback(host) { "127.0.0.1" } else { host };
    Ok(Listening {
        listener,
        url: format!("http://{shown_host}:{}", address.port()),
    })
}

async fn serve(cli: Cli, config: PathBuf, root: Option<PathBuf>) -> Result<(), String> {
    let text = |e: otake_core::Error| e.to_string();
    let instance = Instance::load(&config).map_err(text)?;
    let extra_token = cli
        .token
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    if !instance.has_admin() && extra_token.is_none() {
        return Err(format!(
            "`otake serve` needs credentials and {} has no admin token.\n\
             Run `otake server init` to set the server up (or `otake server token add <name> --role admin`), \
             or pass --token / OTAKE_TOKEN for this run.",
            config.display()
        ));
    }
    let stored = instance.file().server.clone();
    let root = root
        .or_else(|| (!stored.root.is_empty()).then(|| PathBuf::from(&stored.root)))
        .ok_or("`otake serve` needs the folder its workspaces live in: run `otake server init` or pass --root <DIR>")?;
    std::fs::create_dir_all(&root)
        .map_err(|e| format!("cannot use the workspace root {}: {e}", root.display()))?;
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let host = cli.host.unwrap_or(stored.host);
    let port = cli.port.unwrap_or(stored.port);

    let state = Arc::new(AppState::new(
        Mode::Server,
        Some(root.clone()),
        extra_token,
        instance,
        store_for(&config, "server.json"),
    ));
    for folder in &cli.workspace {
        state
            .open_folder(folder)
            .await
            .map_err(|e| format!("{}: {}", folder.display(), e.message()))?;
    }
    state.open_registered().await;

    let Listening { listener, url } = listen(&host, Some(port), false).await?;
    println!("Otake {VERSION} serving {url}");
    println!("Workspace root: {}", root.display());
    for workspace in state.workspaces().await {
        println!("Workspace: {} ({})", workspace.name, workspace.path);
    }
    println!(
        "API and UI: {url} with an access token (`Authorization: Bearer <token>`); MCP: {url}/mcp"
    );
    if !is_loopback(&host) {
        println!("Listening beyond this machine without TLS: put a TLS reverse proxy in front for use over a network you do not trust.");
    }

    let app = http::router(state.clone());
    // Mails members the summaries of what changed in their workspaces.
    let notifier = tokio::spawn(crate::members::notifier(state.clone()));
    // Syncs the workspaces that keep their files in a bucket, and sweeps upload sessions.
    let storage = tokio::spawn(crate::storage::worker(state.clone()));
    // Installs new releases by itself, when the admin turned that on.
    let updater = tokio::spawn(update::auto(state.clone()));
    let served = tokio::select! {
        result = async { axum::serve(listener, app).await } => result.map_err(|e| e.to_string()),
        () = shutdown_signal() => Ok(()),
        () = update::restart_requested() => Ok(()),
    };
    notifier.abort();
    storage.abort();
    updater.abort();
    // Stops the adapters' child processes.
    state.close_all().await;
    served
}

/// The desktop state: the user's instance file, a token for this run.
fn desktop_state(config: &Path, token: Option<String>) -> Result<(Arc<AppState>, String), String> {
    let instance = Instance::load(config).map_err(|e| e.to_string())?;
    let token = token
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(random_token);
    let state = Arc::new(AppState::new(
        Mode::Desktop,
        None,
        Some(token.clone()),
        instance,
        store_for(config, "app.json"),
    ));
    Ok((state, token))
}

fn open_window(launch: &str, browser: bool) -> Option<tokio::process::Child> {
    let window = if browser { None } else { window::open(launch) };
    if window.is_none() {
        if let Err(e) = open::that(launch) {
            tracing::warn!("could not open the browser: {e}");
        }
    }
    window
}

async fn desktop(cli: Cli, config: PathBuf) -> Result<(), String> {
    // One Otake per user: a second start opens a window on the running one.
    if let Some(running) = running::find(&config).await {
        for folder in &cli.workspace {
            running.open_folder(folder).await?;
        }
        println!("Otake is already running at {}", running.url);
        if !cli.no_open {
            let launch = format!("{}/?launch={}", running.url, running.launch_code().await?);
            if let Some(mut window) = open_window(&launch, cli.browser) {
                let _ = window.wait().await;
            }
        }
        return Ok(());
    }

    let host = cli.host.unwrap_or_else(|| "127.0.0.1".into());
    let (state, token) = desktop_state(&config, cli.token)?;
    for folder in &cli.workspace {
        state
            .open_folder(folder)
            .await
            .map_err(|e| format!("{}: {}", folder.display(), e.message()))?;
    }
    let Listening { listener, url } = listen(&host, cli.port, true).await?;
    let _running = running::announce(&config, &url, &token);
    // In the background: the window need not wait for every engine.
    tokio::spawn({
        let state = state.clone();
        async move { state.open_registered().await }
    });

    println!("Otake {VERSION} listening on {url}");
    println!("Open: {url}/?token={token}");
    let mut window = None;
    if !cli.no_open {
        // The address of the window is visible in the process list: it
        // carries a one-time code, not the token.
        let launch = format!("{url}/?launch={}", state.issue_launch_code());
        window = open_window(&launch, cli.browser);
    }
    // The app window is the app: closing it stops the server. In the default
    // browser there is no window of our own to follow.
    let window_closed = async {
        match window.as_mut() {
            Some(child) => {
                let _ = child.wait().await;
            }
            None => std::future::pending().await,
        }
    };

    let app = http::router(state.clone());
    let served = tokio::select! {
        result = async { axum::serve(listener, app).await } => result.map_err(|e| e.to_string()),
        () = shutdown_signal() => Ok(()),
        () = update::restart_requested() => Ok(()),
        () = window_closed => Ok(()),
    };
    state.close_all().await;
    served
}

/// The app as a native window finds it: where it answers, and the token that
/// opens it.
#[derive(Debug, Clone)]
pub struct Hosted {
    pub url: String,
    pub token: String,
    /// The folder of the instance's configuration: where a front end keeps
    /// what it remembers between runs.
    pub config_dir: PathBuf,
}

/// Be the app for a native window: start it, or find the Otake already
/// running on this machine, tell `ready` where it answers, and keep it up
/// until `closed` resolves.
pub async fn host(
    cli: Cli,
    ready: tokio::sync::oneshot::Sender<Hosted>,
    closed: impl Future<Output = ()>,
) -> Result<(), String> {
    let config = cli.config_path()?;
    let config_dir = config.parent().unwrap_or(Path::new(".")).to_owned();
    if let Some(running) = running::find(&config).await {
        for folder in &cli.workspace {
            running.open_folder(folder).await?;
        }
        let _ = ready.send(Hosted {
            url: running.url.clone(),
            token: running.token.clone(),
            config_dir,
        });
        closed.await;
        return Ok(());
    }

    let host = cli.host.unwrap_or_else(|| "127.0.0.1".into());
    let (state, token) = desktop_state(&config, cli.token)?;
    for folder in &cli.workspace {
        state
            .open_folder(folder)
            .await
            .map_err(|e| format!("{}: {}", folder.display(), e.message()))?;
    }
    let Listening { listener, url } = listen(&host, cli.port, true).await?;
    let _running = running::announce(&config, &url, &token);
    tokio::spawn({
        let state = state.clone();
        async move { state.open_registered().await }
    });
    let _ = ready.send(Hosted {
        url,
        token,
        config_dir,
    });

    let app = http::router(state.clone());
    let served = tokio::select! {
        result = async { axum::serve(listener, app).await } => result.map_err(|e| e.to_string()),
        () = shutdown_signal() => Ok(()),
        () = closed => Ok(()),
        () = update::restart_requested() => Ok(()),
    };
    state.close_all().await;
    served
}

/// `otake mcp`: bridge to a server, or to the Otake running on this machine,
/// or be that Otake for as long as the agent keeps the pipe open.
async fn mcp_stdio(
    cli: Cli,
    config: PathBuf,
    bridge: Option<(String, String)>,
) -> Result<(), String> {
    if let Some((url, token)) = bridge {
        return mcp::bridge_stdio(&url, &token).await;
    }
    if let Some(running) = running::find(&config).await {
        return mcp::bridge_stdio(&running.url, &running.token).await;
    }
    let (state, token) = desktop_state(&config, cli.token)?;
    // Reachable like the app, so that a window opened meanwhile joins this
    // process instead of opening the same workspaces a second time.
    let Listening { listener, url } = listen("127.0.0.1", cli.port, true).await?;
    let _running = running::announce(&config, &url, &token);
    tokio::spawn({
        let state = state.clone();
        async move { state.open_registered().await }
    });
    let app = http::router(state.clone());
    let served = tokio::select! {
        result = async { axum::serve(listener, app).await } => result.map_err(|e| e.to_string()),
        result = mcp::serve_stdio(state.clone(), url.clone()) => result,
        () = shutdown_signal() => Ok(()),
        () = update::restart_requested() => Ok(()),
    };
    state.close_all().await;
    served
}

impl Cli {
    /// The command line of this process.
    pub fn from_args() -> Cli {
        Cli::parse()
    }

    /// The instance configuration file this run uses.
    fn config_path(&self) -> Result<PathBuf, String> {
        match &self.config {
            Some(path) => Ok(path.clone()),
            None => Instance::default_path().map_err(|e| e.to_string()),
        }
    }

    /// Whether this run is the app with its window, not a command, a
    /// headless run or the browser.
    pub fn opens_app_window(&self) -> bool {
        self.command.is_none() && !self.no_open && !self.browser
    }

    /// Start logging as the command line asks. Standard output belongs to
    /// what the command prints, and to the protocol in `otake mcp`.
    pub fn init_logging(&self) {
        let level = if self.verbose {
            tracing::Level::DEBUG
        } else {
            tracing::Level::INFO
        };
        tracing_subscriber::fmt()
            .with_max_level(level)
            .with_target(false)
            .with_writer(std::io::stderr)
            .init();
    }
}

/// Run what the command line asks for, to its end.
pub async fn run(mut cli: Cli) -> Result<(), String> {
    let config = cli.config_path()?;
    match cli.command.take() {
        None => desktop(cli, config).await,
        Some(Command::Serve { root }) => serve(cli, config, root).await,
        Some(Command::Server { action }) => match action {
            ServerAction::Init {
                root,
                whisper_model,
                no_whisper,
                yes,
            } => {
                setup::server_init(setup::InitOptions {
                    config: Some(config),
                    root,
                    host: cli.host,
                    port: cli.port,
                    token: cli.token,
                    whisper_model,
                    no_whisper,
                    yes,
                })
                .await
            }
            ServerAction::Token { action } => token_command(&config, action),
        },
        Some(Command::Doctor) => setup::doctor().await,
        Some(Command::Update { check }) => update::command(check).await,
        Some(Command::Plugin { action }) => crate::plugins::command(&config, action).await,
        Some(Command::Mcp { url }) => {
            let bridge = match (url, cli.token.clone()) {
                (Some(url), Some(token)) => Some((url, token)),
                (Some(_), None) => {
                    return Err(
                        "`otake mcp --url` needs the server's token: --token or OTAKE_TOKEN".into(),
                    )
                }
                (None, _) => None,
            };
            mcp_stdio(cli, config, bridge).await
        }
        Some(command) => tool_command(command).await,
    }
}

/// On macOS a program started from Finder or by launchd gets the system's short `PATH`,
/// without the folders of Homebrew, where ffmpeg, ffprobe and cmake are. This adds those
/// folders after the ones already there. Call it first in `main`, before any thread starts:
/// it changes the environment of the process. Elsewhere it does nothing.
pub fn add_homebrew_to_path() {
    #[cfg(target_os = "macos")]
    {
        let current = std::env::var_os("PATH").unwrap_or_default();
        let mut folders: Vec<PathBuf> = std::env::split_paths(&current).collect();
        let before = folders.len();
        for folder in ["/opt/homebrew/bin", "/usr/local/bin"] {
            if !folders.iter().any(|known| known == Path::new(folder)) {
                folders.push(PathBuf::from(folder));
            }
        }
        if folders.len() > before {
            if let Ok(path) = std::env::join_paths(folders) {
                std::env::set_var("PATH", path);
            }
        }
    }
}

/// The `otake` program.
pub fn main() -> ExitCode {
    add_homebrew_to_path();
    let cli = Cli::from_args();
    cli.init_logging();
    let outcome = block_on(run(cli));
    report(outcome.and_then(|()| update::relaunch_if_requested()))
}

/// Run a future of the app to its end on a runtime of its own.
pub fn block_on<T>(future: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start: {e}"))?
        .block_on(future)
}

/// The exit code of a run, with its error on standard error.
pub fn report(outcome: Result<(), String>) -> ExitCode {
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("otake: {message}");
            ExitCode::FAILURE
        }
    }
}
