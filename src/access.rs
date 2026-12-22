/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Accessibility in the game: colours for colour-blind players, bigger text in
//! our overlays and a larger mouse cursor. Each is a choice on the launcher's
//! Extras page and arrives as an environment variable (0 = off):
//!
//! - `TOUCHHLE_COLORS`: 1 deuteranopia, 2 protanopia, 3 tritanopia.
//! - `TOUCHHLE_TEXT_SIZE`: 1 large, 2 extra large.
//! - `TOUCHHLE_CURSOR`: 1 large, 2 extra large. The launcher's cursor too.
//!
//! The colours are a fragment shader on the quad that puts the finished frame
//! on the window ([crate::gles::present]), so the game draws as it always did.
//! Without a choice no shader is made and nothing is copied.

use sdl2::sys;
use std::cell::RefCell;
use std::sync::OnceLock;
use touchHLE_gl_bindings::gl21compat as gl;

type Mat = [[f32; 3]; 3];

fn choice(var: &str) -> u8 {
    std::env::var(var)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

/// How much bigger the text of our overlays is.
pub fn text_scale() -> f32 {
    static SCALE: OnceLock<f32> = OnceLock::new();
    *SCALE.get_or_init(|| match choice("TOUCHHLE_TEXT_SIZE") {
        0 => 1.0,
        1 => 1.3,
        _ => 1.6,
    })
}

// ---- colours ----

/// What a dichromat sees of a colour (Machado, Oliveira and Fernandes 2009,
/// full severity). Every row adds up to 1, so greys stay grey.
fn seen(kind: u8) -> Option<Mat> {
    Some(match kind {
        1 => [
            [0.367322, 0.860646, -0.227968],
            [0.280085, 0.672501, 0.047413],
            [-0.011820, 0.042940, 0.968881],
        ],
        2 => [
            [0.152286, 1.052583, -0.204868],
            [0.114503, 0.786281, 0.099216],
            [-0.003882, -0.048116, 1.051998],
        ],
        3 => [
            [1.255528, -0.076749, -0.178779],
            [-0.078411, 0.930809, 0.147602],
            [0.004733, 0.691367, 0.303900],
        ],
        _ => return None,
    })
}

/// The colour change that helps: what the player can't see of a colour is
/// moved into the channels they can ("daltonizing").
fn helped(kind: u8) -> Option<Mat> {
    let seen = seen(kind)?;
    let shift: Mat = if kind == 3 {
        [[1.0, 0.0, 0.7], [0.0, 1.0, 0.7], [0.0, 0.0, 0.0]]
    } else {
        [[0.0, 0.0, 0.0], [0.7, 1.0, 0.0], [0.7, 0.0, 1.0]]
    };
    let one = |r: usize, c: usize| if r == c { 1.0 } else { 0.0 };
    let mut out = [[0.0; 3]; 3];
    for (r, row) in out.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = one(r, c)
                + (0..3)
                    .map(|k| shift[r][k] * (one(k, c) - seen[k][c]))
                    .sum::<f32>();
        }
    }
    Some(out)
}

fn colors() -> Option<&'static Mat> {
    static MAT: OnceLock<Option<Mat>> = OnceLock::new();
    MAT.get_or_init(|| helped(choice("TOUCHHLE_COLORS")))
        .as_ref()
}

/// Whether the desktop OpenGL layer is needed, for its shaders.
pub fn needs_shaders() -> bool {
    colors().is_some()
}

const UNIFORM: &[u8] = b"touchHLE_colors\0";
const VERTEX: &str = "#version 120
void main() {
    gl_TexCoord[0] = gl_TextureMatrix[0] * gl_MultiTexCoord0;
    gl_Position = ftransform();
}
";
const FRAGMENT: &str = "#version 120
uniform sampler2D frame;
uniform mat3 touchHLE_colors;
void main() {
    vec3 c = texture2D(frame, gl_TexCoord[0].st).rgb;
    gl_FragColor = vec4(clamp(touchHLE_colors * c, 0.0, 1.0), 1.0);
}
";

thread_local! {
    /// The program of each GL context, 0 where it could not be made.
    static PROGRAMS: RefCell<Vec<(usize, u32)>> = const { RefCell::new(Vec::new()) };
}

/// Turn the colour change on for the next draw call. Returns whether it is on,
/// and then [end_colors] must follow.
///
/// # Safety
/// A GL context must be current.
pub unsafe fn begin_colors() -> bool {
    let Some(mat) = colors() else {
        return false;
    };
    let context = sys::SDL_GL_GetCurrentContext() as usize;
    let program = PROGRAMS.with_borrow_mut(|list| {
        let known = list.iter().position(|&(c, _)| c == context);
        if let Some(i) = known {
            let p = list[i].1;
            // A new context can have the address of one that is gone.
            if p == 0
                || gl::IsProgram(p) == gl::TRUE
                    && gl::GetUniformLocation(p, UNIFORM.as_ptr() as *const _) >= 0
            {
                return p;
            }
            list.remove(i);
        }
        let p = build().unwrap_or_else(|e| {
            log!("Colours for colour blindness are not available: {}", e);
            0
        });
        list.push((context, p));
        p
    });
    if program == 0 {
        return false;
    }
    gl::UseProgram(program);
    let at = gl::GetUniformLocation(program, UNIFORM.as_ptr() as *const _);
    // Rows first, so it is transposed.
    gl::UniformMatrix3fv(at, 1, gl::TRUE, mat.as_ptr() as *const f32);
    true
}

/// Back to the fixed functions that the rest of presenting uses.
///
/// # Safety
/// Only after [begin_colors] returned true, with the same context.
pub unsafe fn end_colors() {
    gl::UseProgram(0);
}

unsafe fn build() -> Result<u32, String> {
    if !gl::CreateShader::is_loaded() || !gl::UniformMatrix3fv::is_loaded() {
        return Err("no shaders in this OpenGL".into());
    }
    let program = gl::CreateProgram();
    for (kind, text) in [(gl::VERTEX_SHADER, VERTEX), (gl::FRAGMENT_SHADER, FRAGMENT)] {
        let shader = gl::CreateShader(kind);
        let (ptr, len) = (text.as_ptr() as *const _, text.len() as i32);
        gl::ShaderSource(shader, 1, &ptr, &len);
        gl::CompileShader(shader);
        let mut ok = 0;
        gl::GetShaderiv(shader, gl::COMPILE_STATUS, &mut ok);
        if ok == 0 {
            let mut log = [0u8; 512];
            let mut n = 0;
            gl::GetShaderInfoLog(shader, 512, &mut n, log.as_mut_ptr() as *mut _);
            gl::DeleteShader(shader);
            gl::DeleteProgram(program);
            let n = (n.max(0) as usize).min(log.len());
            return Err(String::from_utf8_lossy(&log[..n]).into_owned());
        }
        gl::AttachShader(program, shader);
        // It goes with the program.
        gl::DeleteShader(shader);
    }
    gl::LinkProgram(program);
    let mut ok = 0;
    gl::GetProgramiv(program, gl::LINK_STATUS, &mut ok);
    if ok == 0 {
        gl::DeleteProgram(program);
        return Err("the shader did not link".into());
    }
    Ok(program)
}

// ---- cursor ----

/// The cursor for the game's window, from `TOUCHHLE_CURSOR`.
pub fn game_cursor() {
    let size = choice("TOUCHHLE_CURSOR");
    if size > 0 {
        set_cursor(size);
    }
}

/// Use a larger arrow (1 large, 2 extra large), or the system's own (0). SDL's
/// video must be running.
pub fn set_cursor(size: u8) {
    use sdl2::mouse::Cursor;
    use sdl2::pixels::PixelFormatEnum;
    use sdl2::surface::Surface;
    if size == 0 {
        // SAFETY: SDL's own default cursor, which it keeps.
        unsafe { sys::SDL_SetCursor(sys::SDL_GetDefaultCursor()) };
        return;
    }
    let side = if size == 1 { 48 } else { 72 };
    let mut px = arrow(side);
    let cursor = Surface::from_data(&mut px, side, side, side * 4, PixelFormatEnum::ABGR8888)
        .map_err(|e| e.to_string())
        .and_then(|s| Cursor::from_surface(s, 1, 1));
    match cursor {
        Ok(c) => {
            c.set();
            // It has to outlive its use, which is until the program ends.
            std::mem::forget(c);
        }
        Err(e) => {
            log!("Could not make the larger cursor: {}", e);
        }
    }
}

/// A white arrow with a black edge, `side` x `side`, RGBA.
fn arrow(side: u32) -> Vec<u8> {
    const SHAPE: [(f32, f32); 7] = [
        (0.0, 0.0),
        (0.0, 17.0),
        (4.0, 13.2),
        (6.6, 19.2),
        (9.2, 18.1),
        (6.7, 12.2),
        (12.2, 12.2),
    ];
    // Distance to the shape's edge, and whether the point is inside.
    let look = |x: f32, y: f32| {
        let (mut near, mut inside) = (f32::MAX, false);
        for i in 0..SHAPE.len() {
            let ((ax, ay), (bx, by)) = (SHAPE[i], SHAPE[(i + 1) % SHAPE.len()]);
            let (dx, dy) = (bx - ax, by - ay);
            let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            near = near.min((x - ax - t * dx).hypot(y - ay - t * dy));
            if (ay > y) != (by > y) && x < ax + (y - ay) / dy * dx {
                inside = !inside;
            }
        }
        (near, inside)
    };
    let unit = side as f32 / 21.5;
    let mut out = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            const N: usize = 4;
            let (mut white, mut solid) = (0.0, 0.0);
            for i in 0..N * N {
                let part = |k: usize| (k as f32 + 0.5) / N as f32;
                let (sx, sy) = (x as f32 + part(i % N), y as f32 + part(i / N));
                let (near, inside) = look(sx / unit - 0.9, sy / unit - 0.9);
                if inside || near < 0.9 {
                    solid += 1.0;
                    white += if inside && near > 0.35 { 1.0 } else { 0.0 };
                }
            }
            let light = if solid > 0.0 {
                white / solid * 255.0
            } else {
                0.0
            };
            let alpha = solid / (N * N) as f32 * 255.0;
            out.extend([light as u8, light as u8, light as u8, alpha as u8]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(m: &Mat, c: [f32; 3]) -> [f32; 3] {
        [0, 1, 2].map(|r| (0..3).map(|k| m[r][k] * c[k]).sum::<f32>().clamp(0.0, 1.0))
    }

    #[test]
    fn colors_keep_greys_and_tell_apart_more() {
        assert!(helped(0).is_none() && helped(4).is_none());
        // Pairs that look alike with each kind of colour blindness.
        let pairs = [
            (1, [0.8, 0.3, 0.1], [0.42, 0.5, 0.1]),
            (2, [0.8, 0.2, 0.1], [0.25, 0.35, 0.1]),
            (3, [0.2, 0.5, 0.9], [0.2, 0.75, 0.3]),
        ];
        for (kind, a, b) in pairs {
            let (seen, help) = (seen(kind).unwrap(), helped(kind).unwrap());
            for grey in [0.0, 0.5, 1.0] {
                for v in apply(&help, [grey; 3]) {
                    assert!((v - grey).abs() < 0.01, "{kind} {grey} {v}");
                }
            }
            let apart = |a: [f32; 3], b: [f32; 3]| {
                let (a, b) = (apply(&seen, a), apply(&seen, b));
                (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
            };
            let (before, after) = (apart(a, b), apart(apply(&help, a), apply(&help, b)));
            assert!(after > before, "{kind}: {before} -> {after}");
        }
    }

    #[test]
    fn arrow_points_at_its_corner() {
        let px = arrow(48);
        let at = |x: usize, y: usize| &px[(y * 48 + x) * 4..][..4];
        assert!(at(2, 2)[3] > 200, "the tip is solid");
        assert_eq!(at(6, 20), [255, 255, 255, 255]);
        assert_eq!(at(47, 2)[3], 0);
    }
}
