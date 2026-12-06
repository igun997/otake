//! The ffmpeg processes that decode a file from a point on: one for the
//! picture, one for the sound. Each is read on its own thread and hands what
//! it reads over a bounded channel, so a process whose output is not taken
//! waits instead of decoding ahead. Dropping a process kills it.

use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use image::RgbaImage;

use super::probe::VideoStream;
use super::source::{Source, Tools};

/// Pictures decoded ahead of the one on screen.
const PICTURES_AHEAD: usize = 3;
/// Sound blocks decoded ahead of the output.
const BLOCKS_AHEAD: usize = 48;
/// Sound is read in blocks of about this many bytes.
const BLOCK_BYTES: usize = 16 * 1024;
/// The longest side of a picture ffmpeg produces: larger ones are scaled
/// down, so that a 4K file does not cost a 4K copy per frame.
const MAX_WIDTH: u32 = 1280;
/// Pictures a second at most: more is not seen and costs decoding.
const MAX_FPS: f64 = 30.0;

/// A child process, killed when it is dropped.
pub struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        // It may have ended already; there is nothing to do about that.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// One picture of the file and its place in the picture stream.
pub struct Picture {
    pub index: u64,
    pub image: RgbaImage,
}

/// The pictures of a file from a point on, as ffmpeg decodes them.
pub struct Pictures {
    _process: Process,
    rx: Receiver<Picture>,
    pending: Option<Picture>,
    base: f64,
    fps: f64,
    done: bool,
}

impl Pictures {
    pub fn spawn(
        tools: &Tools,
        source: &Source,
        from: f64,
        stream: VideoStream,
    ) -> io::Result<Pictures> {
        let fps = output_rate(stream.fps);
        let (width, height) = output_size(stream.width, stream.height);
        let mut child = decoder(&tools.ffmpeg, source, from)
            .args(["-map", "0:V:0", "-an", "-sn", "-dn"])
            .arg("-vf")
            .arg(format!("fps={fps:.3},scale={width}:{height}"))
            .args(["-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1"])
            .stdout(Stdio::piped())
            .spawn()?;
        let stdout = take_stdout(&mut child)?;
        let (tx, rx) = mpsc::sync_channel(PICTURES_AHEAD);
        std::thread::Builder::new()
            .name("media-pictures".into())
            .spawn(move || read_pictures(stdout, width, height, tx))?;
        Ok(Pictures {
            _process: Process(child),
            rx,
            pending: None,
            base: from,
            fps,
            done: false,
        })
    }

    /// The newest picture due at `position`, when one came in since the last
    /// call. Pictures that are older than it are skipped.
    pub fn due(&mut self, position: f64) -> Option<Picture> {
        let due = super::clock::frame_due(position, self.base, self.fps);
        let mut shown = None;
        loop {
            let next = match self.pending.take() {
                Some(picture) => picture,
                None => match self.rx.try_recv() {
                    Ok(picture) => picture,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.done = true;
                        break;
                    }
                },
            };
            if next.index <= due {
                shown = Some(next);
            } else {
                self.pending = Some(next);
                break;
            }
        }
        shown
    }

    /// Every picture has been shown or skipped.
    pub fn done(&self) -> bool {
        self.done && self.pending.is_none()
    }
}

fn read_pictures(mut stdout: ChildStdout, width: u32, height: u32, tx: mpsc::SyncSender<Picture>) {
    let size = width as usize * height as usize * 4;
    let mut index = 0;
    loop {
        let mut bytes = vec![0u8; size];
        if stdout.read_exact(&mut bytes).is_err() {
            return;
        }
        let Some(image) = RgbaImage::from_raw(width, height, bytes) else {
            return;
        };
        if tx.send(Picture { index, image }).is_err() {
            return;
        }
        index += 1;
    }
}

/// The sound of a file from a point on, as blocks of interleaved samples.
pub struct Sound {
    _process: Process,
}

impl Sound {
    /// Decode the sound at `channels` and `rate`, which the output asks for.
    pub fn spawn(
        tools: &Tools,
        source: &Source,
        from: f64,
        channels: u16,
        rate: u32,
    ) -> io::Result<(Sound, Receiver<Vec<f32>>)> {
        let mut child = decoder(&tools.ffmpeg, source, from)
            .args(["-map", "0:a:0", "-vn", "-sn", "-dn"])
            .args(["-f", "f32le", "-ac"])
            .arg(channels.max(1).to_string())
            .arg("-ar")
            .arg(rate.to_string())
            .arg("pipe:1")
            .stdout(Stdio::piped())
            .spawn()?;
        let stdout = take_stdout(&mut child)?;
        let (tx, rx) = mpsc::sync_channel(BLOCKS_AHEAD);
        std::thread::Builder::new()
            .name("media-sound".into())
            .spawn(move || read_samples(stdout, tx))?;
        Ok((
            Sound {
                _process: Process(child),
            },
            rx,
        ))
    }
}

fn read_samples(mut stdout: ChildStdout, tx: mpsc::SyncSender<Vec<f32>>) {
    let mut buffer = vec![0u8; BLOCK_BYTES];
    // A sample split between two reads waits for the rest of its four bytes.
    let mut carry: Vec<u8> = Vec::new();
    loop {
        let read = match stdout.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(read) => read,
        };
        carry.extend_from_slice(&buffer[..read]);
        let whole = carry.len() / 4 * 4;
        let samples: Vec<f32> = carry[..whole]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect();
        carry.drain(..whole);
        if !samples.is_empty() && tx.send(samples).is_err() {
            return;
        }
    }
}

/// The base command of both decoders: the file from `from` seconds on.
fn decoder(ffmpeg: &Path, source: &Source, from: f64) -> Command {
    let mut command = Command::new(ffmpeg);
    command
        .args(["-v", "error", "-nostdin", "-headers"])
        .arg(source.headers())
        .arg("-ss")
        .arg(format!("{:.3}", from.max(0.0)))
        .arg("-i")
        .arg(source.url())
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn take_stdout(child: &mut Child) -> io::Result<ChildStdout> {
    child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("ffmpeg has no output"))
}

/// The pictures a second that are decoded: the file's own rate, at most
/// [`MAX_FPS`]. Files that do not say get the usual 25.
pub fn output_rate(fps: f64) -> f64 {
    if fps > 0.0 && fps.is_finite() {
        fps.min(MAX_FPS)
    } else {
        25.0
    }
}

/// The size pictures are decoded at: at most [`MAX_WIDTH`] wide, the aspect
/// kept, both sides even as the encoder needs.
pub fn output_size(width: u32, height: u32) -> (u32, u32) {
    let (width, height) = (width.max(2), height.max(2));
    let out_width = width.min(MAX_WIDTH) & !1;
    let scaled = f64::from(height) * f64::from(out_width) / f64::from(width);
    (out_width, (scaled.round() as u32 & !1).max(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_decoded_at_their_own_rate_up_to_thirty() {
        assert_eq!(output_rate(25.0), 25.0);
        assert_eq!(output_rate(60.0), 30.0);
        assert_eq!(output_rate(0.0), 25.0);
        assert_eq!(output_rate(f64::NAN), 25.0);
    }

    #[test]
    fn wide_pictures_are_scaled_to_the_limit_with_even_sides() {
        assert_eq!(output_size(640, 480), (640, 480));
        assert_eq!(output_size(3840, 2160), (1280, 720));
        assert_eq!(output_size(1001, 563), (1000, 562));
    }
}
