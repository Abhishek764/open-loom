//! Time left out of the finished video, and finding stretches worth leaving out.

use crate::project::Project;
use serde::{Deserialize, Serialize};

/// A stretch of the recording that the finished video skips.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cut {
    pub start_ms: f64,
    pub end_ms: f64,
}

/// How loud a track is over time, one value (0..1) per step from the start of the recording.
#[derive(Clone, Debug, Default)]
pub struct Sound {
    pub step_ms: f64,
    pub levels: Vec<f32>,
}

/// Quieter than this is never speech.
const MIN_SPEECH: f32 = 0.008;
/// Speech is at least this many times louder than the room.
const SPEECH_OVER_ROOM: f32 = 3.0;

impl Sound {
    /// Stretches louder than the room, in milliseconds.
    pub fn loud(&self) -> Vec<(f64, f64)> {
        let mut sorted = self.levels.clone();
        sorted.sort_by(f32::total_cmp);
        // The quietest fifth is taken to be the room itself; a track that never rests has no
        // quiet part, so its floor may not climb near its usual level.
        let at = |share: usize| sorted.get(sorted.len() * share / 100).copied().unwrap_or(0.0);
        let floor = (at(20) * SPEECH_OVER_ROOM).min(at(70) * 0.5).max(MIN_SPEECH);
        let mut out: Vec<(f64, f64)> = Vec::new();
        for (i, _) in self.levels.iter().enumerate().filter(|(_, l)| **l > floor) {
            let (from, to) = (i as f64 * self.step_ms, (i + 1) as f64 * self.step_ms);
            match out.last_mut() {
                Some(last) if from <= last.1 => last.1 = to,
                _ => out.push((from, to)),
            }
        }
        out
    }
}

/// Stretches inside the trimmed recording where nobody speaks, moves the mouse or clicks.
pub fn find_idle(p: &Project, sounds: &[Sound]) -> Vec<Cut> {
    /// Kept on each side of a cut, so it does not clip a word.
    const AIR_MS: f64 = 400.0;
    /// Shortest pause to cut, including what is kept on each side.
    const MIN_PAUSE_MS: f64 = 2000.0;
    /// Time for the screen to answer a click.
    const CLICK_MS: f64 = 1000.0;

    let mut busy: Vec<(f64, f64)> = sounds.iter().flat_map(Sound::loud).collect();
    busy.extend(p.mouse.iter().map(|m| (m.t_ms, m.t_ms)));
    busy.extend(p.clicks.iter().map(|c| (c.t_ms, c.t_ms + CLICK_MS)));
    if busy.is_empty() {
        return Vec::new();
    }
    busy.push((p.trim_end, p.trim_end));
    busy.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut idle = Vec::new();
    let mut quiet_from = p.trim_start;
    for (from, to) in busy {
        let from = from.min(p.trim_end);
        if from - quiet_from >= MIN_PAUSE_MS {
            idle.push(Cut {
                start_ms: quiet_from + AIR_MS,
                end_ms: from - AIR_MS,
            });
        }
        quiet_from = quiet_from.max(to);
    }
    idle
}

impl Project {
    /// The parts of the recording that make up the finished video, in order.
    pub fn kept(&self) -> Vec<(f64, f64)> {
        let mut cuts = self.cuts.clone();
        cuts.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        let mut kept = Vec::new();
        let mut from = self.trim_start;
        for c in cuts {
            let start = c.start_ms.min(self.trim_end);
            if start > from {
                kept.push((from, start));
            }
            from = from.max(c.end_ms);
        }
        if from < self.trim_end {
            kept.push((from, self.trim_end));
        }
        if kept.is_empty() {
            // Cuts that cover everything are ignored.
            kept.push((self.trim_start, self.trim_end));
        }
        kept
    }

    /// Length of the finished video.
    pub fn output_ms(&self) -> f64 {
        self.kept().iter().map(|(a, b)| b - a).sum::<f64>().max(1.0)
    }

    /// Recording time shown at `out_ms` in the finished video.
    pub fn source_at(&self, out_ms: f64) -> f64 {
        source_at(&self.kept(), out_ms)
    }

    /// Where recording time `t` sits in the finished video; the cut's edge when `t` was cut.
    pub fn output_at(&self, t: f64) -> f64 {
        self.kept().iter().map(|(a, b)| (t.min(*b) - a).max(0.0)).sum()
    }
}

/// [`Project::source_at`] for a list from [`Project::kept`], to look up many times.
pub fn source_at(kept: &[(f64, f64)], out_ms: f64) -> f64 {
    let mut left = out_ms.max(0.0);
    for (a, b) in kept {
        if left < b - a {
            return a + left;
        }
        left -= b - a;
    }
    kept.last().map_or(0.0, |k| k.1)
}
