//! Video reading and writing for Open Loom, on Windows Media Foundation.
//!
//! [`VideoReader`] decodes MP4 files (hardware decoders when available) into RGBA frames.
//! [`VideoWriter`] encodes RGBA frames into MP4 with the hardware H.264 encoder.

use std::path::Path;

pub mod camera;
mod mix;
mod reader;
mod writer;
mod yuv;

pub use mix::{levels, AudioInput, AudioMix, Soundtrack, MIX_RATE};
pub use reader::VideoReader;
pub use writer::{suggested_bitrate as writer_bitrate, VideoWriter, WriterOptions};

/// One decoded picture, top row first, 4 bytes per pixel (R, G, B, A).
#[derive(Clone)]
pub struct VideoFrame {
    /// Presentation time from the start of the file, in milliseconds.
    pub t_ms: f64,
    /// How long the frame stays on screen, in milliseconds.
    pub duration_ms: f64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug)]
pub struct MediaError(pub String);

impl std::fmt::Display for MediaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MediaError {}

impl From<windows::core::Error> for MediaError {
    fn from(e: windows::core::Error) -> Self {
        MediaError(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, MediaError>;

fn path_error(p: &Path, e: impl std::fmt::Display) -> MediaError {
    MediaError(format!("{}: {e}", p.display()))
}
