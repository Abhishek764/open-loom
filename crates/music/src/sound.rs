//! The instruments, the buffer they play into, and the room they play in.

use crate::RATE;
use std::f32::consts::TAU;

const SECOND: f32 = RATE as f32;

/// Sound still to come. Notes may ring past the bar they start in.
#[derive(Default)]
pub struct Stage {
    ahead: Vec<[f32; 2]>,
}

/// White noise, -1..1.
fn noise(state: &mut u64) -> f32 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*state >> 40) as f32 / (1u64 << 23) as f32 - 1.0
}

impl Stage {
    /// Add `len` samples from `at`; `wave` gets seconds since the note began.
    fn add(&mut self, at: usize, len: usize, pan: f32, mut wave: impl FnMut(f32) -> f32) {
        if self.ahead.len() < at + len {
            self.ahead.resize(at + len, [0.0; 2]);
        }
        let angle = (pan.clamp(-1.0, 1.0) + 1.0) * TAU / 16.0;
        let (left, right) = (angle.cos(), angle.sin());
        for (i, out) in self.ahead[at..at + len].iter_mut().enumerate() {
            // The last few milliseconds close smoothly, whatever the wave is doing.
            let close = ((len - i) as f32 / (0.005 * SECOND)).min(1.0);
            let s = wave(i as f32 / SECOND) * close;
            out[0] += s * left;
            out[1] += s * right;
        }
    }

    /// Remove and return the next `len` samples.
    pub fn take(&mut self, len: usize) -> Vec<[f32; 2]> {
        if self.ahead.len() < len {
            self.ahead.resize(len, [0.0; 2]);
        }
        let rest = self.ahead.split_off(len);
        std::mem::replace(&mut self.ahead, rest)
    }

    /// Slow chord tone: two saws slightly apart, behind a low-pass filter.
    pub fn pad(&mut self, hz: f32, len: usize, loud: f32, bright: f32, pan: f32) {
        const RELEASE_S: f32 = 0.9;
        let hold = len as f32 / SECOND;
        let attack = (hold * 0.35).min(0.8);
        let (mut a, mut b) = (0.0f32, 0.37f32);
        let (mut low, mut lower) = (0.0f32, 0.0f32);
        self.add(0, len + (RELEASE_S * SECOND) as usize, pan, |t| {
            a = (a + hz * 0.9975 / SECOND).fract();
            b = (b + hz * 1.0025 / SECOND).fract();
            low += (a + b - 1.0 - low) * bright;
            lower += (low - lower) * bright;
            let swell = (t / attack).min(1.0) * (1.0 - (t - hold) / RELEASE_S).clamp(0.0, 1.0);
            lower * swell * loud
        });
    }

    /// Electric piano: one sine bends another, and both die away.
    pub fn keys(&mut self, at: usize, hz: f32, loud: f32, pan: f32) {
        self.add(at, (1.6 * SECOND) as usize, pan, |t| {
            let bend = (TAU * hz * 2.0 * t).sin() * 1.4 * (-t * 7.0).exp();
            let start = (t / 0.004).min(1.0);
            (TAU * hz * t + bend).sin() * start * (-t * 3.2).exp() * loud
        });
    }

    pub fn bass(&mut self, at: usize, hz: f32, len: usize, loud: f32) {
        let length = len as f32 / SECOND;
        self.add(at, len, 0.0, |t| {
            let wave = (TAU * hz * t).sin() + 0.35 * (TAU * hz * 2.0 * t).sin();
            wave * (t / 0.008).min(1.0) * (1.0 - 0.6 * t / length) * loud
        });
    }

    pub fn kick(&mut self, at: usize, loud: f32) {
        self.add(at, (0.35 * SECOND) as usize, 0.0, |t| {
            // Falls from about 150 Hz to 48 Hz; this is the phase of that sweep.
            let turns = 48.0 * t + 102.0 / 28.0 * (1.0 - (-28.0 * t).exp());
            (TAU * turns).sin() * (-t * 11.0).exp() * loud
        });
    }

    pub fn snare(&mut self, at: usize, loud: f32, mut seed: u64) {
        let mut low = 0.0;
        self.add(at, (0.22 * SECOND) as usize, 0.05, |t| {
            let n = noise(&mut seed);
            low += (n - low) * 0.12;
            let body = (TAU * 185.0 * t).sin() * (-t * 30.0).exp();
            ((n - low) * (-t * 19.0).exp() + body * 0.7) * loud
        });
    }

    pub fn hat(&mut self, at: usize, loud: f32, mut seed: u64) {
        let mut low = 0.0;
        self.add(at, (0.07 * SECOND) as usize, 0.25, |t| {
            let n = noise(&mut seed);
            low += (n - low) * 0.55;
            (n - low) * (-t * 65.0).exp() * loud
        });
    }
}

struct Echo {
    line: Vec<f32>,
    at: usize,
    low: f32,
}

impl Echo {
    fn new(len: usize) -> Echo {
        Echo {
            line: vec![0.0; len],
            at: 0,
            low: 0.0,
        }
    }

    fn step(&mut self, input: f32) -> f32 {
        const FEEDBACK: f32 = 0.8;
        /// High notes fade first, as in a real room.
        const DAMPING: f32 = 0.35;
        let out = self.line[self.at];
        self.low = out * (1.0 - DAMPING) + self.low * DAMPING;
        self.line[self.at] = input + self.low * FEEDBACK;
        self.at = (self.at + 1) % self.line.len();
        out
    }
}

/// A medium room: four echoes per ear, of lengths that never line up.
pub struct Reverb {
    ears: [[Echo; 4]; 2],
}

impl Reverb {
    pub fn new() -> Reverb {
        let ear = |wider: usize| [1693, 1913, 2203, 2417].map(|len| Echo::new(len + wider));
        Reverb {
            ears: [ear(0), ear(37)],
        }
    }

    pub fn apply(&mut self, sound: &mut [[f32; 2]]) {
        const WET: f32 = 0.09;
        for frame in sound {
            let input = (frame[0] + frame[1]) * 0.5;
            for (out, ear) in frame.iter_mut().zip(&mut self.ears) {
                *out += ear.iter_mut().map(|e| e.step(input)).sum::<f32>() * WET;
            }
        }
    }
}
