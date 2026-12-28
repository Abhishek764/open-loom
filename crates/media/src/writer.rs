use std::path::Path;

use windows::core::HSTRING;
use windows::Win32::Media::MediaFoundation::*;

use crate::reader::startup;
use crate::{path_error, MediaError, Result};

const TICKS_PER_MS: f64 = 10_000.0;
const TICKS_PER_SECOND: u64 = 10_000_000;
/// AAC at 192 kbit/s.
const AAC_BYTES_PER_SECOND: u32 = 24_000;
/// 16-bit stereo.
const PCM_FRAME_BYTES: u32 = 4;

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

/// Encodes frames to an MP4 file with the hardware encoder.
///
/// Adding a frame waits while the encoder is behind, so frames never pile up in memory.
pub struct VideoWriter {
    sink: IMFSinkWriter,
    video: u32,
    audio: Option<u32>,
    width: u32,
    height: u32,
    frame_ticks: i64,
    sound_frames: u64,
}

// SAFETY: sink writers are free-threaded; `&mut self` keeps calls from overlapping.
unsafe impl Send for VideoWriter {}

/// Two 32-bit values in one attribute, the way Media Foundation stores sizes and ratios.
fn pair(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

fn video_type(o: &WriterOptions, format: &windows::core::GUID) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, format)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(o.width, o.height))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pair(o.fps.max(1), 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        Ok(t)
    }
}

fn sound_type(format: &windows::core::GUID, bytes_per_second: u32) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, format)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, crate::MIX_RATE)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_per_second)?;
        Ok(t)
    }
}

impl VideoWriter {
    pub fn create(path: &Path, o: WriterOptions) -> Result<VideoWriter> {
        if !o.width.is_multiple_of(2) || !o.height.is_multiple_of(2) || o.width == 0 || o.height == 0 {
            return Err(MediaError(format!(
                "video size must be even and non-zero, got {}x{}",
                o.width, o.height
            )));
        }
        startup();
        Self::open(path, &o).map_err(|e| path_error(path, e))
    }

    fn open(path: &Path, o: &WriterOptions) -> Result<VideoWriter> {
        let bitrate = o.bitrate.unwrap_or_else(|| suggested_bitrate(o.width, o.height, o.fps));
        unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 1)?;
            let attrs = attrs.ok_or_else(|| MediaError("no attributes".into()))?;
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            let sink = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attrs)?;

            let out = video_type(
                o,
                if o.hevc {
                    &MFVideoFormat_HEVC
                } else {
                    &MFVideoFormat_H264
                },
            )?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            if !o.hevc {
                out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            }
            let video = sink.AddStream(&out)?;
            let input = video_type(o, &MFVideoFormat_RGB32)?;
            // A positive stride means the top row comes first.
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, o.width * 4)?;
            sink.SetInputMediaType(video, &input, None)?;

            let audio = if o.audio {
                let stream = sink.AddStream(&sound_type(&MFAudioFormat_AAC, AAC_BYTES_PER_SECOND)?)?;
                let pcm = sound_type(&MFAudioFormat_PCM, crate::MIX_RATE * PCM_FRAME_BYTES)?;
                pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, PCM_FRAME_BYTES)?;
                sink.SetInputMediaType(stream, &pcm, None)?;
                Some(stream)
            } else {
                None
            };
            sink.BeginWriting()?;
            Ok(VideoWriter {
                sink,
                video,
                audio,
                width: o.width,
                height: o.height,
                frame_ticks: (TICKS_PER_SECOND / o.fps.max(1) as u64) as i64,
                sound_frames: 0,
            })
        }
    }

    /// Hand `len` bytes, filled in by `fill`, to a stream.
    fn write(&self, stream: u32, len: usize, at: i64, lasts: i64, fill: impl FnOnce(&mut [u8])) -> Result<()> {
        unsafe {
            let buffer = MFCreateMemoryBuffer(len as u32)?;
            let mut ptr: *mut u8 = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None)?;
            fill(std::slice::from_raw_parts_mut(ptr, len));
            buffer.Unlock()?;
            buffer.SetCurrentLength(len as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(at)?;
            sample.SetSampleDuration(lasts)?;
            self.sink.WriteSample(stream, &sample)?;
        }
        Ok(())
    }

    /// Check a frame's size, then write it row by row with `copy_row(from, to)`.
    fn push(&mut self, px: &[u8], stride: usize, t_ms: f64, copy_row: impl Fn(&[u8], &mut [u8])) -> Result<()> {
        let (row, h) = (self.width as usize * 4, self.height as usize);
        if stride < row || px.len() < stride * (h - 1) + row {
            return Err(MediaError(format!(
                "frame has {} bytes, expected {}",
                px.len(),
                row * h
            )));
        }
        let at = (t_ms * TICKS_PER_MS).round() as i64;
        self.write(self.video, row * h, at, self.frame_ticks, |out| {
            for (from, to) in px.chunks(stride).zip(out.chunks_mut(row)) {
                copy_row(&from[..row], to);
            }
        })
    }

    /// Add a frame (RGBA, top row first) shown from `t_ms`.
    pub fn push_rgba(&mut self, rgba: &[u8], t_ms: f64) -> Result<()> {
        self.push(rgba, self.width as usize * 4, t_ms, |from, to| {
            for (d, s) in to.as_chunks_mut::<4>().0.iter_mut().zip(from.as_chunks::<4>().0) {
                *d = [s[2], s[1], s[0], s[3]];
            }
        })
    }

    /// Add a frame (BGRA, top row first, `stride` bytes per row) shown from `t_ms`.
    pub fn push_bgra(&mut self, bgra: &[u8], stride: usize, t_ms: f64) -> Result<()> {
        self.push(bgra, stride, t_ms, |from, to| to.copy_from_slice(from))
    }

    /// Add sound: interleaved stereo at [`crate::MIX_RATE`], following on from the last call.
    pub fn push_audio(&mut self, stereo: &[f32]) -> Result<()> {
        let stream = self
            .audio
            .ok_or_else(|| MediaError("this video was opened without sound".into()))?;
        let ticks = |frames: u64| (frames * TICKS_PER_SECOND / crate::MIX_RATE as u64) as i64;
        let frames = stereo.len() as u64 / 2;
        if frames == 0 {
            return Ok(());
        }
        let at = ticks(self.sound_frames);
        let lasts = ticks(self.sound_frames + frames) - at;
        self.write(stream, frames as usize * PCM_FRAME_BYTES as usize, at, lasts, |out| {
            for (d, s) in out.as_chunks_mut::<2>().0.iter_mut().zip(stereo) {
                *d = ((s.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes();
            }
        })?;
        self.sound_frames += frames;
        Ok(())
    }

    /// Flush and close the file.
    pub fn finish(self) -> Result<()> {
        unsafe { self.sink.Finalize()? };
        Ok(())
    }
}
