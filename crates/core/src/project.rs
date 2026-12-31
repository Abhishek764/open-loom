//! A recording plus every edit made to it.

use crate::cuts::Cut;
use crate::motion::{MotionPreset, SpringParams};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// One captured video frame: its time on the recording clock and which stored image it shows.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct FrameRef {
    pub t_ms: f64,
    pub image: usize,
}

/// A gap between mouse samples longer than this means the mouse was resting.
const MOUSE_REST_MS: f64 = 100.0;
/// Typical spacing of mouse samples during a move.
const MOUSE_SAMPLE_MS: f64 = 8.0;

/// Mouse position sample, normalised to the recorded area (0..1).
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct MouseSample {
    pub t_ms: f64,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Click {
    pub t_ms: f64,
    pub x: f32,
    pub y: f32,
    /// 0 left, 1 right, 2 middle.
    #[serde(default)]
    pub button: u8,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ZoomSegment {
    pub start_ms: f64,
    pub end_ms: f64,
    pub level: f32,
    pub enabled: bool,
    /// Manual zoom centre (normalised); None = follow the cursor (auto).
    pub manual: Option<(f32, f32)>,
}

/// One recorded video file and where it sits on the recording clock.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VideoClip {
    /// File name inside the project folder.
    pub file: String,
    pub start_ms: f64,
    pub end_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioKind {
    Microphone,
    System,
}

/// One recorded sound file and where it sits on the recording clock.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioClip {
    /// File name inside the project folder.
    pub file: String,
    pub kind: AudioKind,
    pub start_ms: f64,
    pub end_ms: f64,
    pub gain: f32,
    pub muted: bool,
}

/// Background music. It runs on the finished video's clock, so cuts never make it skip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Music {
    /// File name inside the project folder.
    pub file: String,
    /// What it was composed from, so it can be made again when the video's length changes.
    pub mood: String,
    pub seed: u64,
    pub gain: f32,
    pub muted: bool,
}

/// Part of the video that was asked for, as shares of the video size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Crop {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClickEffect {
    None,
    Default,
    Ripple,
    Ring,
    Diffusion,
    Spotlight,
    Firework,
}

impl ClickEffect {
    pub const ALL: [ClickEffect; 7] = [
        ClickEffect::None,
        ClickEffect::Default,
        ClickEffect::Ripple,
        ClickEffect::Ring,
        ClickEffect::Diffusion,
        ClickEffect::Spotlight,
        ClickEffect::Firework,
    ];
    pub fn label(self) -> &'static str {
        match self {
            ClickEffect::None => "None",
            ClickEffect::Default => "Default",
            ClickEffect::Ripple => "Ripple",
            ClickEffect::Ring => "Ring",
            ClickEffect::Diffusion => "Diffusion",
            ClickEffect::Spotlight => "Spotlight",
            ClickEffect::Firework => "Firework",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Background {
    Gradient(usize),
    Solid(usize),
}

/// How the camera shares the picture with the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraLayout {
    Hidden,
    /// A small shape floating over the screen.
    Bubble,
    /// The camera fills the canvas and the screen is hidden.
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraShape {
    Circle,
    Rounded,
    Square,
}

/// What shows behind the person.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CameraBackground {
    /// The room as filmed.
    Original,
    Blur,
    /// Nothing: the person stands directly on the video.
    Remove,
    Gradient(usize),
    Solid(usize),
    /// Picture file inside the project folder. A full path only while the project has no folder.
    Image(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraSettings {
    pub layout: CameraLayout,
    pub shape: CameraShape,
    /// Bubble height, as a share of the shorter canvas side.
    pub size: f32,
    /// Bubble centre on the canvas (0..1).
    pub x: f32,
    pub y: f32,
    pub mirror: bool,
    /// Shadow strength, 0..100.
    pub shadow: f32,
    pub background: CameraBackground,
    /// Strength of [`CameraBackground::Blur`], 0..1.
    pub blur: f32,
}

impl Default for CameraSettings {
    fn default() -> Self {
        CameraSettings {
            layout: CameraLayout::Bubble,
            shape: CameraShape::Circle,
            size: 0.28,
            x: 0.12,
            y: 0.8,
            mirror: true,
            shadow: 50.0,
            background: CameraBackground::Original,
            blur: 0.6,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // Canvas
    pub background: Background,
    pub ratio: usize,
    /// Space around the recording, as a share of the shorter canvas side.
    pub padding: f32,
    pub inset: f32,
    /// Corner radius, as a share of the shorter recording side.
    pub roundness: f32,
    /// Shadow strength, 0..100.
    pub shadow: f32,
    pub blur: f32,
    // Cursor
    pub cursor_enabled: bool,
    pub cursor_size: f32,
    pub click_effect: ClickEffect,
    pub smooth_cursor: bool,
    /// 0 = follows the mouse closely, 1 = very smooth and floaty.
    pub cursor_smoothness: f32,
    pub hide_idle_cursor: bool,
    pub idle_hide_s: f32,
    // Motion
    pub cursor_motion: MotionPreset,
    pub cursor_spring: SpringParams,
    pub zoom_motion: MotionPreset,
    pub zoom_spring: SpringParams,
    pub motion_blur: bool,
    pub camera: CameraSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            background: Background::Gradient(0),
            ratio: 0,
            padding: 0.06,
            inset: 0.0,
            roundness: 0.03,
            shadow: 40.0,
            blur: 0.0,
            cursor_enabled: true,
            cursor_size: 2.5,
            click_effect: ClickEffect::Ripple,
            smooth_cursor: true,
            cursor_smoothness: 0.5,
            hide_idle_cursor: false,
            idle_hide_s: 2.5,
            cursor_motion: MotionPreset::Snappy,
            cursor_spring: SpringParams {
                response: 0.32,
                damping_ratio: 0.9,
            },
            zoom_motion: MotionPreset::Smooth,
            zoom_spring: SpringParams {
                response: 0.6,
                damping_ratio: 0.95,
            },
            motion_blur: false,
            camera: CameraSettings::default(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    /// Size of the stored images in pixels.
    pub width: u32,
    pub height: u32,
    pub frames: Vec<FrameRef>,
    pub mouse: Vec<MouseSample>,
    pub clicks: Vec<Click>,
    pub zooms: Vec<ZoomSegment>,
    pub trim_start: f64,
    pub trim_end: f64,
    /// Stretches the finished video skips.
    #[serde(default)]
    pub cuts: Vec<Cut>,
    pub settings: Settings,
    /// Screen video, one clip per stretch between pauses.
    #[serde(default)]
    pub screen: Vec<VideoClip>,
    /// Area of the screen video to show; None shows all of it.
    #[serde(default)]
    pub crop: Option<Crop>,
    /// Microphone and system sound tracks.
    #[serde(default)]
    pub audio: Vec<AudioClip>,
    #[serde(default)]
    pub music: Option<Music>,
    /// Webcam video. One file for the whole recording: it stops while paused, like the clock.
    #[serde(default)]
    pub camera: Option<VideoClip>,
    /// JPEG bytes, one per distinct picture.
    #[serde(skip)]
    pub images: Vec<Vec<u8>>,
    #[serde(skip)]
    pub folder: Option<PathBuf>,
}

impl Project {
    /// A project with no recorded data yet.
    pub fn empty(name: impl Into<String>, width: u32, height: u32) -> Project {
        Project {
            name: name.into(),
            width,
            height,
            frames: Vec::new(),
            mouse: Vec::new(),
            clicks: Vec::new(),
            zooms: Vec::new(),
            trim_start: 0.0,
            trim_end: 0.0,
            cuts: Vec::new(),
            settings: Settings::default(),
            screen: Vec::new(),
            crop: None,
            audio: Vec::new(),
            music: None,
            camera: None,
            images: Vec::new(),
            folder: None,
        }
    }

    pub fn duration(&self) -> f64 {
        let last_frame = self.frames.last().map(|f| f.t_ms).unwrap_or(0.0);
        let last_mouse = self.mouse.last().map(|m| m.t_ms).unwrap_or(0.0);
        let last_clip = self.screen.last().map(|c| c.end_ms).unwrap_or(0.0);
        let camera = self.camera.as_ref().map(|c| c.end_ms).unwrap_or(0.0);
        last_frame.max(last_mouse).max(last_clip).max(camera).max(1.0)
    }

    /// Time inside the camera file at recording time `t`; `None` without a camera.
    pub fn camera_time_at(&self, t: f64) -> Option<f64> {
        let c = self.camera.as_ref()?;
        Some((t.min(c.end_ms) - c.start_ms).max(0.0))
    }

    /// Full path of the camera video, once the project has a folder.
    pub fn camera_path(&self) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join(&self.camera.as_ref()?.file))
    }

    /// Which screen clip shows at recording time `t`, and the time inside that clip's file.
    /// Before the first clip its first frame shows; after the last, its final frame stays up.
    pub fn clip_at(&self, t: f64) -> Option<(usize, f64)> {
        let first = self.screen.first()?;
        if t <= first.start_ms {
            return Some((0, 0.0));
        }
        let i = self.screen.partition_point(|c| c.start_ms <= t) - 1;
        let c = &self.screen[i];
        Some((i, t.min(c.end_ms) - c.start_ms))
    }

    /// Full path of audio track `i`, once the project has a folder.
    pub fn audio_path(&self, i: usize) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join(&self.audio.get(i)?.file))
    }

    /// Full path of the music, once the project has a folder.
    pub fn music_path(&self) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join(&self.music.as_ref()?.file))
    }

    /// Full path of screen clip `i`, once the project has a folder.
    pub fn clip_path(&self, i: usize) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join(&self.screen.get(i)?.file))
    }

    /// Index into `images` shown at time t.
    pub fn image_at(&self, t: f64) -> usize {
        if self.frames.is_empty() {
            return 0;
        }
        let idx = self.frames.partition_point(|f| f.t_ms <= t);
        self.frames[idx.saturating_sub(1)].image
    }

    pub fn raw_mouse_at(&self, t: f64) -> (f32, f32) {
        let m = &self.mouse;
        if m.is_empty() {
            return (0.5, 0.5);
        }
        let i = m.partition_point(|s| s.t_ms <= t);
        if i == 0 {
            return (m[0].x, m[0].y);
        }
        if i >= m.len() {
            let l = m[m.len() - 1];
            return (l.x, l.y);
        }
        let a = m[i - 1];
        let b = m[i];
        // Samples only arrive while the mouse moves, so a long gap means it was resting at `a`.
        let from = if b.t_ms - a.t_ms > MOUSE_REST_MS {
            b.t_ms - MOUSE_SAMPLE_MS
        } else {
            a.t_ms
        };
        let k = ((t - from) / (b.t_ms - from).max(1e-6)).max(0.0) as f32;
        (a.x + (b.x - a.x) * k, a.y + (b.y - a.y) * k)
    }

    pub fn save(&self, folder: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(folder)?;
        let json = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(folder.join("project.json"), json)?;
        if self.images.is_empty() {
            return Ok(());
        }
        // frames.bin: [count u32][len u32, bytes]...
        let mut bin = Vec::new();
        bin.extend_from_slice(&(self.images.len() as u32).to_le_bytes());
        for img in &self.images {
            bin.extend_from_slice(&(img.len() as u32).to_le_bytes());
            bin.extend_from_slice(img);
        }
        std::fs::write(folder.join("frames.bin"), bin)
    }

    /// Every file the project names. Loaded projects only name files in their own folder.
    fn files(&self) -> impl Iterator<Item = &str> {
        let backdrop = match &self.settings.camera.background {
            CameraBackground::Image(file) => Some(file),
            _ => None,
        };
        let clips = self.screen.iter().chain(&self.camera).map(|c| &c.file);
        let sound = self.audio.iter().map(|a| &a.file);
        let music = self.music.iter().map(|m| &m.file);
        clips.chain(sound).chain(music).chain(backdrop).map(String::as_str)
    }

    /// Fails when the project names a file outside `folder`: projects can come from other people,
    /// and exporting writes to the music file.
    pub fn load(folder: &Path) -> std::io::Result<Project> {
        let json = std::fs::read(folder.join("project.json"))?;
        let mut p: Project = serde_json::from_slice(&json).map_err(std::io::Error::other)?;
        if let Some(file) = p.files().find(|f| !is_plain_file_name(f)) {
            let why = format!("the recording uses a file outside its folder: {file:?}");
            return Err(std::io::Error::other(why));
        }
        p.folder = Some(folder.to_path_buf());
        let bin_path = folder.join("frames.bin");
        if !bin_path.exists() {
            return Ok(p);
        }
        let bin = std::fs::read(bin_path)?;
        let rd = |o: usize| -> std::io::Result<u32> {
            bin.get(o..o + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .ok_or_else(|| std::io::Error::other("frames.bin truncated"))
        };
        let n = rd(0)? as usize;
        let mut off = 4;
        for _ in 0..n {
            let len = rd(off)? as usize;
            off += 4;
            let bytes = bin
                .get(off..off + len)
                .ok_or_else(|| std::io::Error::other("frames.bin truncated"))?;
            p.images.push(bytes.to_vec());
            off += len;
        }
        Ok(p)
    }
}

fn is_plain_file_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\\', ':'])
}

/// Where recordings are kept.
/// Projects live under %LOCALAPPDATA%, not Videos: Windows' Controlled Folder Access
/// blocks unsigned apps from writing to Videos. `OPENLOOM_PROJECTS` overrides the place.
pub fn projects_root() -> PathBuf {
    if let Some(dir) = std::env::var_os("OPENLOOM_PROJECTS") {
        return PathBuf::from(dir);
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Open Loom").join("Projects")
}

/// Make a folder for a new project in `root`. Never hands out one that already exists.
pub fn new_folder(root: &Path, name: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(root)?;
    let mut folder = root.join(name);
    let mut copy = 1;
    loop {
        match std::fs::create_dir(&folder) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                copy += 1;
                folder = root.join(format!("{name} ({copy})"));
            }
            result => return result.map(|()| folder),
        }
    }
}

pub fn list_projects() -> Vec<(String, PathBuf, std::time::SystemTime)> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(projects_root()) {
        for e in rd.flatten() {
            let p = e.path();
            if p.join("project.json").exists() {
                let t = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                out.push((e.file_name().to_string_lossy().to_string(), p, t));
            }
        }
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.2));
    out
}

/// Auto-zoom: one segment per burst of clicks.
/// Clicks closer than 3 s join one segment, which starts 0.6 s before the first
/// click and ends 1.5 s after the last; segments closer than 0.5 s merge.
pub fn auto_zooms(clicks: &[Click], duration: f64, level: f32) -> Vec<ZoomSegment> {
    const JOIN_GAP_MS: f64 = 3000.0;
    const LEAD_IN_MS: f64 = 600.0;
    const HOLD_MS: f64 = 1500.0;
    const MERGE_GAP_MS: f64 = 500.0;
    const MIN_LEN_MS: f64 = 1500.0;
    let mut segs: Vec<ZoomSegment> = Vec::new();
    let mut i = 0;
    while i < clicks.len() {
        let first = clicks[i].t_ms;
        let mut last = first;
        let mut j = i + 1;
        while j < clicks.len() && clicks[j].t_ms - last < JOIN_GAP_MS {
            last = clicks[j].t_ms;
            j += 1;
        }
        let start = (first - LEAD_IN_MS).max(0.0);
        let mut end = (last + HOLD_MS).min(duration);
        if end - start < MIN_LEN_MS {
            end = (start + MIN_LEN_MS).min(duration);
        }
        if let Some(prev) = segs.last_mut() {
            if start - prev.end_ms < MERGE_GAP_MS {
                prev.end_ms = end;
                i = j;
                continue;
            }
        }
        if end > start {
            segs.push(ZoomSegment {
                start_ms: start,
                end_ms: end,
                level,
                enabled: true,
                manual: None,
            });
        }
        i = j;
    }
    segs
}
