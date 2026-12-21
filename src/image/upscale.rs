/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Integer-factor image upscaling, used to give the app's textures more
//! detail when rendering at a higher resolution (`--texture-upscale=`).
//!
//! All functions work on tightly packed, top-to-bottom or bottom-to-top (it
//! doesn't matter) RGBA8 pixels with straight (not premultiplied) alpha.
//! Filtering is done on premultiplied colours so that the colour of fully
//! transparent pixels never bleeds into visible ones.
//!
//! Two filters are provided:
//!
//! - [UpscaleFilter::Bicubic]: separable Catmull-Rom with an anti-ringing
//!   clamp. Good for painted/photographic art: noticeably sharper than the
//!   GPU's bilinear magnification, with no halos.
//! - [UpscaleFilter::Xbr]: an xBR-style edge-directed 2x scaler (applied twice
//!   for 4x), meant for pixel art. Flat areas are copied, diagonal edges are
//!   smoothed.

/// Which upscaling filter to use.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum UpscaleFilter {
    Bicubic,
    Xbr,
}

impl UpscaleFilter {
    pub fn from_name(name: &str) -> Result<Self, ()> {
        match name {
            "bicubic" | "smooth" => Ok(Self::Bicubic),
            "xbr" | "pixel" => Ok(Self::Xbr),
            _ => Err(()),
        }
    }
}

/// Upscale an RGBA8 image by an integer factor. The result is
/// `width * factor` by `height * factor` pixels.
///
/// [UpscaleFilter::Xbr] only exists for factors 2 and 4; other factors fall
/// back to [UpscaleFilter::Bicubic].
pub fn upscale_rgba8(
    src: &[u8],
    width: u32,
    height: u32,
    factor: u32,
    filter: UpscaleFilter,
) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    assert_eq!(src.len(), w * h * 4);
    assert!(factor >= 1);
    if factor == 1 || w == 0 || h == 0 {
        return src.to_vec();
    }
    match (filter, factor) {
        (UpscaleFilter::Xbr, 2) => from_premultiplied(&xbr2x(&to_premultiplied(src), w, h)),
        (UpscaleFilter::Xbr, 4) => {
            let twice = xbr2x(&to_premultiplied(src), w, h);
            from_premultiplied(&xbr2x(&twice, w * 2, h * 2))
        }
        _ => bicubic(src, w, h, factor as usize),
    }
}

type Px = [f32; 4];

fn to_premultiplied(src: &[u8]) -> Vec<Px> {
    src.chunks_exact(4)
        .map(|p| {
            let a = p[3] as f32 / 255.0;
            [p[0] as f32 * a, p[1] as f32 * a, p[2] as f32 * a, p[3] as f32]
        })
        .collect()
}

fn from_premultiplied(px: &[Px]) -> Vec<u8> {
    let mut out = vec![0u8; px.len() * 4];
    for (p, o) in px.iter().zip(out.chunks_exact_mut(4)) {
        unpremultiply(*p, o);
    }
    out
}

#[inline]
fn unpremultiply(p: Px, out: &mut [u8]) {
    let a = p[3].clamp(0.0, 255.0);
    if a < 0.5 {
        out.copy_from_slice(&[0, 0, 0, 0]);
        return;
    }
    let inv = 255.0 / a;
    for c in 0..3 {
        out[c] = (p[c] * inv).round().clamp(0.0, 255.0) as u8;
    }
    out[3] = a.round() as u8;
}

/// Catmull-Rom weights for the four taps around a sample at fraction `t`.
fn catmull_rom(t: f32) -> [f32; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [
        (-t3 + 2.0 * t2 - t) * 0.5,
        (3.0 * t3 - 5.0 * t2 + 2.0) * 0.5,
        (-3.0 * t3 + 4.0 * t2 + t) * 0.5,
        (t3 - t2) * 0.5,
    ]
}

/// For each output phase (0..factor): offset of the first of the 4 taps
/// relative to `out_index / factor`, and their weights.
fn phases(factor: usize) -> Vec<(isize, [f32; 4])> {
    (0..factor)
        .map(|p| {
            let pos = (p as f32 + 0.5) / factor as f32 - 0.5;
            let (base, frac) = if pos < 0.0 { (-1, pos + 1.0) } else { (0, pos) };
            (base - 1, catmull_rom(frac))
        })
        .collect()
}

/// One 1-D Catmull-Rom tap set with the result clamped between the two
/// nearest samples (anti-ringing).
#[inline]
fn filter4(taps: [Px; 4], w: [f32; 4]) -> Px {
    let mut out = [0.0; 4];
    for c in 0..4 {
        let v = taps[0][c] * w[0] + taps[1][c] * w[1] + taps[2][c] * w[2] + taps[3][c] * w[3];
        let lo = taps[1][c].min(taps[2][c]);
        let hi = taps[1][c].max(taps[2][c]);
        out[c] = v.clamp(lo, hi);
    }
    // Keep colour <= alpha so unpremultiplying stays in range.
    for c in 0..3 {
        out[c] = out[c].min(out[3]);
    }
    out
}

/// Minimum length, in texels, of a straight hard alpha edge that is treated
/// as the border of a sprite packed in a texture atlas.
const SPRITE_EDGE_RUN: usize = 5;

/// Whether the alpha step between two neighbouring texels is a hard sprite
/// border: one side (nearly) fully transparent, the other clearly visible.
#[inline(always)]
fn hard_alpha_step(a: u8, b: u8) -> bool {
    (a.min(b) <= 4) & (a.max(b) >= 32)
}

/// Sprite borders in an atlas. `vertical[y * w + x]` is 1 for the border
/// between columns `x` and `x + 1` in row `y`; `horizontal[y * w + x]` for the
/// one between rows `y` and `y + 1` in column `x`. Only straight borders at
/// least [SPRITE_EDGE_RUN] texels long count, so curved silhouettes are
/// filtered as before.
struct SpriteEdges {
    vertical: Vec<u8>,
    horizontal: Vec<u8>,
}

impl SpriteEdges {
    /// [None] if there are none, e.g. in an opaque image.
    fn find(src: &[u8], w: usize, h: usize) -> Option<SpriteEdges> {
        let alpha: Vec<u8> = src.chunks_exact(4).map(|p| p[3]).collect();
        if alpha.iter().fold(255, |m, &a| m.min(a)) > 4 {
            return None;
        }
        // Mark every hard step, then drop the runs that are too short.
        let mut vertical = vec![0u8; w * h];
        for_rows_parallel(&mut vertical, w, |y, out| {
            let a = &alpha[y * w..][..w];
            for ((out, &a), &b) in out.iter_mut().zip(a).zip(&a[1..]) {
                *out = hard_alpha_step(a, b) as u8;
            }
        });
        let mut horizontal = vec![0u8; w * h];
        for_rows_parallel(&mut horizontal, w, |y, out| {
            if y + 1 == h {
                return;
            }
            let (a, b) = alpha[y * w..][..2 * w].split_at(w);
            for ((out, &a), &b) in out.iter_mut().zip(a).zip(b) {
                *out = hard_alpha_step(a, b) as u8;
            }
            // The runs are along the row here.
            let mut x = 0;
            while x < w {
                let start = x;
                while x < w && out[x] != 0 {
                    x += 1;
                }
                if x - start < SPRITE_EDGE_RUN {
                    out[start..x].fill(0);
                }
                x += 1;
            }
        });
        // Runs down the columns, a whole row at a time.
        let mut run = vec![0u32; w];
        for y in 0..=h {
            for (x, run) in run.iter_mut().enumerate() {
                if y < h && vertical[y * w + x] != 0 {
                    *run += 1;
                } else if *run > 0 {
                    if (*run as usize) < SPRITE_EDGE_RUN {
                        for yy in y - *run as usize..y {
                            vertical[yy * w + x] = 0;
                        }
                    }
                    *run = 0;
                }
            }
        }
        Some(SpriteEdges {
            vertical,
            horizontal,
        })
    }
}

/// Indices of the four taps starting at `first` (clamped to `0..n`), with
/// taps on the far side of a sprite border from the tap nearest the sample
/// (`nearest`, 1 or 2) moved back to the last texel inside the sprite, so
/// neighbouring sprites or the transparent gap between them don't bleed in.
/// `border(i)` says whether there is a border between `i` and `i + 1`.
#[inline]
fn tap_indices(
    first: isize,
    n: usize,
    nearest: usize,
    border: impl Fn(usize) -> bool,
) -> [usize; 4] {
    let mut idx = [0, 1, 2, 3].map(|i| (first + i as isize).clamp(0, n as isize - 1) as usize);
    for i in nearest + 1..4 {
        if idx[i] != idx[i - 1] && border(idx[i - 1]) {
            for j in i..4 {
                idx[j] = idx[i - 1];
            }
            break;
        }
    }
    for i in (0..nearest).rev() {
        if idx[i] != idx[i + 1] && border(idx[i]) {
            for j in 0..=i {
                idx[j] = idx[i + 1];
            }
            break;
        }
    }
    idx
}

/// Which of the four taps is the texel the output pixel at phase `p` lies in
/// (see [phases]: the taps start one texel before it, or two in the first
/// half).
fn nearest_tap(p: usize, factor: usize) -> usize {
    if (p as f32 + 0.5) / (factor as f32) < 0.5 {
        2
    } else {
        1
    }
}

/// How far the taps of an output pixel reach from its texel, in either
/// direction.
const REACH: usize = 2;

/// A row of premultiplied pixels, one slice per channel, so the compiler can
/// vectorize the filter loops.
#[derive(Clone)]
struct Planes([Vec<f32>; 4]);

impl Planes {
    fn new(len: usize) -> Planes {
        Planes([(); 4].map(|_| vec![0.0; len]))
    }
    fn get(&self, x: usize) -> Px {
        [0, 1, 2, 3].map(|c| self.0[c][x])
    }
    fn set(&mut self, x: usize, px: Px) {
        for c in 0..4 {
            self.0[c][x] = px[c];
        }
    }
}

struct Bicubic<'a> {
    src: &'a [u8],
    w: usize,
    h: usize,
    factor: usize,
    phases: Vec<(isize, [f32; 4])>,
    edges: Option<SpriteEdges>,
}

/// Puts together a channel's values for each output phase.
#[inline(always)]
fn interleave(phases: &[Planes], channel: usize, out: &mut [f32]) {
    if let [first, second] = phases {
        // 2x is the usual case, and the compiler can vectorize this.
        let pairs = first.0[channel].iter().zip(&second.0[channel]);
        for (out, (&a, &b)) in out.chunks_exact_mut(2).zip(pairs) {
            out.copy_from_slice(&[a, b]);
        }
        return;
    }
    for (p, phase) in phases.iter().enumerate() {
        for (out, &v) in out.chunks_exact_mut(phases.len()).zip(&phase.0[channel]) {
            out[p] = v;
        }
    }
}

/// Like [filter4], for one channel of a whole row. `alpha`: the row's
/// filtered alpha, for the colour channels.
#[inline(always)]
fn filter_row(taps: [&[f32]; 4], w: [f32; 4], alpha: Option<&[f32]>, out: &mut [f32]) {
    let n = out.len();
    let [t0, t1, t2, t3] = taps.map(|t| &t[..n]);
    for i in 0..n {
        let v = t0[i] * w[0] + t1[i] * w[1] + t2[i] * w[2] + t3[i] * w[3];
        out[i] = v.max(t1[i].min(t2[i])).min(t1[i].max(t2[i]));
    }
    if let Some(alpha) = alpha {
        for (out, &a) in out.iter_mut().zip(&alpha[..n]) {
            *out = out.min(a);
        }
    }
}

/// Like [unpremultiply], for a whole row.
#[inline(always)]
fn unpremultiply_row(row: &Planes, out: &mut [u8]) {
    let n = out.len() / 4;
    let [r, g, b, a] = [0, 1, 2, 3].map(|c| &row.0[c][..n]);
    // f32::round() (half away from zero), for values in 0..=255.
    let round = |v: f32| {
        // SAFETY: it is in range, the callers clamp it.
        let t = unsafe { v.to_int_unchecked::<i32>() };
        (t + (v - t as f32 >= 0.5) as i32) as u32
    };
    for (i, out) in out.chunks_exact_mut(4).enumerate() {
        let a = a[i].max(0.0).min(255.0);
        let visible = a >= 0.5;
        let inv = 255.0 / if visible { a } else { 1.0 };
        let colour = |v: f32| round(if visible { v * inv } else { 0.0 }.max(0.0).min(255.0));
        let a = round(if visible { a } else { 0.0 });
        // One 32-bit store: the compiler can vectorize this, unlike 4 bytes.
        let px = colour(r[i]) | colour(g[i]) << 8 | colour(b[i]) << 16 | a << 24;
        out.copy_from_slice(&px.to_le_bytes());
    }
}

impl Bicubic<'_> {
    /// Horizontal pass for source row `y`. `padded` and `phases` are scratch
    /// space.
    #[inline(always)]
    fn horizontal(&self, y: usize, padded: &mut Planes, phases: &mut [Planes], out: &mut Planes) {
        let (w, factor) = (self.w, self.factor);
        // Premultiply, and repeat the first and last texel at the ends.
        {
            let [r, g, b, a] = &mut padded.0;
            let [r, g, b, a] = [r, g, b, a].map(|v| &mut v[REACH..][..w]);
            let out = r.iter_mut().zip(g).zip(b).zip(a);
            for (p, (((r, g), b), a)) in self.src[y * w * 4..].chunks_exact(4).zip(out) {
                let p = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                let channel = |c: u32| (p >> (c * 8) & 0xff) as i32 as f32;
                let alpha = channel(3) / 255.0;
                *r = channel(0) * alpha;
                *g = channel(1) * alpha;
                *b = channel(2) * alpha;
                *a = channel(3);
            }
        }
        for plane in &mut padded.0 {
            let (first, last) = (plane[REACH], plane[REACH + w - 1]);
            plane[..REACH].fill(first);
            plane[REACH + w..].fill(last);
        }
        for (phase, &(off, wts)) in phases.iter_mut().zip(&self.phases) {
            for c in [3, 0, 1, 2] {
                let first = (REACH as isize + off) as usize;
                let taps = [0, 1, 2, 3].map(|t| &padded.0[c][first + t..]);
                let (colour, alpha) = phase.0.split_at_mut(3);
                if c == 3 {
                    filter_row(taps, wts, None, &mut alpha[0][..w]);
                } else {
                    filter_row(taps, wts, Some(&alpha[0]), &mut colour[c][..w]);
                }
            }
        }
        for (c, out) in out.0.iter_mut().enumerate() {
            interleave(phases, c, out);
        }
        // Do the pixels whose taps cross a sprite border again.
        let Some(edges) = &self.edges else { return };
        let borders = &edges.vertical[y * w..][..w];
        let mut done = 0;
        for (b, _) in borders.iter().enumerate().filter(|b| *b.1 != 0) {
            for x in b.saturating_sub(REACH - 1).max(done)..(b + REACH + 1).min(w) {
                for (p, &(off, wts)) in self.phases.iter().enumerate() {
                    let idx = tap_indices(x as isize + off, w, nearest_tap(p, factor), |x| {
                        borders[x] != 0
                    });
                    let taps = idx.map(|x| padded.get(REACH + x));
                    out.set(x * factor + p, filter4(taps, wts));
                }
                done = x + 1;
            }
        }
    }

    /// Upscale to the output rows starting at source row `y0`.
    #[inline(always)]
    fn rows(&self, y0: usize, out: &mut [u8]) {
        let (w, h, factor) = (self.w, self.h, self.factor);
        let ow = w * factor;
        let mut padded = Planes::new(w + 2 * REACH);
        let mut phases = vec![Planes::new(w); factor];
        let mut filtered = Planes::new(ow);
        // The last few horizontally filtered rows; row `y` is in `y % 8`.
        let mut horiz = vec![Planes::new(ow); 8];
        let mut have = y0.saturating_sub(REACH);
        for (i, out) in out.chunks_exact_mut(ow * 4).enumerate() {
            let (y, p) = (y0 + i / factor, i % factor);
            while have < (y + REACH + 1).min(h) {
                self.horizontal(have, &mut padded, &mut phases, &mut horiz[have % 8]);
                have += 1;
            }
            let (off, wts) = self.phases[p];
            let first = y as isize + off;
            let taps = [0, 1, 2, 3].map(|t| {
                &horiz[(first + t).clamp(0, h as isize - 1) as usize % 8]
            });
            let (colour, alpha) = filtered.0.split_at_mut(3);
            filter_row(taps.map(|t| &t.0[3][..]), wts, None, &mut alpha[0]);
            for (c, colour) in colour.iter_mut().enumerate() {
                filter_row(taps.map(|t| &t.0[c][..]), wts, Some(&alpha[0]), colour);
            }
            if let Some(edges) = &self.edges {
                let border = |y: usize, x: usize| edges.horizontal[y * w + x] != 0;
                let near = y.saturating_sub(REACH)..(y + REACH).min(h);
                for x in 0..w {
                    if !near.clone().any(|y| border(y, x)) {
                        continue;
                    }
                    let idx = tap_indices(first, h, nearest_tap(p, factor), |y| border(y, x));
                    for ox in x * factor..(x + 1) * factor {
                        let taps = idx.map(|y| horiz[y % 8].get(ox));
                        filtered.set(ox, filter4(taps, wts));
                    }
                }
            }
            unpremultiply_row(&filtered, out);
        }
    }

    /// [Self::rows] compiled for newer processors. The results are the same
    /// to the bit: only the vector size differs.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn rows_avx2(&self, y0: usize, out: &mut [u8]) {
        self.rows(y0, out)
    }
}

fn bicubic(src: &[u8], w: usize, h: usize, factor: usize) -> Vec<u8> {
    let job = Bicubic {
        src,
        w,
        h,
        factor,
        phases: phases(factor),
        edges: SpriteEdges::find(src, w, h),
    };
    let row_len = w * factor * factor * 4; // output of one source row
    let mut out = vec![0u8; h * row_len];
    // Small textures aren't worth starting threads for.
    let threads = if w * h < 128 * 128 { 1 } else { threads() };
    let rows_per_chunk = h.div_ceil(threads);
    let run = |i: usize, chunk: &mut [u8]| {
        let y0 = i * rows_per_chunk;
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") {
            // SAFETY: just checked.
            return unsafe { job.rows_avx2(y0, chunk) };
        }
        job.rows(y0, chunk)
    };
    if threads == 1 {
        run(0, &mut out);
    } else {
        std::thread::scope(|s| {
            for (i, chunk) in out.chunks_mut(rows_per_chunk * row_len).enumerate() {
                let run = &run;
                s.spawn(move || run(i, chunk));
            }
        });
    }
    out
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get()).min(8)
}

/// Run `f(row_index, row)` over all rows of `buf`, splitting the work across
/// threads for big images.
fn for_rows_parallel<T: Send, F>(buf: &mut [T], row_len: usize, f: F)
where
    F: Fn(usize, &mut [T]) + Sync,
{
    let rows = buf.len() / row_len;
    let threads = threads();
    if threads <= 1 || buf.len() < 256 * 1024 {
        for (y, row) in buf.chunks_exact_mut(row_len).enumerate() {
            f(y, row);
        }
        return;
    }
    let rows_per_chunk = rows.div_ceil(threads);
    std::thread::scope(|s| {
        for (chunk_idx, chunk) in buf.chunks_mut(rows_per_chunk * row_len).enumerate() {
            let f = &f;
            s.spawn(move || {
                for (i, row) in chunk.chunks_exact_mut(row_len).enumerate() {
                    f(chunk_idx * rows_per_chunk + i, row);
                }
            });
        }
    });
}

/// Perceptual distance between two premultiplied pixels (YUV + alpha).
#[inline]
fn dist(a: Px, b: Px) -> f32 {
    let (dr, dg, db, da) = (a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]);
    let y = 0.299 * dr + 0.587 * dg + 0.114 * db;
    let u = -0.169 * dr - 0.331 * dg + 0.5 * db;
    let v = 0.5 * dr - 0.419 * dg - 0.081 * db;
    48.0 * y.abs() + 7.0 * u.abs() + 6.0 * v.abs() + 48.0 * da.abs()
}

/// xBR (level 1) 2x scaler.
fn xbr2x(src: &[Px], w: usize, h: usize) -> Vec<Px> {
    let ow = w * 2;
    let mut out = vec![[0.0f32; 4]; ow * h * 2];
    let at = |x: isize, y: isize| -> Px {
        let x = x.clamp(0, w as isize - 1) as usize;
        let y = y.clamp(0, h as isize - 1) as usize;
        src[y * w + x]
    };
    for_rows_parallel(&mut out, ow, |oy, row| {
        let y = (oy / 2) as isize;
        // Mirror so that the corner being computed is always "bottom-right".
        let my: isize = if oy % 2 == 0 { -1 } else { 1 };
        for (ox, out) in row.iter_mut().enumerate() {
            let x = (ox / 2) as isize;
            let mx: isize = if ox % 2 == 0 { -1 } else { 1 };
            let p = |dx: isize, dy: isize| at(x + dx * mx, y + dy * my);
            let e = p(0, 0);
            let (b, c, d) = (p(0, -1), p(1, -1), p(-1, 0));
            let (f, g, hh, i) = (p(1, 0), p(-1, 1), p(0, 1), p(1, 1));
            let (f4, h5, i4, i5) = (p(2, 0), p(0, 2), p(2, 1), p(1, 2));
            let wd1 = dist(e, c) + dist(e, g) + dist(i, f4) + dist(i, h5) + 4.0 * dist(hh, f);
            let wd2 = dist(hh, d) + dist(hh, i5) + dist(f, i4) + dist(f, b) + 4.0 * dist(e, i);
            *out = if wd1 < wd2 {
                let new = if dist(e, f) <= dist(e, hh) { f } else { hh };
                [0, 1, 2, 3].map(|c| (e[c] + new[c]) * 0.5)
            } else {
                e
            };
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, px: [u8; 4]) -> Vec<u8> {
        px.iter()
            .copied()
            .cycle()
            .take((w * h * 4) as usize)
            .collect()
    }

    fn get(img: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        img[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn sizes_and_identity() {
        let img = solid(3, 5, [10, 20, 30, 255]);
        for filter in [UpscaleFilter::Bicubic, UpscaleFilter::Xbr] {
            assert_eq!(upscale_rgba8(&img, 3, 5, 1, filter), img);
            for factor in [2, 3, 4] {
                let out = upscale_rgba8(&img, 3, 5, factor, filter);
                assert_eq!(out.len(), (3 * 5 * factor * factor * 4) as usize);
                // A flat image stays flat.
                assert!(out.chunks_exact(4).all(|p| p == [10, 20, 30, 255]));
            }
        }
    }

    #[test]
    fn transparent_colour_does_not_bleed() {
        // Left half opaque red, right half fully transparent "green" garbage.
        let (w, h) = (8, 4);
        let mut img = Vec::new();
        for _y in 0..h {
            for x in 0..w {
                img.extend_from_slice(if x < 4 {
                    &[255, 0, 0, 255]
                } else {
                    &[0, 255, 0, 0]
                });
            }
        }
        for filter in [UpscaleFilter::Bicubic, UpscaleFilter::Xbr] {
            let out = upscale_rgba8(&img, w, h, 2, filter);
            for p in out.chunks_exact(4) {
                if p[3] > 0 {
                    assert_eq!(p[1], 0, "{filter:?} green bled: {p:?}");
                    assert_eq!(p[0], 255, "{filter:?} red changed: {p:?}");
                }
            }
        }
    }

    #[test]
    fn bicubic_has_no_ringing_and_keeps_edges() {
        // A hard vertical edge: black | white.
        let (w, h) = (8, 2);
        let mut img = Vec::new();
        for _y in 0..h {
            for x in 0..w {
                let v = if x < 4 { 0 } else { 255 };
                img.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let out = upscale_rgba8(&img, w, h, 2, UpscaleFilter::Bicubic);
        let ow = w * 2;
        // Far from the edge, values are exactly the source values (no
        // overshoot/undershoot halo next to the edge either).
        for x in 0..ow {
            let v = get(&out, ow, x, 1)[0];
            if x < 7 {
                assert_eq!(v, 0, "x={x}");
            } else if x > 8 {
                assert_eq!(v, 255, "x={x}");
            }
        }
        // Monotonic across the edge.
        for x in 1..ow {
            assert!(get(&out, ow, x, 1)[0] >= get(&out, ow, x - 1, 1)[0]);
        }
        // Sharper than bilinear: the two pixels next to the edge are closer
        // to their own side than bilinear's 25%/75% mix (64/191).
        assert!(get(&out, ow, 7, 1)[0] < 64);
        assert!(get(&out, ow, 8, 1)[0] > 191);
    }

    #[test]
    fn atlas_sprites_do_not_bleed_into_each_other() {
        // Two opaque 6x6 sprites side by side with a transparent column
        // between them, as in a texture atlas.
        let (w, h) = (13u32, 6u32);
        let mut img = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                img.extend_from_slice(match x {
                    0..=5 => &[200, 40, 40, 255],
                    6 => &[0, 0, 0, 0],
                    _ => &[40, 40, 200, 255],
                });
            }
        }
        let out = upscale_rgba8(&img, w, h, 4, UpscaleFilter::Bicubic);
        // Every upscaled texel of each sprite keeps the sprite's colour and
        // stays fully opaque, right up to its border.
        for y in 0..h * 4 {
            for x in 0..24 {
                assert_eq!(get(&out, w * 4, x, y), [200, 40, 40, 255], "{x},{y}");
            }
            for x in 24..28 {
                assert_eq!(get(&out, w * 4, x, y)[3], 0, "{x},{y}");
            }
            for x in 28..w * 4 {
                assert_eq!(get(&out, w * 4, x, y), [40, 40, 200, 255], "{x},{y}");
            }
        }
    }

    #[test]
    fn xbr_smooths_diagonals_but_not_straight_edges() {
        // Lower-left triangle white, rest black: a staircase diagonal.
        let n = 6;
        let mut img = Vec::new();
        for y in 0..n {
            for x in 0..n {
                let v = if x <= y { 255 } else { 0 };
                img.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let out = upscale_rgba8(&img, n, n, 2, UpscaleFilter::Xbr);
        let blended = out
            .chunks_exact(4)
            .filter(|p| p[0] != 0 && p[0] != 255)
            .count();
        assert!(blended > 0, "diagonal was not smoothed");

        // A straight vertical edge stays perfectly hard.
        let mut img = Vec::new();
        for _y in 0..n {
            for x in 0..n {
                let v = if x < 3 { 0 } else { 255 };
                img.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let out = upscale_rgba8(&img, n, n, 2, UpscaleFilter::Xbr);
        assert!(out.chunks_exact(4).all(|p| p[0] == 0 || p[0] == 255));
        let out4 = upscale_rgba8(&img, n, n, 4, UpscaleFilter::Xbr);
        assert_eq!(out4.len(), (n * n * 16 * 4) as usize);
    }
}
