//! Finds the person in webcam frames, so the room behind them can be blurred or replaced.
//!
//! The model runs on the CPU, inside the app: camera pictures never leave the computer.

use std::sync::Arc;

use tract_onnx::prelude::*;

const MODEL: &[u8] = include_bytes!("../model/selfie_segmentation.onnx");
/// Width and height of the model's input and of the matte.
pub const SIDE: usize = 256;
const ROOM_W: usize = 96;
const ROOM_H: usize = 54;
/// How much of the previous matte is kept where little changed; calms flickering edges.
const STEADY: f32 = 0.55;

#[derive(Debug)]
pub struct MatteError(String);

impl std::fmt::Display for MatteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "person detection failed: {}", self.0)
    }
}

impl std::error::Error for MatteError {}

fn failed(e: TractError) -> MatteError {
    // The alternate form includes the causes.
    MatteError(format!("{e:#}"))
}

/// A small RGBA picture.
#[derive(Clone, Debug)]
pub struct Room {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Matte {
    /// [`SIDE`]×[`SIDE`] values stretched over the whole frame; 255 = person.
    pub person: Vec<u8>,
    /// The room with the person smoothed away, ready to blur.
    pub room: Room,
}

/// Finds the person in a run of frames from one camera.
pub struct Segmenter {
    model: Arc<TypedRunnableModel>,
    previous: Option<Vec<f32>>,
}

impl Segmenter {
    pub fn new() -> Result<Segmenter, MatteError> {
        // The file's own shape notes use symbolic sizes that clash with the fixed input size.
        let model = tract_onnx::onnx()
            .with_ignore_value_info(true)
            .with_ignore_output_shapes(true)
            .model_for_read(&mut std::io::Cursor::new(MODEL))
            .and_then(|m| m.with_input_fact(0, f32::fact([1, 3, SIDE, SIDE]).into()))
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(failed)?;
        Ok(Segmenter { model, previous: None })
    }

    /// Forget earlier frames, after a jump in time.
    pub fn reset(&mut self) {
        self.previous = None;
    }

    /// Find the person in an RGBA frame.
    pub fn find(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<Matte, MatteError> {
        let (w, h) = (width as usize, height as usize);
        if w == 0 || h == 0 || rgba.len() != w * h * 4 {
            return Err(MatteError("the camera picture has the wrong size".into()));
        }
        let small = shrink(rgba, w, h);
        let input = tract_ndarray::Array4::from_shape_fn((1, 3, SIDE, SIDE), |(_, c, y, x)| small[y * SIDE + x][c]);
        let out = self.model.run(tvec!(input.into_tensor().into())).map_err(failed)?;
        let found = out[0].to_plain_array_view::<f32>().map_err(failed)?;
        let mut alpha: Vec<f32> = found.iter().map(|v| v.clamp(0.0, 1.0)).collect();
        if alpha.len() != SIDE * SIDE {
            return Err(MatteError("the model returned the wrong size".into()));
        }
        if let Some(before) = &self.previous {
            for (a, b) in alpha.iter_mut().zip(before) {
                // Real movement changes the matte a lot and passes through; flicker is averaged out.
                let keep = STEADY * (1.0 - (*a - b).abs()).powi(2);
                *a += (b - *a) * keep;
            }
        }
        let matte = Matte {
            person: alpha.iter().map(|a| (a * 255.0).round() as u8).collect(),
            room: empty_room(&small, &alpha),
        };
        self.previous = Some(alpha);
        Ok(matte)
    }
}

/// Shrink a frame to the model's size, averaging the pixels each cell covers.
fn shrink(rgba: &[u8], w: usize, h: usize) -> Vec<[f32; 3]> {
    /// Spots averaged per cell and direction.
    const TAPS: usize = 3;
    let pick =
        |i: usize, tap: usize, size: usize| (((i * TAPS + tap) * 2 + 1) * size / (SIDE * TAPS * 2)).min(size - 1);
    let mut out = Vec::with_capacity(SIDE * SIDE);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let mut sum = [0u32; 3];
            for ty in 0..TAPS {
                let row = pick(y, ty, h) * w;
                for tx in 0..TAPS {
                    let at = (row + pick(x, tx, w)) * 4;
                    for (s, v) in sum.iter_mut().zip(&rgba[at..at + 3]) {
                        *s += *v as u32;
                    }
                }
            }
            out.push(sum.map(|s| s as f32 / (255 * TAPS * TAPS) as f32));
        }
    }
    out
}

/// A small, soft picture of the room where the person's colours do not leak in: every spot is
/// an average of its surroundings, counting only room pixels.
fn empty_room(small: &[[f32; 3]], alpha: &[f32]) -> Room {
    let mut cells = vec![[0f32; 4]; ROOM_W * ROOM_H];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let i = y * SIDE + x;
            let weight = (1.0 - alpha[i]).powi(3) + 1e-4;
            let c = &mut cells[y * ROOM_H / SIDE * ROOM_W + x * ROOM_W / SIDE];
            for (sum, v) in c.iter_mut().zip(small[i]) {
                *sum += v * weight;
            }
            c[3] += weight;
        }
    }
    for _ in 0..2 {
        cells = spread(&cells, 1, ROOM_W, ROOM_H, ROOM_W);
        cells = spread(&cells, ROOM_W, ROOM_H, ROOM_W, 1);
    }
    let rgba = cells
        .iter()
        .flat_map(|c| {
            let v = |i: usize| (c[i] / c[3].max(1e-6) * 255.0).round() as u8;
            [v(0), v(1), v(2), 255]
        })
        .collect();
    Room {
        width: ROOM_W as u32,
        height: ROOM_H as u32,
        rgba,
    }
}

/// Average each cell with its neighbours along one direction (`step` apart, `len` per line).
fn spread(cells: &[[f32; 4]], step: usize, len: usize, lines: usize, line_step: usize) -> Vec<[f32; 4]> {
    const REACH: usize = 2;
    let mut out = vec![[0f32; 4]; cells.len()];
    for line in 0..lines {
        let start = line * line_step;
        for i in 0..len {
            let mut sum = [0f32; 4];
            for j in i.saturating_sub(REACH)..=(i + REACH).min(len - 1) {
                for (s, v) in sum.iter_mut().zip(cells[start + j * step]) {
                    *s += v;
                }
            }
            out[start + i * step] = sum;
        }
    }
    out
}
