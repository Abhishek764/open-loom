use std::path::Path;

use windows_capture::encoder::{
    AudioSettingsBuilder, ContainerSettingsBuilder, VideoEncoder, VideoSettingsBuilder, VideoSettingsSubType,
};

use crate::{path_error, MediaError, Result};

#[derive(Clone, Debug)]
pub struct WriterOptions {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Bits per second; `None` picks one from size and frame rate.
    pub bitrate: Option<u32>,
    /// HEVC instead of H.264: smaller files, less widely playable.
    pub hevc: bool,
    /// Add an AAC sound track (48 kHz stereo) fed by [`VideoWriter::push_audio`].
    pub audio: bool,
}

impl WriterOptions {
    pub fn new(width: u32, height: u32, fps: u32) -> WriterOptions {
        WriterOptions {
            width,
            height,
            fps,
            bitrate: None,
            hevc: false,
            audio: false,
        }
    }
}

/// Bitrate that keeps edited screen video crisp: about 0.12 bit per pixel per frame.
pub fn suggested_bitrate(width: u32, height: u32, fps: u32) -> u32 {
    (width as f64 * height as f64 * fps.max(1) as f64 * 0.12).clamp(2_000_000.0, 120_000_000.0) as u32
}

/// Encodes RGBA frames to an MP4 file with the hardware encoder.
pub struct VideoWriter {
    encoder: Option<VideoEncoder>,
    width: u32,
    height: u32,
    scratch: Vec<u8>,
}

impl VideoWriter {
    pub fn create(path: &Path, o: WriterOptions) -> Result<VideoWriter> {
        if !o.width.is_multiple_of(2) || !o.height.is_multiple_of(2) || o.width == 0 || o.height == 0 {
            return Err(MediaError(format!(
                "video size must be even and non-zero, got {}x{}",
                o.width, o.height
            )));
        }
        let codec = if o.hevc {
            VideoSettingsSubType::HEVC
        } else {
            VideoSettingsSubType::H264
        };
        let bitrate = o.bitrate.unwrap_or_else(|| suggested_bitrate(o.width, o.height, o.fps));
        let encoder = VideoEncoder::new(
            VideoSettingsBuilder::new(o.width, o.height)
                .sub_type(codec)
                .frame_rate(o.fps)
                .bitrate(bitrate),
            AudioSettingsBuilder::new()
                .sample_rate(crate::MIX_RATE)
                .channel_count(2)
                .disabled(!o.audio),
            ContainerSettingsBuilder::default(),
            path,
        )
        .map_err(|e| path_error(path, e))?;
        Ok(VideoWriter {
            encoder: Some(encoder),
            width: o.width,
            height: o.height,
            scratch: Vec::new(),
        })
    }

    /// Add a frame (RGBA, top row first) shown from `t_ms`.
    pub fn push_rgba(&mut self, rgba: &[u8], t_ms: f64) -> Result<()> {
        let (w, h) = (self.width as usize, self.height as usize);
        if rgba.len() != w * h * 4 {
            return Err(MediaError(format!(
                "frame has {} bytes, expected {}",
                rgba.len(),
                w * h * 4
            )));
        }
        // The encoder takes BGRA with the bottom row first.
        self.scratch.resize(rgba.len(), 0);
        let row = w * 4;
        for y in 0..h {
            let src = &rgba[y * row..(y + 1) * row];
            let dst = &mut self.scratch[(h - 1 - y) * row..(h - y) * row];
            for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
                *d = [s[2], s[1], s[0], s[3]];
            }
        }
        let ticks = (t_ms * 10_000.0).round() as i64;
        let enc = self
            .encoder
            .as_mut()
            .ok_or_else(|| MediaError("writer already finished".into()))?;
        enc.send_frame_buffer(&self.scratch, ticks)
            .map_err(|e| MediaError(e.to_string()))
    }

    /// Add sound: interleaved stereo at [`crate::MIX_RATE`], following on from the last call.
    pub fn push_audio(&mut self, stereo: &[f32]) -> Result<()> {
        let mut bytes = Vec::with_capacity(stereo.len() * 2);
        for s in stereo {
            bytes.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes());
        }
        let enc = self
            .encoder
            .as_mut()
            .ok_or_else(|| MediaError("writer already finished".into()))?;
        enc.send_audio_buffer(&bytes, 0).map_err(|e| MediaError(e.to_string()))
    }

    /// Flush and close the file.
    pub fn finish(mut self) -> Result<()> {
        match self.encoder.take() {
            Some(enc) => enc.finish().map_err(|e| MediaError(e.to_string())),
            None => Ok(()),
        }
    }
}
