//! Turns decoded video (NV12: brightness per pixel, colour per 2x2 block) into RGBA.
//! Several times faster than having Media Foundation deliver RGB.

/// Pixels converted together. Fixed-size steps in 16-bit maths let the compiler use vector
/// instructions that every x86-64 processor has.
const STEP: usize = 16;
/// Fraction bits of the factors.
const FACTOR_BITS: i32 = 13;
/// Fraction bits of the products: values gain 7, factors 13, and [`scale`] drops 16.
const SUM_BITS: i32 = 7 + FACTOR_BITS - 16;

/// Factors of one colour standard, in fixed point.
#[derive(Clone, Copy)]
pub(crate) struct YuvToRgb {
    black: i16,
    luma: i16,
    red_v: i16,
    green_u: i16,
    green_v: i16,
    blue_u: i16,
}

/// Upper half of a 16-bit product.
#[inline(always)]
fn scale(value: i16, factor: i16) -> i16 {
    ((value as i32 * factor as i32) >> 16) as i16
}

#[inline(always)]
fn to_byte(sum: i16) -> u8 {
    (sum.wrapping_add(1 << (SUM_BITS - 1)) >> SUM_BITS).clamp(0, 255) as u8
}

impl YuvToRgb {
    /// `hd` picks BT.709 over BT.601; `full` means values span 0-255 instead of 16-235.
    pub fn new(hd: bool, full: bool) -> YuvToRgb {
        let (kr, kb) = if hd { (0.2126, 0.0722) } else { (0.299, 0.114) };
        let kg = 1.0 - kr - kb;
        let (luma, chroma) = if full {
            (1.0, 1.0)
        } else {
            (255.0 / 219.0, 255.0 / 224.0)
        };
        let fixed = |v: f64| (v * (1 << FACTOR_BITS) as f64).round() as i16;
        YuvToRgb {
            black: if full { 0 } else { 16 },
            luma: fixed(luma),
            red_v: fixed(2.0 * (1.0 - kr) * chroma),
            green_u: fixed(-2.0 * (1.0 - kb) * kb / kg * chroma),
            green_v: fixed(-2.0 * (1.0 - kr) * kr / kg * chroma),
            blue_u: fixed(2.0 * (1.0 - kb) * chroma),
        }
    }

    /// Convert one row. `uv` holds one colour pair for every two pixels.
    pub fn row(&self, y: &[u8], uv: &[u8], out: &mut [u8]) {
        let (ys, y_rest) = y.as_chunks::<STEP>();
        let (uvs, uv_rest) = uv.as_chunks::<STEP>();
        let (outs, out_rest) = out.as_chunks_mut::<{ STEP * 4 }>();
        for ((y, uv), px) in ys.iter().zip(uvs).zip(outs) {
            self.step(y, uv, px);
        }
        if y_rest.is_empty() {
            return;
        }
        // The last few pixels go through a padded step.
        let uv_rest = if uvs.len() > ys.len() {
            &uvs[ys.len()][..]
        } else {
            uv_rest
        };
        let (mut y, mut uv, mut px) = ([0; STEP], [128; STEP], [0; STEP * 4]);
        y[..y_rest.len()].copy_from_slice(y_rest);
        uv[..uv_rest.len()].copy_from_slice(uv_rest);
        self.step(&y, &uv, &mut px);
        out_rest.copy_from_slice(&px[..y_rest.len() * 4]);
    }

    #[inline(always)]
    fn step(&self, y: &[u8; STEP], uv: &[u8; STEP], out: &mut [u8; STEP * 4]) {
        let (mut r, mut g, mut b) = ([0u8; STEP], [0u8; STEP], [0u8; STEP]);
        let (mut u, mut v) = ([0i16; STEP], [0i16; STEP]);
        for i in 0..STEP {
            u[i] = (uv[i & !1] as i16 - 128) << 7;
            v[i] = (uv[i | 1] as i16 - 128) << 7;
        }
        for i in 0..STEP {
            let light = scale((y[i] as i16 - self.black) << 7, self.luma);
            r[i] = to_byte(light.wrapping_add(scale(v[i], self.red_v)));
            g[i] = to_byte(
                light
                    .wrapping_add(scale(u[i], self.green_u))
                    .wrapping_add(scale(v[i], self.green_v)),
            );
            b[i] = to_byte(light.wrapping_add(scale(u[i], self.blue_u)));
        }
        for (i, p) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *p = [r[i], g[i], b[i], 255];
        }
    }
}
