//! The sound of this computer: the default output device, fed with the
//! samples a decoder hands over. The device counts the frames it has played,
//! which is the clock of a player with sound, so the picture follows what is
//! heard rather than what time it is.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

/// What the output shares with the thread that plays it.
pub struct Shared {
    /// Silent and not counting while set.
    paused: AtomicBool,
    /// The volume as `f32` bits, 0 when muted.
    gain: AtomicU32,
    /// Sample frames played since the output started.
    played: AtomicU64,
    /// The decoder ended and everything it sent was played.
    finished: AtomicBool,
}

/// The device the sound goes to, as the system describes it.
pub struct Format {
    device: cpal::Device,
    config: cpal::SupportedStreamConfig,
}

impl Format {
    pub fn rate(&self) -> u32 {
        self.config.sample_rate().0
    }

    pub fn channels(&self) -> u16 {
        self.config.channels()
    }
}

/// The default output device.
pub fn default_format() -> Result<Format, String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("Sound is unavailable: this computer has no sound output")?;
    let config = device
        .default_output_config()
        .map_err(|e| format!("Sound is unavailable: the sound output cannot play ({e})"))?;
    Ok(Format { device, config })
}

/// A running output: the device plays what the decoder sends, until it is
/// dropped.
pub struct Output {
    _stream: cpal::Stream,
    shared: Arc<Shared>,
    rate: u32,
}

impl Output {
    /// Start playing the blocks of `blocks` on `format`'s device, paused.
    pub fn start(format: &Format, blocks: Receiver<Vec<f32>>) -> Result<Output, String> {
        let shared = Arc::new(Shared {
            paused: AtomicBool::new(true),
            gain: AtomicU32::new(1f32.to_bits()),
            played: AtomicU64::new(0),
            finished: AtomicBool::new(false),
        });
        let config = format.config.config();
        let feed = Feed {
            blocks,
            current: Vec::new(),
            at: 0,
            channels: usize::from(config.channels.max(1)),
            shared: shared.clone(),
        };
        let stream = match format.config.sample_format() {
            SampleFormat::F32 => build::<f32>(&format.device, &config, feed)?,
            SampleFormat::I16 => build::<i16>(&format.device, &config, feed)?,
            other => {
                return Err(format!(
                    "Sound is unavailable: the sound output uses {other:?} samples"
                ))
            }
        };
        stream
            .play()
            .map_err(|e| format!("Sound is unavailable: {e}"))?;
        Ok(Output {
            _stream: stream,
            shared,
            rate: format.rate(),
        })
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn played(&self) -> u64 {
        self.shared.played.load(Relaxed)
    }

    pub fn finished(&self) -> bool {
        self.shared.finished.load(Relaxed)
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Relaxed);
    }

    pub fn set_gain(&self, gain: f32) {
        self.shared.gain.store(gain.to_bits(), Relaxed);
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut feed: Feed,
) -> Result<cpal::Stream, String> {
    device
        .build_output_stream(
            config,
            move |out: &mut [T], _: &cpal::OutputCallbackInfo| feed.fill(out),
            |e| tracing::warn!("the sound output failed: {e}"),
            None,
        )
        .map_err(|e| format!("Sound is unavailable: {e}"))
}

/// What the device's thread reads: the blocks the decoder sent, cut into
/// frames as the device asks for them.
struct Feed {
    blocks: Receiver<Vec<f32>>,
    /// Samples received and not yet played, from `at` on.
    current: Vec<f32>,
    at: usize,
    channels: usize,
    shared: Arc<Shared>,
}

impl Feed {
    fn fill<T: SizedSample + FromSample<f32>>(&mut self, out: &mut [T]) {
        let paused = self.shared.paused.load(Relaxed);
        let gain = f32::from_bits(self.shared.gain.load(Relaxed));
        for frame in out.chunks_mut(self.channels) {
            if paused || !self.ready() {
                frame.fill(T::EQUILIBRIUM);
                continue;
            }
            for (sample, value) in frame.iter_mut().zip(&self.current[self.at..]) {
                *sample = T::from_sample(value * gain);
            }
            self.at += self.channels;
            self.shared.played.fetch_add(1, Relaxed);
        }
    }

    /// Whether a whole frame of samples is waiting, taking blocks in as they
    /// come. Only an ended decoder with nothing left counts as finished.
    fn ready(&mut self) -> bool {
        while self.current.len() - self.at < self.channels {
            match self.blocks.try_recv() {
                Ok(block) => {
                    self.current.drain(..self.at);
                    self.at = 0;
                    self.current.extend(block);
                }
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => {
                    self.shared.finished.store(true, Relaxed);
                    return false;
                }
            }
        }
        true
    }
}
