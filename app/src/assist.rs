//! The tools an AI assistant edits recordings with: `look`, `edit` and `export`.
//!
//! Answers are short plain text to save tokens. Times are seconds in the recording, before cuts.

use crate::export::{self, Format, Job, Options, Quality};
use crate::mcp::{Answer, Tools};
use openloom_compositor::{canvas_rgb, GRADIENTS, RATIOS, SOLIDS};
use openloom_core::cuts::{find_idle, Cut, Sound};
use openloom_core::project::{
    auto_zooms, list_projects, projects_root, AudioKind, Background, CameraBackground, CameraLayout, ClickEffect,
    Music, Project, ZoomSegment,
};
use openloom_music::Mood;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const MUSIC_FILE: &str = "music.wav";
const MUSIC_VOLUME: f32 = 1.0;
const AUTO_ZOOM: f32 = 1.8;
const LEVEL_STEP_MS: f64 = 50.0;
/// Longest a call waits for an export. Some assistants give up on a tool after a minute.
const EXPORT_WAIT: Duration = Duration::from_secs(40);
const MOST_LISTED: usize = 30;
const PICTURE_COLUMNS: usize = 3;
const PICTURE_HEIGHT: u32 = 180;
const MOST_PICTURES: usize = 12;

#[derive(Default)]
pub struct Editor {
    exporting: Option<(PathBuf, Options, Job)>,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Look {
    recording: Option<String>,
    pictures: usize,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Edit {
    recording: Option<String>,
    auto: bool,
    trim: Option<Choice<(f64, f64)>>,
    cuts: Option<Choice<Vec<(f64, f64)>>>,
    zooms: Option<Choice<Vec<Zoom>>>,
    music: Option<String>,
    volume: Option<f32>,
    seed: Option<u64>,
    style: Option<Style>,
    export: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Choice<T> {
    Word(Word),
    Exactly(T),
}

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Word {
    Auto,
    None,
}

/// `[start, end, level]`, or with a fixed centre `[start, end, level, x, y]`.
#[derive(Deserialize)]
#[serde(untagged)]
enum Zoom {
    Follow(f64, f64, f32),
    Fixed(f64, f64, f32, f32, f32),
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Style {
    background: Option<String>,
    ratio: Option<String>,
    padding: Option<f32>,
    roundness: Option<f32>,
    shadow: Option<f32>,
    cursor_size: Option<f32>,
    clicks: Option<String>,
    motion_blur: Option<bool>,
    camera: Option<String>,
    camera_size: Option<f32>,
    camera_at: Option<(f32, f32)>,
    camera_background: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Export {
    recording: Option<String>,
    height: Option<u32>,
    fps: Option<u32>,
    gif: bool,
}

impl Tools for Editor {
    fn list(&self) -> Value {
        let recording = json!({"type": "string", "description": "Name; newest if omitted"});
        let choice = |d: &str| json!({"description": d});
        json!([
            {
                "name": "look",
                "description": "Describe an Open Loom screen recording: length, clicks, speech, idle time, current edits. Seconds throughout. pictures adds that many frames as one image.",
                "annotations": {"readOnlyHint": true},
                "inputSchema": {"type": "object", "properties": {
                    "recording": recording,
                    "pictures": {"type": "integer", "maximum": MOST_PICTURES}
                }}
            },
            {
                "name": "edit",
                "description": "Edit a recording. {auto:true,export:true} does everything: trims and cuts idle time, zooms on clicks, composes music that ducks under speech, renders. Other fields override auto; without auto only given fields change.",
                "inputSchema": {"type": "object", "properties": {
                    "recording": recording,
                    "auto": {"type": "boolean"},
                    "trim": choice("[start,end], \"auto\" or \"none\""),
                    "cuts": choice("Parts to remove [[start,end],..], \"auto\" or \"none\""),
                    "zooms": choice("[[start,end,level],..] follows the cursor, add x,y (0-1) to fix the centre; \"auto\" or \"none\""),
                    "music": {"enum": ["calm", "focus", "upbeat", "cinematic", "none"]},
                    "volume": {"type": "number", "description": "Music, 0-2"},
                    "seed": {"type": "integer", "description": "Another seed, another tune"},
                    "style": {"type": "object", "description": "background: Ocean Dusk Mint Sunrise Lagoon Lemon Candy Night Violet Ember or a listed #hex; ratio: Auto 16:9 1:1 4:3 9:16; padding 0-0.2; roundness 0-0.15; shadow 0-100; cursor_size 1-8; clicks: None Default Ripple Ring Diffusion Spotlight Firework; motion_blur; camera: Hidden Bubble Full; camera_size 0.1-1; camera_at [x,y]; camera_background: Original Blur Remove or a background"},
                    "export": {"type": "boolean"}
                }}
            },
            {
                "name": "export",
                "description": "Render the video. If it answers with a percentage, call again to keep waiting.",
                "inputSchema": {"type": "object", "properties": {
                    "recording": recording,
                    "height": {"enum": [360, 480, 720, 1080, 1440, 2160]},
                    "fps": {"enum": [24, 30, 60, 120]},
                    "gif": {"type": "boolean"}
                }}
            }
        ])
    }

    fn has(&self, name: &str) -> bool {
        matches!(name, "look" | "edit" | "export")
    }

    fn call(&mut self, name: &str, arguments: Value) -> Result<Answer, String> {
        match name {
            "look" => look(read(arguments)?),
            "edit" => self.edit(read(arguments)?),
            _ => self.export(read(arguments)?),
        }
    }
}

fn read<T: serde::de::DeserializeOwned>(arguments: Value) -> Result<T, String> {
    serde_json::from_value(arguments).map_err(|e| format!("Bad arguments: {e}"))
}

/// Open a recording by name, or the newest one.
fn open(name: Option<&str>) -> Result<Project, String> {
    let all = list_projects();
    let folder = match name {
        // Matching against the list keeps names like "../elsewhere" out.
        Some(name) => all.iter().find(|r| r.0 == name),
        None => all.first(),
    }
    .map(|r| r.1.clone())
    .ok_or_else(|| match name {
        Some(name) => format!("No recording named {name:?}. {}", others(&all, None)),
        None => format!("No recordings yet in {}", projects_root().display()),
    })?;
    let mut p = Project::load(&folder).map_err(|e| format!("Could not open {}: {e}", folder.display()))?;
    p.folder = Some(folder);
    Ok(p)
}

type Listed = (String, PathBuf, std::time::SystemTime);

fn others(all: &[Listed], but: Option<&str>) -> String {
    const MOST: usize = 5;
    let names: Vec<&str> = all.iter().map(|r| r.0.as_str()).filter(|n| Some(*n) != but).collect();
    let more = names.len().saturating_sub(MOST);
    let shown = names[..names.len() - more].join("; ");
    match (names.is_empty(), more) {
        (true, _) => "No others.".into(),
        (_, 0) => format!("Others: {shown}"),
        _ => format!("Others: {shown}; and {more} older"),
    }
}

/// The folder name, which `open` looks recordings up by.
fn name_of(p: &Project) -> String {
    let folder = p.folder.as_deref().and_then(|f| f.file_name());
    folder.map_or_else(|| p.name.clone(), |n| n.to_string_lossy().into_owned())
}

/// Loudness of every recorded track that can be read.
fn sounds(p: &Project, kind: Option<AudioKind>) -> Vec<Sound> {
    let wanted = p
        .audio
        .iter()
        .enumerate()
        .filter(|(_, a)| !a.muted && kind.is_none_or(|k| a.kind == k));
    wanted
        .filter_map(|(i, a)| {
            let levels = openloom_media::levels(&p.audio_path(i)?, LEVEL_STEP_MS).ok()?;
            // Tracks can start later than the recording.
            let before = (a.start_ms.max(0.0) / LEVEL_STEP_MS).round() as usize;
            Some(Sound {
                step_ms: LEVEL_STEP_MS,
                levels: std::iter::repeat_n(0.0, before).chain(levels).collect(),
            })
        })
        .collect()
}

fn seconds(ms: f64) -> String {
    let text = format!("{:.1}", ms / 1000.0);
    text.strip_suffix(".0").map(str::to_string).unwrap_or(text)
}

fn spans(list: impl Iterator<Item = (f64, f64)>) -> String {
    listed(list.map(|(a, b)| format!("{}-{}", seconds(a), seconds(b))))
}

fn listed(items: impl Iterator<Item = String>) -> String {
    let all: Vec<String> = items.collect();
    match all.len() {
        0 => "none".into(),
        n if n > MOST_LISTED => format!("{} (+{} more)", all[..MOST_LISTED].join(" "), n - MOST_LISTED),
        _ => all.join(" "),
    }
}

fn look(ask: Look) -> Result<Answer, String> {
    let p = open(ask.recording.as_deref())?;
    let name = name_of(&p);
    // Join speech across short pauses.
    let mut speech: Vec<(f64, f64)> = Vec::new();
    for (a, b) in sounds(&p, Some(AudioKind::Microphone)).iter().flat_map(Sound::loud) {
        const BREATH_MS: f64 = 700.0;
        match speech.last_mut() {
            Some(last) if a - last.1 < BREATH_MS => last.1 = b,
            _ => speech.push((a, b)),
        }
    }
    let whole = Project {
        trim_start: 0.0,
        trim_end: p.duration(),
        ..p.clone()
    };
    let mut tracks: Vec<&str> = p.audio.iter().map(|a| track_name(a.kind)).collect();
    tracks.extend(p.camera.as_ref().map(|_| "camera"));
    let lines = [
        format!(
            "{name}: {}s {}x{} {}",
            seconds(p.duration()),
            p.width,
            p.height,
            if tracks.is_empty() {
                "silent".into()
            } else {
                tracks.join("+")
            }
        ),
        format!(
            "clicks (time@x,y): {}",
            listed(
                p.clicks
                    .iter()
                    .map(|c| format!("{}@{:.2},{:.2}", seconds(c.t_ms), c.x, c.y))
            )
        ),
        format!("speech: {}", spans(speech.into_iter())),
        format!(
            "idle: {}",
            spans(
                find_idle(&whole, &sounds(&p, None))
                    .iter()
                    .map(|c| (c.start_ms, c.end_ms))
            )
        ),
        edits(&p),
        others(&list_projects(), Some(&name)),
    ];
    let mut text = lines.join("\n");
    let picture = match ask.pictures.min(MOST_PICTURES) {
        0 => None,
        n => {
            let (sheet, times) = contact_sheet(&p, n)?;
            text += &format!("\npictures at: {}", listed(times.iter().map(|t| seconds(*t))));
            Some(sheet)
        }
    };
    Ok(Answer { text, picture })
}

fn track_name(kind: AudioKind) -> &'static str {
    match kind {
        AudioKind::Microphone => "mic",
        AudioKind::System => "system",
    }
}

fn edits(p: &Project) -> String {
    let zooms = p.zooms.iter().filter(|z| z.enabled);
    format!(
        "video {}s: trim {}-{}; cuts {}; zooms {}; music {}",
        seconds(p.output_ms()),
        seconds(p.trim_start),
        seconds(p.trim_end),
        spans(p.cuts.iter().map(|c| (c.start_ms, c.end_ms))),
        listed(zooms.map(|z| format!("{}-{}x{:.1}", seconds(z.start_ms), seconds(z.end_ms), z.level))),
        p.music.as_ref().map_or("none".into(), |m| format!(
            "{} seed {} volume {}",
            m.mood, m.seed, m.gain
        )),
    )
}

/// Frames of the edited video spread evenly over it, in one JPEG.
fn contact_sheet(p: &Project, count: usize) -> Result<(Vec<u8>, Vec<f64>), String> {
    let length = p.output_ms();
    let kept = p.kept();
    let times: Vec<f64> = (0..count)
        .map(|i| openloom_core::cuts::source_at(&kept, length * (i as f64 + 0.5) / count as f64))
        .collect();
    let stills = export::stills(p, &times, PICTURE_HEIGHT)?;
    let (w, h) = stills.first().map(|s| s.dimensions()).ok_or("no pictures")?;
    let columns = count.min(PICTURE_COLUMNS) as u32;
    let rows = (count as u32).div_ceil(columns);
    let mut sheet = image::RgbImage::new(w * columns, h * rows);
    for (i, still) in stills.iter().enumerate() {
        let (x, y) = (i as u32 % columns * w, i as u32 / columns * h);
        image::imageops::replace(&mut sheet, still, x as i64, y as i64);
    }
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 75)
        .encode_image(&sheet)
        .map_err(|e| format!("Could not make the picture: {e}"))?;
    Ok((jpeg, times))
}

impl Drop for Editor {
    /// Stop the export, so no unfinished file is left.
    fn drop(&mut self) {
        if let Some((folder, ..)) = &self.exporting {
            let folder = folder.clone();
            self.stop_export(&folder);
        }
    }
}

impl Editor {
    fn edit(&mut self, ask: Edit) -> Result<Answer, String> {
        let mut p = open(ask.recording.as_deref())?;
        let folder = p.folder.clone().ok_or("the recording has no folder")?;
        apply(&mut p, &ask)?;
        // The file being rendered no longer matches the edit.
        self.stop_export(&folder);
        write_music(&mut p, &ask)?;
        p.save(&folder)
            .map_err(|e| format!("Could not save the recording: {e}"))?;
        let mut text = edits(&p);
        if ask.export {
            let name = Some(name_of(&p));
            let done = self.export(Export {
                recording: name,
                ..Export::default()
            })?;
            text = format!("{text}\n{}", done.text);
        }
        Ok(Answer { text, picture: None })
    }

    fn stop_export(&mut self, folder: &std::path::Path) {
        if let Some((_, _, job)) = self.exporting.take_if(|(f, ..)| f == folder) {
            job.cancel.store(true, Ordering::Relaxed);
            // Wait, so the next export doesn't write to the same file at the same time.
            while job.status.lock().is_ok_and(|s| s.result.is_none()) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn export(&mut self, ask: Export) -> Result<Answer, String> {
        let p = open(ask.recording.as_deref())?;
        let folder = p.folder.clone().ok_or("the recording has no folder")?;
        let wanted = options(&p, &ask, &folder)?;
        // A call without options waits for whichever export is running.
        let any_format = ask.height.is_none() && ask.fps.is_none() && !ask.gif;
        let running = self
            .exporting
            .take_if(|(f, o, _)| *f == folder && (any_format || *o == wanted));
        let (wanted, job) = match running {
            Some((_, o, job)) => (o, job),
            None => {
                if let Some((other, ..)) = &self.exporting {
                    let other = other.clone();
                    self.stop_export(&other);
                }
                (wanted.clone(), export::start(p, wanted))
            }
        };
        let since = Instant::now();
        loop {
            let (done, total, result) = {
                let s = job.status.lock().map_err(|_| "the export stopped")?;
                (s.done, s.total.max(1), s.result.clone())
            };
            if let Some(result) = result {
                let path = result?;
                let size = std::fs::metadata(&path).map_or(0, |m| m.len());
                let text = format!("Exported {} ({:.1} MB)", path.display(), size as f64 / 1e6);
                return Ok(Answer { text, picture: None });
            }
            if since.elapsed() > EXPORT_WAIT {
                self.exporting = Some((folder, wanted, job));
                let text = format!("Exporting, {}% done. Call export again to wait.", done * 100 / total);
                return Ok(Answer { text, picture: None });
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn options(p: &Project, ask: &Export, folder: &std::path::Path) -> Result<Options, String> {
    let height = ask.height.unwrap_or(1080);
    let resolution = export::RESOLUTIONS
        .iter()
        .position(|r| r.1 == Some(height))
        .ok_or("height must be 360, 480, 720, 1080, 1440 or 2160")?;
    let fps = ask.fps.unwrap_or(if ask.gif { 15 } else { 60 });
    if !(1..=120).contains(&fps) {
        return Err("fps must be 1 to 120".into());
    }
    let (format, ending) = if ask.gif {
        (Format::Gif, "gif")
    } else {
        (Format::Mp4, "mp4")
    };
    Ok(Options {
        format,
        resolution,
        fps,
        quality: Quality::Medium,
        path: folder.join(format!("{}.{ending}", name_of(p))),
    })
}

/// Make every change except music, which depends on the finished length.
fn apply(p: &mut Project, ask: &Edit) -> Result<(), String> {
    let end = p.duration();
    let auto = |given: bool| ask.auto && !given;
    if matches!(ask.trim, Some(Choice::Word(_))) || auto(ask.trim.is_some()) {
        (p.trim_start, p.trim_end) = (0.0, end);
    }
    let trim_to_action = matches!(ask.trim, Some(Choice::Word(Word::Auto))) || auto(ask.trim.is_some());
    let cut_idle = matches!(ask.cuts, Some(Choice::Word(Word::Auto))) || auto(ask.cuts.is_some());
    if let Some(Choice::Exactly((from, to))) = ask.trim {
        (p.trim_start, p.trim_end) = span(from, to, end, "trim")?;
    }
    if trim_to_action || cut_idle {
        let mut idle = find_idle(p, &sounds(p, None));
        // Idle time at the start and end is trimmed instead of cut.
        if trim_to_action {
            const EDGE_MS: f64 = 500.0;
            if idle.first().is_some_and(|c| c.start_ms - p.trim_start < EDGE_MS) {
                p.trim_start = idle.remove(0).end_ms;
            }
            if idle.last().is_some_and(|c| p.trim_end - c.end_ms < EDGE_MS) {
                p.trim_end = idle.pop().map_or(p.trim_end, |c| c.start_ms);
            }
        }
        if cut_idle {
            p.cuts = idle;
        }
    }
    match &ask.cuts {
        Some(Choice::Word(Word::None)) => p.cuts.clear(),
        Some(Choice::Exactly(list)) => {
            p.cuts = list
                .iter()
                .map(|(a, b)| span(*a, *b, end, "cut").map(|(start_ms, end_ms)| Cut { start_ms, end_ms }))
                .collect::<Result<_, _>>()?;
        }
        _ => {}
    }
    match &ask.zooms {
        Some(Choice::Word(Word::None)) => p.zooms.clear(),
        Some(Choice::Exactly(list)) => {
            p.zooms = list.iter().map(|z| zoom(z, end)).collect::<Result<_, _>>()?;
            p.zooms.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        }
        Some(Choice::Word(Word::Auto)) => p.zooms = auto_zooms(&p.clicks, end, AUTO_ZOOM),
        None if ask.auto => p.zooms = auto_zooms(&p.clicks, end, AUTO_ZOOM),
        None => {}
    }
    match &ask.style {
        Some(style) => restyle(p, style),
        None => Ok(()),
    }
}

/// Compose, keep or remove the music. Music always gets the finished video's exact length.
fn write_music(p: &mut Project, ask: &Edit) -> Result<(), String> {
    let folder = p.folder.clone().ok_or("the recording has no folder")?;
    if ask.music.as_deref() == Some("none") {
        p.music = None;
        return Ok(());
    }
    let before = p.music.take();
    let mood = match (&ask.music, &before) {
        (Some(name), _) => name.clone(),
        (None, Some(m)) => m.mood.clone(),
        (None, None) if ask.auto => {
            let talks = sounds(p, Some(AudioKind::Microphone))
                .iter()
                .any(|s| !s.loud().is_empty());
            if talks { Mood::Calm } else { Mood::Upbeat }.name().into()
        }
        (None, None) if ask.seed.is_some() || ask.volume.is_some() => {
            return Err("There is no music yet; choose one with music".into())
        }
        (None, None) => return Ok(()),
    };
    let kind = Mood::named(&mood).ok_or_else(|| {
        let names = Mood::ALL.map(Mood::name).join(", ");
        format!("No music {mood:?}. Use {names} or none")
    })?;
    let seed = ask.seed.or(before.as_ref().map(|m| m.seed)).unwrap_or(1);
    let gain = ask.volume.or(before.as_ref().map(|m| m.gain)).unwrap_or(MUSIC_VOLUME);
    within("volume", gain, 0.0, 2.0)?;
    openloom_music::compose(&folder.join(MUSIC_FILE), kind, p.output_ms() / 1000.0, seed)
        .map_err(|e| format!("Could not write the music: {e}"))?;
    p.music = Some(Music {
        file: MUSIC_FILE.into(),
        mood,
        seed,
        gain,
        muted: false,
    });
    Ok(())
}

/// Seconds from the caller to milliseconds inside the recording.
fn span(from: f64, to: f64, end: f64, what: &str) -> Result<(f64, f64), String> {
    let (a, b) = ((from * 1000.0).max(0.0), (to * 1000.0).min(end));
    if b > a {
        Ok((a, b))
    } else {
        Err(format!(
            "{what} [{from},{to}] is empty; the recording lasts {}s",
            seconds(end)
        ))
    }
}

fn zoom(z: &Zoom, end: f64) -> Result<ZoomSegment, String> {
    let (from, to, level, manual) = match *z {
        Zoom::Follow(from, to, level) => (from, to, level, None),
        Zoom::Fixed(from, to, level, x, y) => (from, to, level, Some((x, y))),
    };
    let (start_ms, end_ms) = span(from, to, end, "zoom")?;
    within("zoom level", level, 1.0, 5.0)?;
    if let Some((x, y)) = manual {
        within("zoom x", x, 0.0, 1.0)?;
        within("zoom y", y, 0.0, 1.0)?;
    }
    Ok(ZoomSegment {
        start_ms,
        end_ms,
        level,
        enabled: true,
        manual,
    })
}

fn within(what: &str, value: f32, low: f32, high: f32) -> Result<f32, String> {
    if (low..=high).contains(&value) {
        Ok(value)
    } else {
        Err(format!("{what} must be {low} to {high}, not {value}"))
    }
}

/// A gradient by name or a solid colour as `#RRGGBB`.
fn background(name: &str) -> Result<Background, String> {
    let same = |known: &str| known.eq_ignore_ascii_case(name);
    if let Some(i) = GRADIENTS.iter().position(|g| same(g.0)) {
        return Ok(Background::Gradient(i));
    }
    let hex = |c: u32| {
        let (r, g, b) = canvas_rgb(c);
        format!("#{r:02X}{g:02X}{b:02X}")
    };
    if let Some(i) = SOLIDS.iter().position(|c| same(&hex(*c))) {
        return Ok(Background::Solid(i));
    }
    let names = GRADIENTS.iter().map(|g| g.0.to_string());
    let all: Vec<String> = names.chain(SOLIDS.iter().map(|c| hex(*c))).collect();
    Err(format!("No background {name:?}. Use one of: {}", all.join(" ")))
}

fn restyle(p: &mut Project, style: &Style) -> Result<(), String> {
    let s = &mut p.settings;
    if let Some(name) = &style.background {
        s.background = background(name)?;
    }
    if let Some(name) = &style.ratio {
        s.ratio = RATIOS
            .iter()
            .position(|r| r.0.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("No ratio {name:?}. Use Auto, 16:9, 1:1, 4:3 or 9:16"))?;
    }
    let numbers = [
        ("padding", style.padding, 0.0, 0.2, &mut s.padding),
        ("roundness", style.roundness, 0.0, 0.15, &mut s.roundness),
        ("shadow", style.shadow, 0.0, 100.0, &mut s.shadow),
        ("cursor_size", style.cursor_size, 1.0, 8.0, &mut s.cursor_size),
        ("camera_size", style.camera_size, 0.1, 1.0, &mut s.camera.size),
        ("camera_at x", style.camera_at.map(|c| c.0), 0.0, 1.0, &mut s.camera.x),
        ("camera_at y", style.camera_at.map(|c| c.1), 0.0, 1.0, &mut s.camera.y),
    ];
    for (name, given, low, high, place) in numbers {
        if let Some(value) = given {
            *place = within(name, value, low, high)?;
        }
    }
    if let Some(name) = &style.clicks {
        s.click_effect = ClickEffect::ALL
            .into_iter()
            .find(|c| c.label().eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("No click effect {name:?}"))?;
    }
    s.motion_blur = style.motion_blur.unwrap_or(s.motion_blur);
    if let Some(name) = &style.camera {
        s.camera.layout = match name.to_ascii_lowercase().as_str() {
            "hidden" => CameraLayout::Hidden,
            "bubble" => CameraLayout::Bubble,
            "full" => CameraLayout::Full,
            _ => return Err(format!("No camera layout {name:?}. Use Hidden, Bubble or Full")),
        };
    }
    if let Some(name) = &style.camera_background {
        s.camera.background = match name.to_ascii_lowercase().as_str() {
            "original" => CameraBackground::Original,
            "blur" => CameraBackground::Blur,
            "remove" => CameraBackground::Remove,
            _ => match background(name)? {
                Background::Gradient(i) => CameraBackground::Gradient(i),
                Background::Solid(i) => CameraBackground::Solid(i),
            },
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::sample_project;
    use openloom_media::VideoReader;
    use std::sync::OnceLock;

    /// A 13 s recording with five clicks where nothing happens from 7.8 s to 10.4 s.
    fn recording(name: &str) -> PathBuf {
        static ROOT: OnceLock<tempfile::TempDir> = OnceLock::new();
        let root = ROOT.get_or_init(|| {
            let dir = tempfile::tempdir().unwrap();
            std::env::set_var("OPENLOOM_PROJECTS", dir.path());
            dir
        });
        let mut p = sample_project();
        p.mouse.retain(|m| !(7000.0..10_400.0).contains(&m.t_ms));
        let folder = root.path().join(name);
        p.save(&folder).unwrap();
        folder
    }

    fn call(tool: &str, arguments: Value) -> Result<Answer, String> {
        Editor::default().call(tool, arguments)
    }

    /// Call export again until it is done, as clients do on slow machines.
    fn finish(editor: &mut Editor, name: &str, mut answer: Answer) -> String {
        while answer.text.contains("Exporting,") {
            answer = editor.call("export", json!({"recording": name})).unwrap();
        }
        answer.text
    }

    #[test]
    fn one_call_edits_scores_and_renders_a_recording() {
        let folder = recording("one call");
        let mut editor = Editor::default();
        let ask = json!({"recording": "one call", "auto": true, "export": true});
        let first = editor.call("edit", ask).unwrap();
        assert!(first.text.contains("cuts 8.2-10;"), "{}", first.text);
        let done = finish(&mut editor, "one call", first);
        assert!(done.contains("Exported"), "{done}");

        let p = Project::load(&folder).unwrap();
        assert!(!p.zooms.is_empty());
        let music = hound::WavReader::open(p.music_path().unwrap()).unwrap();
        let music_ms = music.duration() as f64 / 48.0;
        assert!(
            (music_ms - p.output_ms()).abs() < 1.0,
            "{music_ms} for {}",
            p.output_ms()
        );

        let mut video = VideoReader::open(&folder.join("one call.mp4")).unwrap();
        let mut frames = 0;
        while video.next_frame().unwrap().is_some() {
            frames += 1;
        }
        assert_eq!(frames, (p.output_ms() * 60.0 / 1000.0).ceil() as usize);
    }

    #[test]
    fn a_later_edit_changes_only_what_it_names() {
        let folder = recording("later");
        call(
            "edit",
            json!({"recording": "later", "zooms": [[1, 3, 2]], "music": "focus", "seed": 9}),
        )
        .unwrap();
        call(
            "edit",
            json!({"recording": "later", "trim": [2, 6], "style": {"background": "night", "ratio": "9:16"}}),
        )
        .unwrap();
        let p = Project::load(&folder).unwrap();
        assert_eq!((p.trim_start, p.trim_end), (2000.0, 6000.0));
        assert_eq!((p.zooms.len(), p.zooms[0].level), (1, 2.0));
        assert_eq!(p.settings.background, background("Night").unwrap());
        let music = p.music.clone().unwrap();
        assert_eq!((music.mood.as_str(), music.seed), ("focus", 9));
        let wav = hound::WavReader::open(p.music_path().unwrap()).unwrap();
        assert_eq!(wav.duration(), 4 * 48_000, "recomposed for the new length");
    }

    #[test]
    fn looking_is_short_and_shows_the_edited_video() {
        recording("look");
        let seen = call("look", json!({"recording": "look", "pictures": 6})).unwrap();
        assert!(seen.text.starts_with("look: 13s 1600x900 silent"), "{}", seen.text);
        assert!(seen.text.contains("idle: 8.2-10\n"), "{}", seen.text);
        assert!(seen.text.len() < 900, "{} characters", seen.text.len());
        let sheet = image::load_from_memory(&seen.picture.unwrap()).unwrap();
        assert_eq!((sheet.width(), sheet.height()), (960, 360));
    }

    #[test]
    fn asking_for_another_format_does_not_return_the_one_being_made() {
        let folder = recording("two formats");
        let mut editor = Editor::default();
        let p = open(Some("two formats")).unwrap();
        let mp4 = options(&p, &Export::default(), &folder).unwrap();
        editor.exporting = Some((folder.clone(), mp4.clone(), export::start(p, mp4)));
        let small = json!({"recording": "two formats", "gif": true, "height": 360, "fps": 1});
        let first = editor.call("export", small).unwrap();
        let done = finish(&mut editor, "two formats", first);
        assert!(done.contains("two formats.gif"), "{done}");
        assert!(
            !folder.join("two formats.mp4").exists(),
            "the first export was left half done"
        );
    }

    #[test]
    fn mistakes_explain_themselves_and_change_nothing() {
        let folder = recording("wrong");
        let before = std::fs::read(folder.join("project.json")).unwrap();
        for (arguments, reason) in [
            (json!({"recording": "../wrong"}), "No recording named"),
            (json!({"recording": "wrong", "trim": [20, 30]}), "lasts 13s"),
            (json!({"recording": "wrong", "music": "polka"}), "calm, focus"),
            (json!({"recording": "wrong", "style": {"background": "plaid"}}), "Ocean"),
            (
                json!({"recording": "wrong", "style": {"padding": 9}}),
                "padding must be",
            ),
            (json!({"recording": "wrong", "zoom": 2}), "unknown field"),
        ] {
            let error = call("edit", arguments).err().expect(reason);
            assert!(error.contains(reason), "{error}");
        }
        assert_eq!(std::fs::read(folder.join("project.json")).unwrap(), before);
    }
}
