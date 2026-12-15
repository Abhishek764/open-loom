use std::path::Path;

use windows::core::{GUID, HSTRING};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use crate::{path_error, MediaError, Result, VideoFrame};

const MF_VERSION: u32 = 0x0002_0070;
const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Seek instead of decoding forward when the wanted time is further ahead than this.
const FORWARD_DECODE_LIMIT_MS: f64 = 1000.0;

fn startup() {
    // Each thread needs COM; a thread that already chose another mode keeps it, which is fine.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
    }
}

/// Decodes one video file. Not shared between threads: open one per thread.
pub struct VideoReader {
    reader: IMFSourceReader,
    width: u32,
    height: u32,
    duration_ms: f64,
    /// Most recent frame handed out by [`VideoReader::frame_at`].
    current: Option<VideoFrame>,
    ended: bool,
}

impl VideoReader {
    pub fn open(path: &Path) -> Result<VideoReader> {
        startup();
        unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 2)?;
            let attrs = attrs.ok_or_else(|| MediaError("no attributes".into()))?;
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            let url = HSTRING::from(path.as_os_str());
            let reader = MFCreateSourceReaderFromURL(&url, &attrs).map_err(|e| path_error(path, e))?;

            let want = MFCreateMediaType()?;
            want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            reader
                .SetCurrentMediaType(STREAM, None, &want)
                .map_err(|e| path_error(path, e))?;
            reader.SetStreamSelection(STREAM, true)?;

            let got = reader.GetCurrentMediaType(STREAM)?;
            let size = got.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (width, height) = ((size >> 32) as u32, size as u32);

            let pv = reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
            let ticks = u64::try_from(&pv).unwrap_or(0);
            Ok(VideoReader {
                reader,
                width,
                height,
                duration_ms: ticks as f64 / 10_000.0,
                current: None,
                ended: false,
            })
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn duration_ms(&self) -> f64 {
        self.duration_ms
    }

    /// Jump so the next [`VideoReader::next_frame`] starts at or before `t_ms`.
    pub fn seek(&mut self, t_ms: f64) -> Result<()> {
        let pos = PROPVARIANT::from((t_ms.max(0.0) * 10_000.0) as i64);
        unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &pos)? };
        self.current = None;
        self.ended = false;
        Ok(())
    }

    /// Decode the next frame in file order; `None` at the end.
    pub fn next_frame(&mut self) -> Result<Option<VideoFrame>> {
        if self.ended {
            return Ok(None);
        }
        loop {
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut sample: Option<IMFSample> = None;
            unsafe {
                self.reader
                    .ReadSample(STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                self.ended = true;
                return Ok(None);
            }
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                let got = unsafe { self.reader.GetCurrentMediaType(STREAM)? };
                let size = unsafe { got.GetUINT64(&MF_MT_FRAME_SIZE)? };
                (self.width, self.height) = ((size >> 32) as u32, size as u32);
            }
            let Some(sample) = sample else { continue };
            return Ok(Some(self.convert(&sample, ts)?));
        }
    }

    fn convert(&self, sample: &IMFSample, ts: i64) -> Result<VideoFrame> {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut rgba = vec![0u8; w * h * 4];
        unsafe {
            let duration = sample.GetSampleDuration().unwrap_or(0);
            let buf = sample.ConvertToContiguousBuffer()?;
            let mut copy_rows = |base: *const u8, pitch: isize| {
                for y in 0..h {
                    let src = std::slice::from_raw_parts(base.offset(y as isize * pitch), w * 4);
                    let dst = &mut rgba[y * w * 4..(y + 1) * w * 4];
                    for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
                        *d = [s[2], s[1], s[0], 255];
                    }
                }
            };
            if let Ok(b2) = windows::core::Interface::cast::<IMF2DBuffer>(&buf) {
                let mut scan0: *mut u8 = std::ptr::null_mut();
                let mut pitch = 0i32;
                b2.Lock2D(&mut scan0, &mut pitch)?;
                copy_rows(scan0, pitch as isize);
                b2.Unlock2D()?;
            } else {
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut len = 0u32;
                buf.Lock(&mut ptr, None, Some(&mut len))?;
                if (len as usize) >= w * h * 4 {
                    copy_rows(ptr, (w * 4) as isize);
                }
                buf.Unlock()?;
            }
            Ok(VideoFrame {
                t_ms: ts as f64 / 10_000.0,
                duration_ms: duration as f64 / 10_000.0,
                width: self.width,
                height: self.height,
                rgba,
            })
        }
    }

    /// The frame on screen at `t_ms`. Past the last frame, the last frame stays up.
    pub fn frame_at(&mut self, t_ms: f64) -> Result<Option<&VideoFrame>> {
        let state = self.current.as_ref().map(|f| {
            let showing = t_ms >= f.t_ms && (t_ms < f.t_ms + f.duration_ms.max(1.0) || self.ended);
            let ahead = t_ms >= f.t_ms && t_ms - f.t_ms < FORWARD_DECODE_LIMIT_MS;
            (showing, ahead)
        });
        match state {
            Some((true, _)) => return Ok(self.current.as_ref()),
            Some((false, true)) => {}
            _ => self.seek(t_ms)?,
        }
        loop {
            match self.next_frame()? {
                Some(f) => {
                    let done = f.t_ms + f.duration_ms.max(1.0) > t_ms;
                    self.current = Some(f);
                    if done {
                        break;
                    }
                }
                None => break,
            }
        }
        Ok(self.current.as_ref())
    }
}
