//! Composes background music: chords, bass, keys, a melody and drums, all synthesised here.
//!
//! No samples and no downloads, so every song is free to use. The same mood, length and seed
//! always give the same song. A song is made one bar at a time, so long ones need little memory.

use std::path::Path;

mod sound;

use sound::{Reverb, Stage};

pub const RATE: u32 = 48_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Calm,
    Focus,
    Upbeat,
    Cinematic,
}

impl Mood {
    pub const ALL: [Mood; 4] = [Mood::Calm, Mood::Focus, Mood::Upbeat, Mood::Cinematic];

    pub fn name(self) -> &'static str {
        match self {
            Mood::Calm => "calm",
            Mood::Focus => "focus",
            Mood::Upbeat => "upbeat",
            Mood::Cinematic => "cinematic",
        }
    }

    pub fn named(name: &str) -> Option<Mood> {
        Mood::ALL.into_iter().find(|m| m.name() == name)
    }

    fn style(self) -> Style {
        const MAJOR: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
        const MINOR: [i32; 7] = [0, 2, 3, 5, 7, 8, 10];
        match self {
            Mood::Calm => Style {
                bpm: 76.0,
                scale: MAJOR,
                chords: &[[0, 5, 3, 4], [0, 2, 3, 3], [3, 0, 4, 5]],
                pad: 0.055,
                pad_bright: 0.05,
                keys: 0.10,
                arp: &[0, 4, 8, 12],
                bass: &[0],
                drums: Drums::None,
                swing: 0.0,
            },
            Mood::Focus => Style {
                bpm: 82.0,
                scale: MINOR,
                chords: &[[0, 5, 2, 6], [0, 3, 5, 4], [5, 6, 0, 0]],
                pad: 0.035,
                pad_bright: 0.04,
                keys: 0.12,
                arp: &[0, 3, 6, 10],
                bass: &[0, 7, 10],
                drums: Drums::Laid,
                swing: 0.3,
            },
            Mood::Upbeat => Style {
                bpm: 116.0,
                scale: MAJOR,
                chords: &[[0, 4, 5, 3], [5, 3, 0, 4], [0, 3, 5, 4]],
                pad: 0.035,
                pad_bright: 0.10,
                keys: 0.11,
                arp: &[0, 3, 6, 8, 11, 14],
                bass: &[0, 3, 6, 8, 11, 14],
                drums: Drums::Four,
                swing: 0.0,
            },
            Mood::Cinematic => Style {
                bpm: 92.0,
                scale: MINOR,
                chords: &[[0, 5, 2, 6], [0, 3, 5, 6], [5, 2, 6, 0]],
                pad: 0.07,
                pad_bright: 0.07,
                keys: 0.07,
                arp: &[0, 2, 4, 6, 8, 10, 12, 14],
                bass: &[0, 8],
                drums: Drums::Toms,
                swing: 0.0,
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Drums {
    None,
    /// Kick and snare behind the beat, soft hats.
    Laid,
    /// Kick on every beat, claps and offbeat hats.
    Four,
    /// Low drums only.
    Toms,
}

struct Style {
    bpm: f64,
    scale: [i32; 7],
    /// Four-bar progressions, as steps of the scale.
    chords: &'static [[i32; 4]],
    pad: f32,
    /// How open the pad's filter is, 0..1.
    pad_bright: f32,
    keys: f32,
    /// Sixteenths of the bar where keys play.
    arp: &'static [usize],
    bass: &'static [usize],
    drums: Drums,
    /// How late every second eighth note comes, as a share of a sixteenth.
    swing: f64,
}

/// Small repeatable random numbers.
struct Dice(u64);

impl Dice {
    fn new(seed: u64) -> Dice {
        Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03 | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 >> 16
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, share: f32) -> bool {
        self.below(1000) < (share * 1000.0) as usize
    }
}

/// Which instruments play in a bar.
#[derive(Clone, Copy)]
struct Parts {
    bass: bool,
    drums: bool,
    melody: bool,
}

/// Eight-bar sections: build up, tune, breathe, tune again. The ends are always calm.
fn parts(bar: usize, bars: usize) -> Parts {
    let edge = if bars >= 16 { 4 } else { usize::from(bars >= 4) };
    let inside = bar >= edge && bar + 1 < bars;
    let resting = bars >= 32 && (bar - bar.min(edge)) / 8 % 4 == 3;
    Parts {
        bass: inside,
        drums: inside && !resting,
        melody: inside && (bar - bar.min(edge)) / 8 % 2 == usize::from(bars >= 24),
    }
}

/// Write a song of exactly `seconds` to a 16-bit stereo WAV file.
pub fn compose(path: &Path, mood: Mood, seconds: f64, seed: u64) -> Result<(), hound::Error> {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut out = hound::WavWriter::create(path, spec)?;
    let total = (seconds.max(0.0) * RATE as f64).round() as usize;
    let fade = (2.5 * RATE as f64).min(total as f64 / 3.0);
    let mut written = 0;
    for bar in Song::new(mood, seconds, seed) {
        for frame in bar.iter().take(total - written) {
            let left = ((total - 1 - written) as f64 / fade).min(1.0) as f32;
            for s in frame {
                // Rounds off peaks instead of clipping them.
                out.write_sample(((s * left * left).tanh() * 32_000.0) as i16)?;
            }
            written += 1;
        }
    }
    out.finalize()
}

struct Song {
    style: Style,
    dice: Dice,
    chords: [i32; 4],
    /// MIDI note of the scale's first step.
    root: i32,
    /// Melody position, in scale steps above the root.
    tune: i32,
    bar: usize,
    bars: usize,
    /// Samples per bar; bars stretch slightly so a whole number fits.
    bar_len: f64,
    stage: Stage,
    reverb: Reverb,
}

impl Song {
    fn new(mood: Mood, seconds: f64, seed: u64) -> Song {
        let style = mood.style();
        let mut dice = Dice::new(seed);
        let bar_s = 240.0 / style.bpm;
        let bars = (seconds / bar_s).round().max(1.0) as usize;
        Song {
            chords: style.chords[dice.below(style.chords.len())],
            root: 45 + dice.below(8) as i32,
            tune: 9,
            bar: 0,
            bars,
            // One sample over, so rounding never leaves the end short.
            bar_len: seconds * RATE as f64 / bars as f64 + 1.0,
            stage: Stage::default(),
            reverb: Reverb::new(),
            style,
            dice,
        }
    }

    /// Frequency of a scale step; steps past 7 are in the next octave.
    fn hz(&self, step: i32) -> f32 {
        let note = self.root + self.style.scale[step.rem_euclid(7) as usize] + 12 * step.div_euclid(7);
        440.0 * 2f32.powf((note - 69) as f32 / 12.0)
    }

    /// Sample inside the bar where a sixteenth starts.
    fn at(&self, sixteenth: usize) -> usize {
        let late = if sixteenth % 4 == 2 { self.style.swing } else { 0.0 };
        ((sixteenth as f64 + late) * self.bar_len / 16.0) as usize
    }

    fn play_bar(&mut self) {
        let last = self.bar + 1 == self.bars;
        let chord = if last { 0 } else { self.chords[self.bar % 4] };
        let now = parts(self.bar, self.bars);
        let sixteenth = (self.bar_len / 16.0) as usize;

        // A seventh on top keeps chords soft; the last chord is plain, so the song settles.
        let tones = if last { [0, 2, 4, 7] } else { [0, 2, 4, 6] };
        for (i, tone) in tones.into_iter().enumerate() {
            let hz = self.hz(chord + tone + 7);
            let pan = i as f32 / 3.0 * 1.2 - 0.6;
            self.stage
                .pad(hz, self.bar_len as usize, self.style.pad, self.style.pad_bright, pan);
        }
        self.play_keys(chord, last);
        if now.bass {
            for &s in self.style.bass {
                let step = if s == 10 || s == 14 { chord + 4 - 7 } else { chord };
                let (hz, at) = (self.hz(step) / 2.0, self.at(s));
                self.stage.bass(at, hz.max(41.0), sixteenth * 3, 0.17);
            }
        }
        if now.melody {
            self.play_melody(chord);
        }
        if now.drums {
            self.play_drums();
        }
    }

    fn play_keys(&mut self, chord: i32, last: bool) {
        const TONES: [i32; 6] = [0, 4, 2, 7, 4, 9];
        let from = self.dice.below(3);
        for (i, &s) in self.style.arp.iter().enumerate() {
            if last && i > 0 {
                break;
            }
            let loud = self.style.keys * (0.75 + 0.25 * self.dice.below(100) as f32 / 100.0);
            let hz = self.hz(chord + 7 + TONES[(i + from) % TONES.len()]);
            let (at, pan) = (self.at(s), if i % 2 == 0 { -0.35 } else { 0.35 });
            self.stage.keys(at, hz, loud, pan);
        }
    }

    /// Wanders in small steps and lands on a chord tone at the start of each bar.
    fn play_melody(&mut self, chord: i32) {
        const RHYTHMS: [&[usize]; 4] = [&[0, 6, 8], &[0, 4, 6, 12], &[2, 8, 11], &[0, 8]];
        let rhythm = RHYTHMS[self.dice.below(RHYTHMS.len())];
        for (i, &s) in rhythm.iter().enumerate() {
            self.tune = (self.tune + self.dice.below(5) as i32 - 2).clamp(7, 16);
            if i == 0 {
                let off = (self.tune - chord).rem_euclid(7);
                self.tune -= [0, 1, 0, 1, 0, 1, 2][off as usize];
            }
            let (hz, at) = (self.hz(self.tune + 7), self.at(s));
            self.stage.keys(at, hz, self.style.keys * 1.15, 0.0);
        }
    }

    fn play_drums(&mut self) {
        let (kicks, snares, hats): (&[usize], &[usize], &[usize]) = match self.style.drums {
            Drums::None => return,
            Drums::Laid => (&[0, 7, 10], &[4, 12], &[0, 2, 4, 6, 8, 10, 12, 14]),
            Drums::Four => (&[0, 4, 8, 12], &[4, 12], &[2, 6, 10, 14]),
            Drums::Toms => (&[0, 6, 8], &[], &[]),
        };
        let soft = if self.style.drums == Drums::Laid { 0.7 } else { 1.0 };
        for &s in kicks {
            self.stage.kick(self.at(s), 0.34 * soft);
        }
        for &s in snares {
            let seed = self.dice.next();
            self.stage.snare(self.at(s), 0.13 * soft, seed);
        }
        for &s in hats {
            let quieter = if self.dice.chance(0.3) { 0.5 } else { 1.0 };
            let seed = self.dice.next();
            self.stage.hat(self.at(s), 0.05 * soft * quieter, seed);
        }
    }
}

impl Iterator for Song {
    type Item = Vec<[f32; 2]>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.bar == self.bars {
            return None;
        }
        self.play_bar();
        self.bar += 1;
        let mut out = self.stage.take(self.bar_len as usize);
        self.reverb.apply(&mut out);
        Some(out)
    }
}
