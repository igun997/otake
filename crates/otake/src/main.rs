//! Otake: an Obsidian-like knowledge base. One binary: the desktop app (a
//! local server plus the web UI in your browser) and the headless server.

mod assets;
mod http;
mod state;
mod window;

use std::net::IpAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use otake_core::app::AppStore;

use state::{AppState, VERSION};

const DEFAULT_PORT: u16 = 7878;

#[derive(Parser)]
#[command(
    name = "otake",
    version,
    about = "An Obsidian-like knowledge base over a pluggable knowledge engine"
)]
struct Cli {
    /// Vault folder to open at start
    #[arg(long, global = true, value_name = "FOLDER")]
    vault: Option<PathBuf>,
    /// Address to listen on
    #[arg(long, global = true, default_value = "127.0.0.1")]
    host: String,
    /// Port to listen on (0 picks a free one). Default: 7878; the desktop
    /// app takes a free one when 7878 is in use
    #[arg(long, global = true)]
    port: Option<u16>,
    /// Access token; a random one is generated and printed when not set
    #[arg(long, global = true, env = "OTAKE_TOKEN", hide_env_values = true)]
    token: Option<String>,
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
    /// Run headless for one vault: a knowledge base reachable over HTTP, no browser
    Serve {
        /// Let clients browse the server's folders and switch vaults
        #[arg(long)]
        allow_vault_switch: bool,
    },
    /// Manage the uteke knowledge engine Otake runs
    Uteke {
        #[command(subcommand)]
        action: UtekeAction,
    },
}

#[derive(Subcommand)]
enum UtekeAction {
    /// Show which uteke-serve Otake would use
    Status,
    /// Download the pinned uteke release into Otake's data directory
    Install,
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

fn print_probe(probe: &otake_uteke::install::UtekeProbe) {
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

async fn run(cli: Cli) -> Result<(), String> {
    let headless = match cli.command {
        Some(Command::Uteke { action }) => {
            let probe = match action {
                UtekeAction::Status => otake_uteke::install::probe("").await,
                UtekeAction::Install => otake_uteke::install::install()
                    .await
                    .map_err(|e| e.to_string())?,
            };
            print_probe(&probe);
            return Ok(());
        }
        Some(Command::Serve { allow_vault_switch }) => Some(allow_vault_switch),
        None => None,
    };
    if headless.is_some() && cli.vault.is_none() {
        return Err("`otake serve` needs --vault <FOLDER>".into());
    }

    let given = cli
        .token
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    let generated = given.is_none();
    let token = given.unwrap_or_else(random_token);
    let vault_locked = headless == Some(false);
    let store = AppStore::default_location().map_err(|e| e.to_string())?;
    let state = Arc::new(AppState::new(token.clone(), vault_locked, store));

    if let Some(path) = &cli.vault {
        state.open_path(path).await.map_err(|e| e.to_string())?;
    }

    let port = cli.port.unwrap_or(DEFAULT_PORT);
    let listener = match tokio::net::TcpListener::bind((cli.host.as_str(), port)).await {
        // A second desktop app next to a running one: any free port will do.
        Err(e)
            if e.kind() == std::io::ErrorKind::AddrInUse
                && cli.port.is_none()
                && headless.is_none() =>
        {
            tokio::net::TcpListener::bind((cli.host.as_str(), 0)).await
        }
        bound => bound,
    }
    .map_err(|e| format!("cannot listen on {}:{port}: {e}", cli.host))?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let shown_host = if is_loopback(&cli.host) {
        "127.0.0.1".to_string()
    } else {
        cli.host.clone()
    };
    let url = format!("http://{shown_host}:{}", address.port());

    println!("Otake {VERSION} listening on {url}");
    if let Some(vault) = state.vault_info().await {
        println!("Vault: {} ({})", vault.name, vault.path);
    }
    if headless.is_some() {
        if generated {
            println!("Access token (generated, valid until this server stops): {token}");
        }
        println!("API: send `Authorization: Bearer <token>`; UI: open {url} and enter the token");
        if !is_loopback(&cli.host) {
            println!("Listening beyond this machine without TLS: put a TLS reverse proxy in front for use over a network you do not trust.");
        }
    }
    let mut window = None;
    if headless.is_none() {
        println!("Open: {url}/?token={token}");
        if !cli.no_open {
            // The address of the window is visible in the process list: it
            // carries a one-time code, not the token.
            let launch = format!("{url}/?launch={}", state.issue_launch_code());
            if !cli.browser {
                window = window::open(&launch);
            }
            if window.is_none() {
                if let Err(e) = open::that(&launch) {
                    tracing::warn!("could not open the browser: {e}");
                }
            }
        }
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
        () = window_closed => Ok(()),
    };
    // Stops the adapter's child process.
    state.close_vault().await;
    served
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let level = if cli.verbose {
        tracing::Level::DEBUG
    } else {
        tracing::Level::INFO
    };
    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_target(false)
        .init();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("otake: {message}");
            ExitCode::FAILURE
        }
    }
}
