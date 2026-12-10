//! Otake's native desktop app: the window on the app that `otake` hosts.
//!
//! Without a command it opens the window; with one (`serve`, `mcp`,
//! `doctor`, …) or with `--no-open` / `--browser` it is the `otake` command
//! line, so that one executable is all a desktop needs.

mod actions;
mod agent;
mod api;
mod app;
mod assets;
mod dialogs;
mod diff;
mod docs;
#[cfg(debug_assertions)]
mod gallery;
mod markdown;
mod media;
mod ops;
mod panels;
mod paths;
mod plugins;
mod prefs;
mod shell;
mod theme;
mod times;
mod ui;
mod updates;
mod views;
mod workspace;

use std::process::ExitCode;

use gpui_kit::prelude::*;
use gpui_kit::{px, size, App, AsyncApp, Bounds, TitlebarOptions, WindowBounds, WindowOptions};
use otake::cli::{self, Cli, Hosted};

use crate::app::Otake;
use crate::prefs::Prefs;
use crate::theme::Appearance;

fn open_window(cx: &mut App) {
    // `OTAKE_WINDOW=1440x900` sets the size: screenshots need a known one.
    let wanted = std::env::var("OTAKE_WINDOW").ok().and_then(|text| {
        let (width, height) = text.split_once('x')?;
        Some(size(px(width.parse().ok()?), px(height.parse().ok()?)))
    });
    let bounds = Bounds::centered(None, wanted.unwrap_or(size(px(1280.), px(820.))), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Otake".into()),
            ..Default::default()
        }),
        app_id: Some("otake".into()),
        window_min_size: Some(size(px(640.), px(420.))),
        ..Default::default()
    };
    #[cfg(debug_assertions)]
    if std::env::var_os("OTAKE_GALLERY").is_some() {
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| gallery::Gallery::new(window, cx))
        })
        .expect("the window opens");
        return;
    }
    gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| shell::Shell::new(window, cx))
    })
    .expect("the window opens");
    cx.activate(true);
}

/// Runs the window until it is closed. `stopped` resolves when the app behind it has ended
/// on its own (a signal to stop, as at logout or from `kill`): the window then goes too,
/// instead of staying open on an app that no longer answers.
fn run_window(
    hosted: Hosted,
    runtime: tokio::runtime::Handle,
    stopped: tokio::sync::oneshot::Receiver<()>,
) {
    let api = api::Api::new(&hosted.url, &hosted.token, runtime.clone());
    let prefs = Prefs::load(&hosted.config_dir);
    gpui_kit::application()
        .with_assets(assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            ui::init(cx);
            let appearance = Appearance::from_name(&prefs.appearance);
            cx.set_global(Otake { api, prefs });
            theme::init(appearance, cx);
            updates::init(cx, runtime);
            actions::bind_keys(cx);
            cx.on_action(|_: &actions::Quit, cx| cx.quit());
            cx.spawn(async move |cx: &mut AsyncApp| {
                if stopped.await.is_ok() {
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            open_window(cx);
        });
}

fn main() -> ExitCode {
    cli::add_homebrew_to_path();
    let cli = Cli::from_args();
    cli.init_logging();
    if !cli.opens_app_window() {
        return cli::report(cli::block_on(cli::run(cli)));
    }

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => return cli::report(Err(format!("cannot start: {e}"))),
    };
    let (ready, started) = tokio::sync::oneshot::channel();
    let (close, closed) = tokio::sync::oneshot::channel::<()>();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let hosting = runtime.spawn(async move {
        let outcome = cli::host(cli, ready, async move {
            let _ = closed.await;
        })
        .await;
        // Told only when someone still listens: the window, while it is open.
        let _ = stop.send(());
        outcome
    });
    let ended = |hosting: tokio::task::JoinHandle<Result<(), String>>| {
        runtime
            .block_on(hosting)
            .unwrap_or_else(|e| Err(format!("the app stopped unexpectedly: {e}")))
    };
    let Ok(hosted) = runtime.block_on(started) else {
        // It ended before it was up: its error says why.
        return cli::report(ended(hosting));
    };

    run_window(hosted, runtime.handle().clone(), stopped);

    // The window is gone: let the app stop its engines.
    let _ = close.send(());
    let outcome = ended(hosting);
    // A restart asked for starts the new program now that the workspaces are closed.
    cli::report(outcome.and_then(|()| otake::update::relaunch_if_requested()))
}
