//! Mixes WAV tracks placed on the recording timeline into 48 kHz stereo.
//!
//! Tracks are read straight from disk on demand, so long recordings never sit in memory.

use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;

use crate::{MediaError, Result};

/// Sample rate of the mix and of exported audio.
pub const MIX_RATE: u32 = 48_000;

/// A track to mix: a WAV file starting at `start_ms` on the timeline.
#[derive(Clone, Debug)]
pub struct AudioInput {
    pub path: PathBuf,
    pub start_ms: f64,
    pub gain: f32,
}

struct Clip {
    reader: hound::WavReader<BufReader<File>>,
    rate: u32,
    channels: usize,
    frames: u32,
    start_ms: f64,
    gain: f32,
    float: bool,
    int_scale: f32,
}

impl Clip {
    fn end_ms(&self) -> f64 {
        self.start_ms + self.frames as f64 * 1000.0 / self.rate as f64
    }

    /// Read `count` source frames from `first` as stereo pairs; frames outside the file are silent.
    fn read(&mut self, first: i64, count: usize, out: &mut Vec<[f32; 2]>) -> Result<()> {
        out.clear();
        out.resize(count, [0.0, 0.0]);
        let lo = first.max(0);
        let hi = (first + count as i64).min(self.frames as i64);
        if lo >= hi {
            return Ok(());
        }
        self.reader.seek(lo as u32).map_err(|e| MediaError(e.to_string()))?;
        let n = (hi - lo) as usize * self.channels;
        let mut values = Vec::with_capacity(n);
        if self.float {
            for s in self.reader.samples::<f32>().take(n) {
                values.push(s.map_err(|e| MediaError(e.to_string()))?);
            }
        } else {
            for s in self.reader.samples::<i32>().take(n) {
                values.push(s.map_err(|e| MediaError(e.to_string()))? as f32 * self.int_scale);
            }
        }
        let base = (lo - first) as usize;
        for (i, frame) in values.chunks(self.channels).enumerate() {
            let l = frame[0];
            let r = if self.channels > 1 { frame[1] } else { l };
            out[base + i] = [l, r];
        }
        Ok(())
    }
}

pub struct AudioMix {
    clips: Vec<Clip>,
    /// Sample rate of the mix.
    rate: u32,
    scratch: Vec<[f32; 2]>,
}

impl AudioMix {
    pub fn load(inputs: &[AudioInput]) -> Result<AudioMix> {
        let mut clips = Vec::new();
        for i in inputs {
            let reader = hound::WavReader::open(&i.path).map_err(|e| crate::path_error(&i.path, e))?;
            let spec = reader.spec();
            clips.push(Clip {
                rate: spec.sample_rate,
                channels: spec.channels.max(1) as usize,
                frames: reader.duration(),
                start_ms: i.start_ms,
                gain: i.gain,
                float: spec.sample_format == hound::SampleFormat::Float,
                int_scale: 1.0 / (1u64 << (spec.bits_per_sample.max(1) - 1)) as f32,
                reader,
            });
        }
        Ok(AudioMix {
            clips,
            rate: MIX_RATE,
            scratch: Vec::new(),
        })
    }

    /// Mix at another sample rate than [`MIX_RATE`], such as the speakers' own.
    pub fn at_rate(self, rate: u32) -> AudioMix {
        AudioMix {
            rate: rate.max(1),
            ..self
        }
    }

    /// Where the last track ends on the timeline.
    pub fn duration_ms(&self) -> f64 {
        self.clips.iter().map(Clip::end_ms).fold(0.0, f64::max)
    }

    /// Fill `out` (interleaved stereo at the mix's rate) with the mix starting at `from_ms`.
    pub fn render(&mut self, from_ms: f64, out: &mut [f32]) {
        out.fill(0.0);
        let frames = out.len() / 2;
        let span_ms = frames as f64 * 1000.0 / self.rate as f64;
        for clip in &mut self.clips {
            if from_ms + span_ms <= clip.start_ms || from_ms >= clip.end_ms() {
                continue;
            }
            // Source position of the first output frame, then linear interpolation.
            let step = clip.rate as f64 / self.rate as f64;
            let pos0 = (from_ms - clip.start_ms) / 1000.0 * clip.rate as f64;
            let first = pos0.floor() as i64;
            let need = (frames as f64 * step).ceil() as usize + 2;
            if clip.read(first, need, &mut self.scratch).is_err() {
                continue;
            }
            for (i, o) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let p = pos0 + i as f64 * step - first as f64;
                let k = p.floor() as usize;
                let f = (p - k as f64) as f32;
                let (Some(a), Some(b)) = (self.scratch.get(k), self.scratch.get(k + 1)) else {
                    break;
                };
                o[0] += (a[0] + (b[0] - a[0]) * f) * clip.gain;
                o[1] += (a[1] + (b[1] - a[1]) * f) * clip.gain;
            }
        }
        for s in out.iter_mut() {
            *s = s.clamp(-1.0, 1.0);
        }
    }
}

/// How loud a WAV file is, as one RMS value (0..1) per `step_ms`.
pub fn levels(path: &std::path::Path, step_ms: f64) -> Result<Vec<f32>> {
    let input = AudioInput {
        path: path.to_path_buf(),
        start_ms: 0.0,
        gain: 1.0,
    };
    // Speech needs no more than this, and reading less is faster.
    const RATE: u32 = 8_000;
    let mut mix = AudioMix::load(&[input])?.at_rate(RATE);
    let steps = (mix.duration_ms() / step_ms).ceil() as usize;
    let mut chunk = vec![0.0; (RATE as f64 * step_ms / 1000.0) as usize * 2];
    Ok((0..steps)
        .map(|i| {
            mix.render(i as f64 * step_ms, &mut chunk);
            rms(&chunk)
        })
        .collect())
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

/// Recorded sound with music underneath. The music steps back while anyone speaks.
///
/// The two run on separate clocks, because the music plays on through cuts in the recording.
pub struct Soundtrack {
    recorded: AudioMix,
    music: AudioMix,
    /// Music level right now: 1 on its own, [`DUCKED`] under speech.
    level: f32,
    /// Time left before the music may come back.
    hold_ms: f32,
    scratch: Vec<f32>,
}

/// Music level under speech, about -11 dB.
const DUCKED: f32 = 0.28;
/// Recorded sound louder than this counts as speech.
const SPEECH_RMS: f32 = 0.012;
/// Bridges the gaps between words.
const HOLD_MS: f32 = 500.0;
const FALL_MS: f32 = 60.0;
const RISE_MS: f32 = 450.0;

impl Soundtrack {
    pub fn load(recorded: &[AudioInput], music: Option<AudioInput>) -> Result<Soundtrack> {
        Ok(Soundtrack {
            recorded: AudioMix::load(recorded)?,
            music: AudioMix::load(music.as_slice())?,
            level: 1.0,
            hold_ms: 0.0,
            scratch: Vec::new(),
        })
    }

    pub fn at_rate(self, rate: u32) -> Soundtrack {
        Soundtrack {
            recorded: self.recorded.at_rate(rate),
            music: self.music.at_rate(rate),
            ..self
        }
    }

    /// Fill `out` with a short stretch (interleaved stereo): the recording from `recorded_ms`
    /// on its own clock, and the music from `music_ms` on the finished video's clock.
    pub fn render(&mut self, recorded_ms: f64, music_ms: f64, out: &mut [f32]) {
        self.recorded.render(recorded_ms, out);
        if self.music.clips.is_empty() {
            return;
        }
        let span_ms = (out.len() / 2) as f32 * 1000.0 / self.recorded.rate as f32;
        if rms(out) > SPEECH_RMS {
            self.hold_ms = HOLD_MS;
        } else {
            self.hold_ms -= span_ms;
        }
        let (target, takes) = if self.hold_ms > 0.0 {
            (DUCKED, FALL_MS)
        } else {
            (1.0, RISE_MS)
        };
        let before = self.level;
        self.level += (target - before) * (1.0 - (-span_ms / takes).exp());

        self.scratch.resize(out.len(), 0.0);
        self.music.render(music_ms, &mut self.scratch);
        let frames = (out.len() / 2).max(1) as f32;
        for (i, (o, m)) in out.iter_mut().zip(&self.scratch).enumerate() {
            let level = before + (self.level - before) * (i / 2) as f32 / frames;
            *o = (*o + m * level).clamp(-1.0, 1.0);
        }
    }
}
