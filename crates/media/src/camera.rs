//! Webcam frames through Media Foundation.

use windows::core::PWSTR;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;

use crate::reader::{copy_frame, startup, STREAM};
use crate::{MediaError, Result, VideoFrame};

#[derive(Clone, Debug, PartialEq)]
pub struct CameraInfo {
    pub name: String,
    /// Stable device id used to open the camera.
    pub id: String,
}

unsafe fn string(a: &IMFActivate, key: &windows::core::GUID) -> Option<String> {
    let mut p = PWSTR::null();
    let mut len = 0u32;
    unsafe {
        a.GetAllocatedString(key, &mut p, &mut len).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

fn devices() -> Result<Vec<IMFActivate>> {
    startup();
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.ok_or_else(|| MediaError("no attributes".into()))?;
        attrs.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
        let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        MFEnumDeviceSources(&attrs, &mut list, &mut count)?;
        let mut out = Vec::new();
        if !list.is_null() {
            for i in 0..count as usize {
                if let Some(a) = std::ptr::read(list.add(i)) {
                    out.push(a);
                }
            }
            CoTaskMemFree(Some(list as *const _));
        }
        Ok(out)
    }
}

/// Cameras connected to this PC.
pub fn cameras() -> Vec<CameraInfo> {
    devices()
        .unwrap_or_default()
        .iter()
        .filter_map(|a| unsafe {
            Some(CameraInfo {
                name: string(a, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME).unwrap_or_else(|| "Camera".into()),
                id: string(a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK)?,
            })
        })
        .collect()
}

/// A live camera. Frames arrive as fast as the camera delivers them; read on its own thread.
pub struct CameraReader {
    reader: IMFSourceReader,
    source: IMFMediaSource,
    width: u32,
    height: u32,
    fps: f64,
}

impl CameraReader {
    /// Open camera `id`, picking the mode closest to `want_height` lines at `want_fps`.
    pub fn open(id: &str, want_height: u32, want_fps: u32) -> Result<CameraReader> {
        let activate = devices()?
            .into_iter()
            .find(|a| {
                unsafe { string(a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK) }.as_deref() == Some(id)
            })
            .ok_or_else(|| MediaError("that camera is no longer connected".into()))?;
        unsafe {
            let source: IMFMediaSource = activate.ActivateObject()?;
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 2)?;
            let attrs = attrs.ok_or_else(|| MediaError("no attributes".into()))?;
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            let reader = MFCreateSourceReaderFromMediaSource(&source, &attrs)?;

            // Choose the native mode closest to what was asked for.
            let mut best: Option<(i64, IMFMediaType)> = None;
            let mut i = 0;
            while let Ok(t) = reader.GetNativeMediaType(STREAM, i) {
                i += 1;
                let (Ok(size), Ok(rate)) = (t.GetUINT64(&MF_MT_FRAME_SIZE), t.GetUINT64(&MF_MT_FRAME_RATE)) else {
                    continue;
                };
                let h = size as u32 as i64;
                let fps = (rate >> 32) as f64 / (rate as u32).max(1) as f64;
                let score = (h - want_height as i64).abs() * 10 + ((fps - want_fps as f64).abs() * 50.0) as i64;
                if best.as_ref().is_none_or(|(s, _)| score < *s) {
                    best = Some((score, t));
                }
            }
            if let Some((_, t)) = &best {
                reader.SetCurrentMediaType(STREAM, None, t)?;
            }
            let fps = best
                .as_ref()
                .and_then(|(_, t)| t.GetUINT64(&MF_MT_FRAME_RATE).ok())
                .map(|r| (r >> 32) as f64 / (r as u32).max(1) as f64)
                .unwrap_or(30.0);
            let want = MFCreateMediaType()?;
            want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            reader.SetCurrentMediaType(STREAM, None, &want)?;
            let got = reader.GetCurrentMediaType(STREAM)?;
            let size = got.GetUINT64(&MF_MT_FRAME_SIZE)?;
            Ok(CameraReader {
                reader,
                source,
                width: (size >> 32) as u32,
                height: size as u32,
                fps,
            })
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn fps(&self) -> f64 {
        self.fps
    }

    /// Wait for the next frame. `t_ms` is the camera's own timestamp.
    pub fn read(&mut self) -> Result<VideoFrame> {
        loop {
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut sample: Option<IMFSample> = None;
            unsafe {
                self.reader
                    .ReadSample(STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
            }
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 || flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Err(MediaError("the camera stopped".into()));
            }
            if let Some(s) = sample {
                return copy_frame(&s, ts, (0, 0, self.width, self.height, self.width));
            }
        }
    }
}

impl Drop for CameraReader {
    fn drop(&mut self) {
        // Releases the camera so its light turns off straight away.
        unsafe {
            let _ = self.source.Shutdown();
        }
    }
}
