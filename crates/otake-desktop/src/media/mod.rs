//! Playing what the media tabs show: audio and video, decoded by ffmpeg and
//! played through the system's sound output, with one clock for both; PDF
//! pages drawn by hayro.
//!
//! `player` is the model the views and the AI panel share; the rest are its
//! parts. `format` prints the times and sizes the views show, and `relay` is
//! how ffmpeg reads a file without the API's token in its command line.

pub mod clock;
pub mod decode;
pub mod download;
pub mod external;
pub mod format;
pub mod output;
pub mod pdf;
pub mod player;
pub mod probe;
pub mod relay;
pub mod source;
