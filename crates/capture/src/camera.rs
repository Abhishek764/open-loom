//! A live webcam: always previewing, and recording to MP4 on the recording clock when asked.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;

use openloom_media::camera::CameraReader;
use openloom_media::{VideoFrame, VideoWriter, WriterOptions};

use crate::ClockHandle;

/// A finished camera recording.
#[derive(Clone, Debug)]
pub struct CameraTrack {
    pub path: PathBuf,
    /// Recording-clock time of the first frame.
    pub start_ms: f64,
    /// Recording-clock time when recording stopped.
    pub end_ms: f64,
    pub frames: u64,
    pub width: u32,
    pub height: u32,
}

struct Take {
    writer: VideoWriter,
    clock: ClockHandle,
    path: PathBuf,
    start_ms: Option<f64>,
    frames: u64,
}

#[derive(Default)]
struct State {
    latest: Option<Arc<VideoFrame>>,
    take: Option<Take>,
    error: Option<String>,
}

/// An open camera. Dropping it releases the device.
pub struct CameraFeed {
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    size: (u32, u32),
    fps: u32,
}

impl CameraFeed {
    /// Open camera `id` (from `openloom_media::camera::cameras`) at about 720p, up to 60 fps.
    pub fn open(id: &str) -> Result<CameraFeed, String> {
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::channel::<Result<((u32, u32), u32), String>>();
        let id = id.to_string();
        let (st, sp) = (state.clone(), stop.clone());
        // Media Foundation objects stay on the thread that created them.
        let thread = std::thread::spawn(move || {
            let mut cam = match CameraReader::open(&id, 720, 60) {
                Ok(c) => c,
                Err(e) => {
                    let _ = ready_tx.send(Err(e.to_string()));
                    return;
                }
            };
            let fps = cam.fps().round().clamp(1.0, 120.0) as u32;
            let _ = ready_tx.send(Ok((cam.size(), fps)));
            while !sp.load(Ordering::Relaxed) {
                let frame = match cam.read() {
                    Ok(f) => Arc::new(f),
                    Err(e) => {
                        if let Ok(mut s) = st.lock() {
                            s.error = Some(e.to_string());
                        }
                        break;
                    }
                };
                let Ok(mut s) = st.lock() else { break };
                if let Some(take) = s.take.as_mut() {
                    if !take.clock.is_paused() {
                        let now = take.clock.now_ms();
                        let start = *take.start_ms.get_or_insert(now);
                        if take.writer.push_rgba(&frame.rgba, now - start).is_ok() {
                            take.frames += 1;
                        }
                    }
                }
                s.latest = Some(frame);
            }
        });
        let (size, fps) = ready_rx.recv().map_err(|_| "camera thread stopped".to_string())??;
        Ok(CameraFeed {
            state,
            stop,
            thread: Some(thread),
            size,
            fps,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Newest frame, for the live preview.
    pub fn latest(&self) -> Option<Arc<VideoFrame>> {
        self.state.lock().ok()?.latest.clone()
    }

    /// Why the camera stopped delivering frames, if it did.
    pub fn error(&self) -> Option<String> {
        self.state.lock().ok()?.error.clone()
    }

    pub fn start_recording(&self, path: &Path, clock: ClockHandle) -> Result<(), String> {
        let (w, h) = (self.size.0 & !1, self.size.1 & !1);
        let writer = VideoWriter::create(path, WriterOptions::new(w, h, self.fps)).map_err(|e| e.to_string())?;
        let mut s = self.state.lock().map_err(|_| "camera state poisoned")?;
        s.take = Some(Take {
            writer,
            clock,
            path: path.to_path_buf(),
            start_ms: None,
            frames: 0,
        });
        Ok(())
    }

    pub fn stop_recording(&self) -> Result<CameraTrack, String> {
        let take = self
            .state
            .lock()
            .map_err(|_| "camera state poisoned")?
            .take
            .take()
            .ok_or("the camera was not recording")?;
        let end_ms = take.clock.now_ms();
        take.writer.finish().map_err(|e| e.to_string())?;
        if take.frames == 0 {
            let _ = std::fs::remove_file(&take.path);
            return Err("the camera sent no frames".into());
        }
        Ok(CameraTrack {
            path: take.path,
            start_ms: take.start_ms.unwrap_or(0.0),
            end_ms,
            frames: take.frames,
            width: self.size.0 & !1,
            height: self.size.1 & !1,
        })
    }
}

impl Drop for CameraFeed {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
