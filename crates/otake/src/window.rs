//! The desktop window: the UI in a Chromium-family browser's app mode (its
//! own window, no tabs or address bar) with a profile of its own, so the
//! browser process lives exactly as long as that window.

use std::path::PathBuf;
use std::process::Stdio;

use tokio::process::{Child, Command};

/// Browsers that understand `--app=<url>`, most common first.
const APP_BROWSERS: &[&str] = &[
    "google-chrome-stable",
    "google-chrome",
    "chromium",
    "chromium-browser",
    "brave-browser",
    "microsoft-edge-stable",
    "microsoft-edge",
    "vivaldi-stable",
];

/// The window class; the desktop entry's `StartupWMClass` names it so the
/// window gets Otake's icon and groups under its launcher.
const WINDOW_CLASS: &str = "otake";

/// `OTAKE_BROWSER` when set, else the first app-mode browser on `PATH`.
fn app_browser() -> Option<PathBuf> {
    if let Some(chosen) = std::env::var_os("OTAKE_BROWSER").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(chosen));
    }
    let path = std::env::var_os("PATH")?;
    let dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
    APP_BROWSERS
        .iter()
        .flat_map(|name| dirs.iter().map(move |dir| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

/// Opens `url` in an app window. `None` when no suitable browser is
/// installed or it does not start; the caller falls back to the default
/// browser. The returned process ends when the window is closed.
pub fn open(url: &str) -> Option<Child> {
    let browser = app_browser()?;
    let profile = dirs::data_dir()?.join("otake").join("window");
    let spawned = Command::new(&browser)
        .arg(format!("--app={url}"))
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(format!("--class={WINDOW_CLASS}"))
        .args([
            "--no-first-run",
            "--no-default-browser-check",
            "--window-size=1360,880",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match spawned {
        Ok(child) => Some(child),
        Err(e) => {
            tracing::warn!("could not start {}: {e}", browser.display());
            None
        }
    }
}
