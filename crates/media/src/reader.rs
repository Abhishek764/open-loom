use std::path::Path;
use std::sync::Arc;

use windows::core::{GUID, HSTRING};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use crate::yuv::YuvToRgb;
use crate::{path_error, MediaError, Result, VideoFrame};

const MF_VERSION: u32 = 0x0002_0070;
pub(crate) const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Seek instead of decoding forward when the wanted time is further ahead than this.
const FORWARD_DECODE_LIMIT_MS: f64 = 1000.0;
const CONVERT_THREADS: usize = 4;

/// The picture inside the decoded buffer: codecs pad frames to whole blocks (1080 rows are
/// stored as 1088), and the aperture says which part is real.
#[derive(Clone, Copy)]
struct Area {
    left: u32,
    top: u32,
    width: u32,
    height: u32,
    /// Size of the whole buffer, padding included.
    coded: (u32, u32),
}

fn visible_area(reader: &IMFSourceReader) -> Result<Area> {
    unsafe {
        let current = reader.GetCurrentMediaType(STREAM)?;
        let size = current.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (cw, ch) = ((size >> 32) as u32, size as u32);
        let native = reader.GetNativeMediaType(STREAM, 0).ok();
        for t in [Some(current), native].into_iter().flatten() {
            for key in [&MF_MT_MINIMUM_DISPLAY_APERTURE, &MF_MT_GEOMETRIC_APERTURE] {
                let mut area = MFVideoArea::default();
                let bytes = std::slice::from_raw_parts_mut(
                    &mut area as *mut MFVideoArea as *mut u8,
                    std::mem::size_of::<MFVideoArea>(),
                );
                if t.GetBlob(key, bytes, None).is_ok() && area.Area.cx > 0 && area.Area.cy > 0 {
                    let ox = (area.OffsetX.value.max(0) as u32).min(cw);
                    let oy = (area.OffsetY.value.max(0) as u32).min(ch);
                    let w = (area.Area.cx as u32).min(cw - ox);
                    let h = (area.Area.cy as u32).min(ch - oy);
                    return Ok(Area {
                        left: ox,
                        top: oy,
                        width: w,
                        height: h,
                        coded: (cw, ch),
                    });
                }
            }
        }
        Ok(Area {
            left: 0,
            top: 0,
            width: cw,
            height: ch,
            coded: (cw, ch),
        })
    }
}

pub(crate) fn startup() {
    // Each thread needs COM; a thread that already chose another mode keeps it, which is fine.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
    }
}

/// Decodes one video file. Not shared between threads: open one per thread.
pub struct VideoReader {
    reader: IMFSourceReader,
    area: Area,
    colours: YuvToRgb,
    duration_ms: f64,
    /// Most recent frame handed out by [`VideoReader::frame_at`].
    current: Option<Arc<VideoFrame>>,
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
            want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            reader
                .SetCurrentMediaType(STREAM, None, &want)
                .map_err(|e| path_error(path, e))?;
            reader.SetStreamSelection(STREAM, true)?;

            let area = visible_area(&reader)?;
            let colours = colour_formula(&reader, area.height)?;

            let pv = reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
            let ticks = u64::try_from(&pv).unwrap_or(0);
            Ok(VideoReader {
                reader,
                area,
                colours,
                duration_ms: ticks as f64 / 10_000.0,
                current: None,
                ended: false,
            })
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.area.width, self.area.height)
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
        let next = self.next_sample()?;
        next.map(|(sample, ts)| self.convert(&sample, ts)).transpose()
    }

    /// The next decoded picture, still in the video's own colour format, and its time.
    fn next_sample(&mut self) -> Result<Option<(IMFSample, i64)>> {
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
                self.area = visible_area(&self.reader)?;
                self.colours = colour_formula(&self.reader, self.area.height)?;
            }
            let Some(sample) = sample else { continue };
            return Ok(Some((sample, ts)));
        }
    }

    fn convert(&self, sample: &IMFSample, ts: i64) -> Result<VideoFrame> {
        let (w, h) = (self.area.width as usize, self.area.height as usize);
        let mut rgba = vec![0u8; w * h * 4];
        let duration = unsafe { sample.GetSampleDuration() }.unwrap_or(0);
        let buf = unsafe { sample.ConvertToContiguousBuffer()? };
        with_pixels(&buf, self.area.coded.0 as isize, |base, pitch, len| {
            let (left, top) = (self.area.left as usize & !1, self.area.top as usize & !1);
            let chroma = pitch * self.area.coded.1 as usize;
            let last_row = chroma + (top + h).div_ceil(2) * pitch;
            if left + w > pitch || last_row > len {
                return Err(MediaError("the decoded picture is smaller than expected".into()));
            }
            // SAFETY: the check above keeps both planes inside the locked buffer.
            let data = unsafe { std::slice::from_raw_parts(base, last_row) };
            let colours = self.colours;
            let convert = |first: usize, rows: &mut [u8]| {
                for (y, out) in (first + top..).zip(rows.chunks_exact_mut(w * 4)) {
                    let luma = y * pitch + left;
                    let uv = chroma + y / 2 * pitch + left;
                    let uv_len = w.next_multiple_of(2).min(pitch - left);
                    colours.row(&data[luma..luma + w], &data[uv..uv + uv_len], out);
                }
            };
            // Touching this much new memory takes as long as the maths, so share both out.
            let band = h.div_ceil(CONVERT_THREADS).max(1);
            std::thread::scope(|scope| {
                for (i, rows) in rgba.chunks_mut(band * w * 4).enumerate() {
                    let convert = &convert;
                    scope.spawn(move || convert(i * band, rows));
                }
            });
            Ok(())
        })?;
        Ok(VideoFrame {
            t_ms: ts as f64 / 10_000.0,
            duration_ms: duration as f64 / 10_000.0,
            width: self.area.width,
            height: self.area.height,
            rgba,
        })
    }

    /// The frame on screen at `t_ms`. Past the last frame, the last frame stays up.
    pub fn frame_at(&mut self, t_ms: f64) -> Result<Option<&Arc<VideoFrame>>> {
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
        // Frames that are passed over are never converted.
        let mut last = None;
        while let Some((sample, ts)) = self.next_sample()? {
            let duration = unsafe { sample.GetSampleDuration() }.unwrap_or(0);
            let end_ms = ts as f64 / 10_000.0 + (duration as f64 / 10_000.0).max(1.0);
            last = Some((sample, ts));
            if end_ms > t_ms {
                break;
            }
        }
        if let Some((sample, ts)) = last {
            self.current = Some(Arc::new(self.convert(&sample, ts)?));
        }
        Ok(self.current.as_ref())
    }
}

/// Which formula turns this video's brightness and colour values into RGB.
fn colour_formula(reader: &IMFSourceReader, height: u32) -> Result<YuvToRgb> {
    let t = unsafe { reader.GetCurrentMediaType(STREAM)? };
    let matrix = unsafe { t.GetUINT32(&MF_MT_YUV_MATRIX) }.ok().map(|m| m as i32);
    let range = unsafe { t.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE) }
        .ok()
        .map(|r| r as i32);
    let hd = match matrix {
        Some(m) if m == MFVideoTransferMatrix_BT709.0 => true,
        Some(m) if m == MFVideoTransferMatrix_BT601.0 => false,
        // Untagged video: high definition uses BT.709 by convention.
        _ => height >= 720,
    };
    Ok(YuvToRgb::new(hd, range == Some(MFNominalRange_0_255.0)))
}

/// Lock a buffer and hand over its first byte, bytes per row and length.
fn with_pixels(
    buf: &IMFMediaBuffer,
    packed_pitch: isize,
    read: impl FnOnce(*const u8, usize, usize) -> Result<()>,
) -> Result<()> {
    unsafe {
        if let Ok(b2) = windows::core::Interface::cast::<IMF2DBuffer2>(buf) {
            let (mut scan0, mut start) = (std::ptr::null_mut(), std::ptr::null_mut());
            let (mut pitch, mut len) = (0i32, 0u32);
            b2.Lock2DSize(MF2DBuffer_LockFlags_Read, &mut scan0, &mut pitch, &mut start, &mut len)?;
            let done = read(scan0, pitch.max(0) as usize, len as usize);
            b2.Unlock2D()?;
            return done;
        }
        let (mut start, mut len) = (std::ptr::null_mut(), 0u32);
        buf.Lock(&mut start, None, Some(&mut len))?;
        let done = read(start, packed_pitch as usize, len as usize);
        buf.Unlock()?;
        done
    }
}

/// Copy an RGB32 sample of `width` x `height` into an RGBA frame.
pub(crate) fn copy_frame(sample: &IMFSample, ts: i64, (width, height): (u32, u32)) -> Result<VideoFrame> {
    let row = width as usize * 4;
    let size = row * height as usize;
    let too_small = || MediaError("the camera picture is smaller than expected".into());
    let mut rgba = vec![0u8; size];
    let mut copy_rows = |base: *const u8, pitch: isize| {
        for (y, dst) in rgba.chunks_exact_mut(row.max(1)).enumerate() {
            // SAFETY: callers check that the locked buffer holds `height` rows of `row` bytes.
            let src = unsafe { std::slice::from_raw_parts(base.offset(y as isize * pitch), row) };
            for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
                *d = [s[2], s[1], s[0], 255];
            }
        }
    };
    let duration = unsafe {
        let buf = sample.ConvertToContiguousBuffer()?;
        if let Ok(b2) = windows::core::Interface::cast::<IMF2DBuffer>(&buf) {
            // The camera can change its picture size while running.
            if (b2.GetContiguousLength()? as usize) < size {
                return Err(too_small());
            }
            let mut scan0: *mut u8 = std::ptr::null_mut();
            let mut pitch = 0i32;
            b2.Lock2D(&mut scan0, &mut pitch)?;
            let fits = pitch.unsigned_abs() as usize >= row;
            if fits {
                copy_rows(scan0, pitch as isize);
            }
            b2.Unlock2D()?;
            if !fits {
                return Err(too_small());
            }
        } else {
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut len = 0u32;
            buf.Lock(&mut ptr, None, Some(&mut len))?;
            let fits = len as usize >= size;
            if fits {
                copy_rows(ptr, row as isize);
            }
            buf.Unlock()?;
            if !fits {
                return Err(too_small());
            }
        }
        sample.GetSampleDuration().unwrap_or(0)
    };
    Ok(VideoFrame {
        t_ms: ts as f64 / 10_000.0,
        duration_ms: duration as f64 / 10_000.0,
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Direct3D's number for 32-bit RGB.
    const X8R8G8B8: u32 = 22;

    fn sample(buffer: &IMFMediaBuffer) -> IMFSample {
        unsafe {
            let sample = MFCreateSample().unwrap();
            sample.AddBuffer(buffer).unwrap();
            sample
        }
    }

    /// A camera picture in one block of memory, where each byte is its own position.
    fn plain(bytes: u32) -> IMFSample {
        unsafe {
            let buffer = MFCreateMemoryBuffer(bytes).unwrap();
            let mut ptr = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None).unwrap();
            for i in 0..bytes as usize {
                ptr.add(i).write(i as u8);
            }
            buffer.Unlock().unwrap();
            buffer.SetCurrentLength(bytes).unwrap();
            sample(&buffer)
        }
    }

    fn rows(width: u32, height: u32) -> IMFSample {
        sample(&unsafe { MFCreate2DMediaBuffer(width, height, X8R8G8B8, false) }.unwrap())
    }

    #[test]
    fn a_camera_picture_becomes_rgba() {
        startup();
        let f = copy_frame(&plain(16), 20_000, (2, 2)).unwrap();
        assert_eq!((f.width, f.height, f.t_ms), (2, 2, 2.0));
        assert_eq!(f.rgba, [2, 1, 0, 255, 6, 5, 4, 255, 10, 9, 8, 255, 14, 13, 12, 255]);
        assert_eq!(copy_frame(&rows(64, 48), 0, (64, 48)).unwrap().rgba.len(), 64 * 48 * 4);
    }

    #[test]
    fn a_camera_picture_smaller_than_expected_is_an_error() {
        startup();
        assert!(copy_frame(&plain(16), 0, (2, 3)).is_err());
        assert!(copy_frame(&rows(64, 48), 0, (64, 96)).is_err(), "too few rows");
        assert!(copy_frame(&rows(64, 48), 0, (128, 24)).is_err(), "rows too short");
    }
}
