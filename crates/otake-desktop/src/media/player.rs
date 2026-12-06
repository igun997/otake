//! Audio and video played in the app: a model that the media view and the
//! AI panel share. It owns the decoders and the sound output, keeps one clock
//! for both, and hands the view the picture due now.
//!
//! Playing is driven by a timer task that runs while the file plays, or
//! while it waits for its first picture after a seek. Dropping the model
//! kills the decoders, so closing the tab stops ffmpeg.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{App, AppContext as _, AsyncApp, Context, Entity, RenderImage, Task, WeakEntity};
use image::Frame;

use super::clock::{has_ended, sound_position, Clock};
use super::decode::{Pictures, Sound};
use super::output::{self, Format, Output};
use super::probe::{self, Probe};
use super::source::{Source, Tools};

/// How often the view is redrawn while the file plays: a little faster than
/// a 60 Hz screen, so that a picture is never shown a frame late.
const TICK: Duration = Duration::from_millis(16);
/// How close to the end the clock may stop and still count as the end.
const END_SLACK: f64 = 0.1;

/// What the file is, once it is known.
pub enum Load {
    /// ffprobe is still reading the file.
    Loading,
    Ready,
    /// The file cannot be played; the reason is for the user.
    Failed(String),
}

/// The sound of the file: the device, the decoder behind it and where it
/// started.
struct Audio {
    output: Output,
    base: f64,
    _decoder: Sound,
}

pub struct Player {
    source: Source,
    tools: Option<Tools>,
    load: Load,
    probe: Option<Probe>,
    /// The device, found once when the file has sound.
    format: Option<Format>,
    /// Why there is no sound, when the file has some.
    sound_note: Option<String>,
    pictures: Option<Pictures>,
    audio: Option<Audio>,
    /// The wall clock, for a file without sound.
    clock: Clock,
    playing: bool,
    /// Play was pressed while the file was still being read.
    play_requested: bool,
    /// A picture is due after a seek, and has not come yet.
    awaiting_picture: bool,
    frame: Option<Arc<RenderImage>>,
    /// Pictures no longer shown, for the view to remove from the window.
    retired: Vec<Arc<RenderImage>>,
    volume: f32,
    muted: bool,
    ticker: Option<Task<()>>,
}

impl Player {
    /// Start reading the file behind `source`. It can be played once it is
    /// [`Load::Ready`].
    pub fn open(source: Source, cx: &mut App) -> Entity<Player> {
        cx.new(|cx| Player::new(source, cx))
    }

    fn new(source: Source, cx: &mut Context<Self>) -> Player {
        let mut player = Player {
            source: source.clone(),
            tools: None,
            load: Load::Loading,
            probe: None,
            format: None,
            sound_note: None,
            pictures: None,
            audio: None,
            clock: Clock::new(0.0),
            playing: false,
            play_requested: false,
            awaiting_picture: false,
            frame: None,
            retired: Vec::new(),
            volume: 1.0,
            muted: false,
            ticker: None,
        };
        match Tools::locate() {
            Err(reason) => player.load = Load::Failed(reason),
            Ok(tools) => {
                tracing::info!(target: "startup", stage = "opened", epoch_ms = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as u64));
                let ffprobe = tools.ffprobe.clone();
                player.tools = Some(tools);
                let reading = cx.background_spawn(async move { probe::probe(&ffprobe, &source) });
                cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                    let answer = reading.await;
                    this.update(cx, |player, cx| player.loaded(answer, cx)).ok();
                })
                .detach();
            }
        }
        player
    }

    fn loaded(&mut self, answer: Result<Probe, String>, cx: &mut Context<Self>) {
        match answer {
            Err(reason) => self.load = Load::Failed(reason),
            Ok(probe) => {
                self.load = Load::Ready;
                tracing::info!(target: "startup", stage = "probed", epoch_ms = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as u64));
                self.probe = Some(probe);
                if probe.audio {
                    match output::default_format() {
                        Ok(format) => self.format = Some(format),
                        Err(reason) => self.sound_note = Some(reason),
                    }
                }
                if let Err(reason) = self.restart(0.0, false) {
                    self.load = Load::Failed(reason);
                } else if self.awaiting_picture {
                    // The first picture is due at once; nothing else would bring it.
                    self.spawn_ticker(cx);
                }
                if std::mem::take(&mut self.play_requested) {
                    self.play(cx);
                }
            }
        }
        cx.notify();
    }

    // ----- what the view reads --------------------------------------------------

    pub fn load(&self) -> &Load {
        &self.load
    }

    /// Whether the file has a picture in motion.
    pub fn has_picture(&self) -> bool {
        self.probe.is_some_and(|probe| probe.video.is_some())
    }

    /// Seconds, when the file says how long it is.
    pub fn duration(&self) -> Option<f64> {
        self.probe.and_then(|probe| probe.duration)
    }

    /// Where playback is, in seconds.
    pub fn position(&self) -> f64 {
        let at = match &self.audio {
            Some(audio) => sound_position(audio.base, audio.output.played(), audio.output.rate()),
            None => self.clock.at(Instant::now()),
        };
        let at = at.max(0.0);
        match self.duration() {
            Some(duration) => at.min(duration),
            None => at,
        }
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// The picture to show now.
    pub fn frame(&self) -> Option<&Arc<RenderImage>> {
        self.frame.as_ref()
    }

    /// The pictures that left the screen since the last call, to be removed
    /// from the window.
    pub fn take_retired(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.retired)
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn muted(&self) -> bool {
        self.muted
    }

    /// Why there is no sound, when the file has sound that cannot be heard.
    pub fn sound_note(&self) -> Option<&str> {
        self.sound_note.as_deref()
    }

    // ----- what the user does ---------------------------------------------------

    /// Play from here, or from the start when the file has ended.
    pub fn play(&mut self, cx: &mut Context<Self>) {
        tracing::info!(target: "startup", stage = "play-call", ready = self.is_ready(), epoch_ms = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as u64));
        if matches!(self.load, Load::Loading) {
            self.play_requested = true;
            return;
        }
        if !self.is_ready() || self.playing {
            return;
        }
        if self.at_end() {
            self.seek(0.0, cx);
        }
        self.playing = true;
        self.clock.start(Instant::now());
        if let Some(audio) = &self.audio {
            audio.output.set_paused(false);
        }
        self.spawn_ticker(cx);
        cx.notify();
    }

    pub fn pause(&mut self, cx: &mut Context<Self>) {
        self.halt(cx);
        // The user stopped it: the timer ends with the next tick, which
        // finds the file no longer playing.
        self.ticker = None;
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.playing {
            self.pause(cx);
        } else {
            self.play(cx);
        }
    }

    /// Jump to `to` seconds, keeping the play state.
    pub fn seek(&mut self, to: f64, cx: &mut Context<Self>) {
        if !self.is_ready() {
            return;
        }
        let to = match self.duration() {
            Some(duration) => to.clamp(0.0, duration),
            None => to.max(0.0),
        };
        self.clock.seek(to, Instant::now());
        if let Err(reason) = self.restart(to, self.playing) {
            self.load = Load::Failed(reason);
        }
        if self.playing || self.awaiting_picture {
            self.spawn_ticker(cx);
        }
        cx.notify();
    }

    pub fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        self.volume = volume.clamp(0.0, 1.0);
        self.apply_gain();
        cx.notify();
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.muted = !self.muted;
        self.apply_gain();
        cx.notify();
    }

    // ----- the pipes ------------------------------------------------------------

    fn is_ready(&self) -> bool {
        matches!(self.load, Load::Ready)
    }

    /// Decoders and sound from `from` on. The old ones are killed by being
    /// replaced; the sound is paused unless `playing`.
    fn restart(&mut self, from: f64, playing: bool) -> Result<(), String> {
        let tools = self.tools.as_ref().ok_or("ffmpeg was not found")?;
        self.pictures = None;
        self.audio = None;
        if let Some(stream) = self.probe.and_then(|probe| probe.video) {
            let pictures = Pictures::spawn(tools, &self.source, from, stream)
                .map_err(|e| format!("ffmpeg could not start: {e}"))?;
            self.pictures = Some(pictures);
            self.awaiting_picture = true;
        } else {
            self.awaiting_picture = false;
        }
        if let Some(format) = &self.format {
            let (decoder, blocks) =
                Sound::spawn(tools, &self.source, from, format.channels(), format.rate())
                    .map_err(|e| format!("ffmpeg could not start: {e}"))?;
            match Output::start(format, blocks) {
                Ok(output) => {
                    output.set_paused(!playing);
                    tracing::info!(target: "startup", stage = "output", playing, epoch_ms = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as u64));
                    self.audio = Some(Audio {
                        output,
                        base: from,
                        _decoder: decoder,
                    });
                    self.apply_gain();
                }
                // A file still plays its picture when its sound cannot be heard.
                Err(reason) => self.sound_note = Some(reason),
            }
        }
        Ok(())
    }

    fn apply_gain(&self) {
        if let Some(audio) = &self.audio {
            let gain = if self.muted { 0.0 } else { self.volume };
            audio.output.set_gain(gain);
        }
    }

    /// Stop the clock and the sound at the current position.
    fn halt(&mut self, cx: &mut Context<Self>) {
        if !self.playing {
            return;
        }
        self.clock.stop(Instant::now());
        self.playing = false;
        if let Some(audio) = &self.audio {
            audio.output.set_paused(true);
        }
        cx.notify();
    }

    // ----- the timer ------------------------------------------------------------

    fn spawn_ticker(&mut self, cx: &mut Context<Self>) {
        self.ticker = Some(cx.spawn(
            async move |this: WeakEntity<Self>, cx: &mut AsyncApp| loop {
                cx.background_executor().timer(TICK).await;
                if !matches!(this.update(cx, |player, cx| player.tick(cx)), Ok(true)) {
                    break;
                }
            },
        ));
    }

    /// Take in the pictures that came in, and stop at the end. Returns
    /// whether the timer has to go on.
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_ready() {
            return false;
        }
        let position = self.position();
        tracing::info!(target: "startup", stage = "tick", playing = self.playing, position = self.position(), awaiting = self.awaiting_picture, has_audio = self.audio.is_some(), epoch_ms = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as u64));
        if let Some(pictures) = &mut self.pictures {
            if pictures.done() {
                self.awaiting_picture = false;
            }
            if let Some(picture) = pictures.due(position) {
                let frame = Frame::new(picture.image);
                let image = Arc::new(RenderImage::new(vec![frame]));
                if let Some(old) = self.frame.replace(image) {
                    self.retired.push(old);
                }
                self.awaiting_picture = false;
                cx.notify();
            }
        }
        if self.playing {
            let duration = self.duration().unwrap_or(f64::INFINITY);
            if has_ended(position, duration, self.streams_done()) {
                self.halt(cx);
                return false;
            }
            cx.notify();
        }
        self.playing || self.awaiting_picture
    }

    /// Whether the streams that exist have all run out: `None` when there is
    /// no stream at all.
    fn streams_done(&self) -> Option<bool> {
        let sound = self.audio.as_ref().map(|audio| audio.output.finished());
        let picture = self.pictures.as_ref().map(Pictures::done);
        match (sound, picture) {
            (None, None) => None,
            (sound, picture) => Some(sound.unwrap_or(true) && picture.unwrap_or(true)),
        }
    }

    /// Whether playback has run to the end: the length is reached, or the
    /// streams have run out, which can leave the clock a hair short of it.
    fn at_end(&self) -> bool {
        self.duration()
            .is_some_and(|duration| self.position() >= duration - END_SLACK)
            || self.streams_done() == Some(true)
    }
}
