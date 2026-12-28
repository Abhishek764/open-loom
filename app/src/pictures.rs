//! Reads the pictures a frame is made of (screen, webcam, who is in the webcam) ahead of the
//! GPU. Decoding happens on its own thread, both for the preview and for the export.

use openloom_compositor::Compositor;
use openloom_core::project::{CameraBackground, CameraLayout, Project};
use openloom_matte::{Matte, Segmenter};
use openloom_media::{VideoFrame, VideoReader};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex};

/// A jump longer than this makes the person detector start afresh.
const JUMP_MS: f64 = 500.0;
/// Exported frames prepared ahead of the GPU.
const AHEAD: usize = 4;

/// The pictures that changed since the last frame; `None` means "same as before".
#[derive(Clone, Default)]
pub struct Update {
    screen: Option<Arc<VideoFrame>>,
    camera: Option<Arc<VideoFrame>>,
    matte: Option<Arc<Matte>>,
}

impl Update {
    /// Add newer changes on top of these.
    fn merge(&mut self, newer: Update) {
        self.screen = newer.screen.or(self.screen.take());
        self.camera = newer.camera.or(self.camera.take());
        self.matte = newer.matte.or(self.matte.take());
    }

    fn is_empty(&self) -> bool {
        self.screen.is_none() && self.camera.is_none() && self.matte.is_none()
    }

    pub fn apply(&self, c: &mut Compositor) {
        if let Some(f) = &self.screen {
            c.set_screen(f.width, f.height, &f.rgba);
        }
        if let Some(f) = &self.camera {
            c.set_camera(f.width, f.height, &f.rgba);
        }
        if let Some(m) = &self.matte {
            let side = openloom_matte::SIDE as u32;
            c.set_matte(side, side, &m.person);
            c.set_room(m.room.width, m.room.height, &m.room.rgba);
        }
    }
}

/// Which screen picture is showing.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    Image(usize),
    /// Clip index and the frame's time inside its file.
    Video(usize, f64),
}

/// Problems already met, so a broken file is reported once rather than on every frame.
#[derive(Default)]
struct Problems(Vec<String>);

impl Problems {
    fn add(&mut self, what: String) {
        if !self.0.contains(&what) {
            self.0.push(what);
        }
    }
}

/// Produces one kind of picture for one moment after another. Each source runs on a thread of
/// its own, so finding the person never holds up the screen recording.
trait Source: Default {
    fn at(&mut self, p: &Project, t: f64) -> Update;
    fn problems(&self) -> &[String];
}

#[derive(Default)]
struct ScreenSource {
    readers: Vec<Option<VideoReader>>,
    shown: Option<Shown>,
    problems: Problems,
}

impl Source for ScreenSource {
    fn at(&mut self, p: &Project, t: f64) -> Update {
        Update {
            screen: self.screen_at(p, t),
            ..Default::default()
        }
    }

    fn problems(&self) -> &[String] {
        &self.problems.0
    }
}

#[derive(Default)]
struct CameraSource {
    camera: Option<VideoReader>,
    camera_shown: Option<f64>,
    segmenter: Option<Segmenter>,
    matte_for: Option<f64>,
    problems: Problems,
}

impl Source for CameraSource {
    fn at(&mut self, p: &Project, t: f64) -> Update {
        let mut update = Update::default();
        if p.settings.camera.layout != CameraLayout::Hidden {
            self.camera_at(p, t, &mut update);
        }
        update
    }

    fn problems(&self) -> &[String] {
        &self.problems.0
    }
}

impl ScreenSource {
    fn screen_at(&mut self, p: &Project, t: f64) -> Option<Arc<VideoFrame>> {
        if p.screen.is_empty() {
            let image = p.image_at(t);
            if self.shown == Some(Shown::Image(image)) {
                return None;
            }
            self.shown = Some(Shown::Image(image));
            return decode(p.images.get(image)?);
        }
        let (clip, local) = p.clip_at(t)?;
        if self.readers.len() < p.screen.len() {
            self.readers.resize_with(p.screen.len(), || None);
        }
        if self.readers[clip].is_none() {
            match VideoReader::open(&p.clip_path(clip)?) {
                Ok(r) => self.readers[clip] = Some(r),
                Err(e) => {
                    self.problems.add(format!("The recording could not be read: {e}"));
                    return None;
                }
            }
        }
        let frame = match self.readers[clip].as_mut()?.frame_at(local) {
            Ok(f) => f?.clone(),
            Err(e) => {
                self.problems.add(format!("The recording could not be read: {e}"));
                return None;
            }
        };
        let key = Shown::Video(clip, frame.t_ms);
        if self.shown == Some(key) {
            return None;
        }
        self.shown = Some(key);
        Some(frame)
    }
}

impl CameraSource {
    fn camera_at(&mut self, p: &Project, t: f64, update: &mut Update) {
        let (Some(local), Some(path)) = (p.camera_time_at(t), p.camera_path()) else {
            return;
        };
        if self.camera.is_none() {
            match VideoReader::open(&path) {
                Ok(r) => self.camera = Some(r),
                Err(e) => return self.problems.add(format!("The camera video could not be read: {e}")),
            }
        }
        let frame = match self.camera.as_mut().map(|r| r.frame_at(local)) {
            Some(Ok(Some(f))) => f.clone(),
            Some(Err(e)) => return self.problems.add(format!("The camera video could not be read: {e}")),
            _ => return,
        };
        if self.camera_shown != Some(frame.t_ms) {
            self.camera_shown = Some(frame.t_ms);
            update.camera = Some(frame.clone());
        }
        if p.settings.camera.background != CameraBackground::Original && self.matte_for != Some(frame.t_ms) {
            update.matte = self.find_person(&frame);
        }
    }

    fn find_person(&mut self, frame: &VideoFrame) -> Option<Arc<Matte>> {
        if self.segmenter.is_none() {
            match Segmenter::new() {
                Ok(s) => self.segmenter = Some(s),
                Err(e) => {
                    self.problems.add(e.to_string());
                    return None;
                }
            }
        }
        let segmenter = self.segmenter.as_mut()?;
        if self.matte_for.is_none_or(|t| (frame.t_ms - t).abs() > JUMP_MS) {
            segmenter.reset();
        }
        self.matte_for = Some(frame.t_ms);
        match segmenter.find(frame.width, frame.height, &frame.rgba) {
            Ok(m) => Some(Arc::new(m)),
            Err(e) => {
                self.problems.add(e.to_string());
                None
            }
        }
    }
}

fn decode(bytes: &[u8]) -> Option<Arc<VideoFrame>> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(Arc::new(VideoFrame {
        t_ms: 0.0,
        duration_ms: 0.0,
        width,
        height,
        rgba: img.into_raw(),
    }))
}

type Prepared = mpsc::Receiver<Result<Update, String>>;

/// Frames for the export, decoded a few ahead of whoever draws them.
pub struct Stream {
    screen: Prepared,
    camera: Prepared,
}

impl Stream {
    pub fn new(p: Arc<Project>, times: impl Iterator<Item = f64> + Clone + Send + 'static) -> Stream {
        Stream {
            screen: prepare::<ScreenSource>(p.clone(), times.clone()),
            camera: prepare::<CameraSource>(p, times),
        }
    }

    /// The next frame's changes, or the reason the recording can't be read.
    pub fn next(&self) -> Result<Update, String> {
        let stopped = |_| "The recording could not be read".to_string();
        let mut update = self.screen.recv().map_err(stopped)??;
        update.merge(self.camera.recv().map_err(stopped)??);
        Ok(update)
    }
}

fn prepare<S: Source>(p: Arc<Project>, times: impl Iterator<Item = f64> + Send + 'static) -> Prepared {
    let (tx, rx) = mpsc::sync_channel(AHEAD);
    std::thread::spawn(move || {
        let mut source = S::default();
        for t in times {
            let update = source.at(&p, t);
            let item = match source.problems().first() {
                Some(e) => Err(e.clone()),
                None => Ok(update),
            };
            // The receiver goes away when the export is cancelled.
            if tx.send(item).is_err() {
                return;
            }
        }
    });
    rx
}

#[derive(Default)]
struct Mailbox {
    wanted: Option<(Arc<Project>, f64)>,
    ready: Update,
    problem: Option<String>,
    closed: bool,
}

/// One source working for the preview: always on the newest moment asked for, so a slow decode
/// drops pictures instead of holding up the cursor and the zoom.
struct Lane {
    mail: Arc<(Mutex<Mailbox>, Condvar)>,
}

impl Lane {
    fn new<S: Source>(wake: impl Fn() + Send + 'static) -> Lane {
        let mail = Arc::new((Mutex::new(Mailbox::default()), Condvar::new()));
        let shared = mail.clone();
        std::thread::spawn(move || {
            let mut source = S::default();
            while let Some((project, t)) = next_wanted(&shared) {
                let update = source.at(&project, t);
                let fresh = !update.is_empty();
                {
                    let mut m = lock(&shared.0);
                    m.ready.merge(update);
                    m.problem = source.problems().last().cloned();
                }
                if fresh {
                    wake();
                }
            }
        });
        Lane { mail }
    }

    fn want(&self, p: &Arc<Project>, t: f64) {
        lock(&self.mail.0).wanted = Some((p.clone(), t));
        self.mail.1.notify_one();
    }
}

impl Drop for Lane {
    fn drop(&mut self) {
        lock(&self.mail.0).closed = true;
        self.mail.1.notify_one();
    }
}

fn lock(m: &Mutex<Mailbox>) -> std::sync::MutexGuard<'_, Mailbox> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Wait for the next request; `None` once the preview is closed.
fn next_wanted((mailbox, signal): &(Mutex<Mailbox>, Condvar)) -> Option<(Arc<Project>, f64)> {
    let mut m = lock(mailbox);
    loop {
        if m.closed {
            return None;
        }
        if let Some(w) = m.wanted.take() {
            return Some(w);
        }
        m = signal.wait(m).unwrap_or_else(|e| e.into_inner());
    }
}

/// Decodes the pictures the preview needs.
pub struct Live {
    lanes: [Lane; 2],
}

impl Live {
    /// `wake` runs whenever new pictures are ready.
    pub fn new(wake: impl Fn() + Clone + Send + 'static) -> Live {
        Live {
            lanes: [Lane::new::<ScreenSource>(wake.clone()), Lane::new::<CameraSource>(wake)],
        }
    }

    /// Ask for the pictures at time `t`.
    pub fn want(&self, p: &Arc<Project>, t: f64) {
        self.lanes.iter().for_each(|l| l.want(p, t));
    }

    /// Pictures decoded since the last call, if any.
    pub fn take(&self) -> Option<Update> {
        let mut all = Update::default();
        for l in &self.lanes {
            all.merge(std::mem::take(&mut lock(&l.mail.0).ready));
        }
        (!all.is_empty()).then_some(all)
    }

    /// The latest reading problem, if any.
    pub fn problem(&self) -> Option<String> {
        self.lanes.iter().find_map(|l| lock(&l.mail.0).problem.clone())
    }
}

/// Load the picture shown behind the person, no larger than the GPU can hold.
pub fn load_backdrop(p: &Project, max_side: u32) -> Option<Result<image::RgbaImage, String>> {
    let CameraBackground::Image(file) = &p.settings.camera.background else {
        return None;
    };
    let path = p.folder.as_deref().unwrap_or(Path::new("")).join(PathBuf::from(file));
    Some(
        image::open(&path)
            .map(|img| {
                let side = max_side.min(3840);
                if img.width().max(img.height()) > side {
                    img.thumbnail(side, side).to_rgba8()
                } else {
                    img.to_rgba8()
                }
            })
            .map_err(|e| format!("Could not open the background picture: {e}")),
    )
}
