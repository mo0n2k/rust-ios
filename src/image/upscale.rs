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
    let premul = to_premultiplied(src);
    match (filter, factor) {
        (UpscaleFilter::Xbr, 2) => from_premultiplied(&xbr2x(&premul, w, h)),
        (UpscaleFilter::Xbr, 4) => {
            let twice = xbr2x(&premul, w, h);
            from_premultiplied(&xbr2x(&twice, w * 2, h * 2))
        }
        _ => bicubic(&premul, w, h, factor as usize),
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
#[inline]
fn hard_alpha_step(a: f32, b: f32) -> bool {
    a.min(b) <= 4.0 && a.max(b) >= 32.0
}

/// Sprite borders in an atlas. `vertical[y * w + x]` marks the border between
/// columns `x` and `x + 1` in row `y`; `horizontal[y * w + x]` the border
/// between rows `y` and `y + 1` in column `x`. Only straight borders at least
/// [SPRITE_EDGE_RUN] texels long count, so curved silhouettes are filtered as
/// before.
struct SpriteEdges {
    vertical: Vec<bool>,
    horizontal: Vec<bool>,
}

impl SpriteEdges {
    fn find(src: &[Px], w: usize, h: usize) -> SpriteEdges {
        let a = |x: usize, y: usize| src[y * w + x][3];
        let mut vertical = vec![false; w * h];
        for x in 0..w.saturating_sub(1) {
            let mut y = 0;
            while y < h {
                let start = y;
                while y < h && hard_alpha_step(a(x, y), a(x + 1, y)) {
                    y += 1;
                }
                if y - start >= SPRITE_EDGE_RUN {
                    (start..y).for_each(|yy| vertical[yy * w + x] = true);
                }
                y += 1;
            }
        }
        let mut horizontal = vec![false; w * h];
        for y in 0..h.saturating_sub(1) {
            let mut x = 0;
            while x < w {
                let start = x;
                while x < w && hard_alpha_step(a(x, y), a(x, y + 1)) {
                    x += 1;
                }
                if x - start >= SPRITE_EDGE_RUN {
                    (start..x).for_each(|xx| horizontal[y * w + xx] = true);
                }
                x += 1;
            }
        }
        SpriteEdges {
            vertical,
            horizontal,
        }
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

fn bicubic(src: &[Px], w: usize, h: usize, factor: usize) -> Vec<u8> {
    let phases = phases(factor);
    let ow = w * factor;
    let oh = h * factor;
    let edges = SpriteEdges::find(src, w, h);
    // Which of the four taps is the texel the output pixel lies in (see
    // [phases]: the taps start one texel before it, or two in the first half).
    let nearest = |p: usize| {
        if (p as f32 + 0.5) / (factor as f32) < 0.5 {
            2
        } else {
            1
        }
    };

    // Horizontal pass: w*h -> ow*h
    let mut horiz = vec![[0.0f32; 4]; ow * h];
    for_rows_parallel(&mut horiz, ow, |y, row| {
        let src_row = &src[y * w..][..w];
        let border = |x: usize| edges.vertical[y * w + x];
        for (ox, out) in row.iter_mut().enumerate() {
            let (off, wts) = phases[ox % factor];
            let first = (ox / factor) as isize + off;
            let idx = tap_indices(first, w, nearest(ox % factor), border);
            *out = filter4(idx.map(|i| src_row[i]), wts);
        }
    });

    // Vertical pass: ow*h -> ow*oh, straight to RGBA8
    let mut out = vec![0u8; ow * oh * 4];
    for_rows_parallel(&mut out, ow * 4, |oy, row| {
        let (off, wts) = phases[oy % factor];
        let first = (oy / factor) as isize + off;
        let near = nearest(oy % factor);
        for (ox, out) in row.chunks_exact_mut(4).enumerate() {
            let sx = ox / factor;
            let idx = tap_indices(first, h, near, |y| edges.horizontal[y * w + sx]);
            let p = filter4(idx.map(|y| horiz[y * ow + ox]), wts);
            unpremultiply(p, out);
        }
    });
    out
}

/// Run `f(row_index, row)` over all rows of `buf`, splitting the work across
/// threads for big images.
fn for_rows_parallel<T: Send, F>(buf: &mut [T], row_len: usize, f: F)
where
    F: Fn(usize, &mut [T]) + Sync,
{
    let rows = buf.len() / row_len;
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(8);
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
