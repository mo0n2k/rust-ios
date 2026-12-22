/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `touchHLE --gl-selftest`: draws made-up textures the way Spice Bandits
//! draws its towers and checks the pixels. For systems we can't play the game
//! on, like GitHub's Mac machines.
//!
//! The game uploads textures in one context and draws them in another. Its
//! tower sheet is by far the biggest RGBA one (2048x2048, or 4096x4096 with
//! 2x texture upscaling).

use crate::frameworks::opengles::texture_upscale::{tex_image_2d, Settings};
use crate::gles::gles11_raw as gl;
use crate::gles::{create_gles1_ctx_no_parent_stack, GLES};
use crate::image::upscale::UpscaleFilter;
use crate::window::Window;

/// A soft pattern, so upscaling barely changes a pixel: (r, g, b, a).
fn pattern(x: usize, y: usize) -> [u8; 4] {
    [(x / 16) as u8 / 2 + 64, (y / 16) as u8 / 2 + 64, 200, 255]
}

struct Case {
    size: usize,
    format: u32,
    factor: u32,
    name: u32,
}

unsafe fn upload(g: &mut dyn GLES, c: &mut Case) {
    let bpp = if c.format == gl::RGB { 3 } else { 4 };
    let mut data = Vec::with_capacity(c.size * c.size * bpp);
    for y in 0..c.size {
        for x in 0..c.size {
            data.extend_from_slice(&pattern(x, y)[..bpp]);
        }
    }
    g.PixelStorei(gl::UNPACK_ALIGNMENT, 1);
    g.GenTextures(1, &mut c.name);
    g.BindTexture(gl::TEXTURE_2D, c.name);
    for (p, v) in [
        (gl::TEXTURE_MIN_FILTER, gl::LINEAR),
        (gl::TEXTURE_MAG_FILTER, gl::LINEAR),
        (gl::TEXTURE_WRAP_S, gl::CLAMP_TO_EDGE),
        (gl::TEXTURE_WRAP_T, gl::CLAMP_TO_EDGE),
    ] {
        g.TexParameteri(gl::TEXTURE_2D, p, v as _);
    }
    let size = c.size as i32;
    let settings = Settings {
        factor: c.factor,
        filter: UpscaleFilter::Bicubic,
    };
    if c.factor < 2
        || !tex_image_2d(
            g,
            settings,
            gl::TEXTURE_2D,
            0,
            c.format as _,
            size,
            size,
            c.format,
            gl::UNSIGNED_BYTE,
            Some(&data),
        )
    {
        g.TexImage2D(
            gl::TEXTURE_2D,
            0,
            c.format as _,
            size,
            size,
            0,
            c.format,
            gl::UNSIGNED_BYTE,
            data.as_ptr().cast(),
        );
    }
}

/// Draws a small part of the texture and returns the worst pixel error.
unsafe fn draw(g: &mut dyn GLES, c: &Case, at: usize) -> (i32, [u8; 4]) {
    g.ClearColor(0.0, 0.0, 0.0, 0.0);
    g.Clear(gl::COLOR_BUFFER_BIT);
    g.Enable(gl::TEXTURE_2D);
    g.Enable(gl::BLEND);
    g.BlendFunc(gl::ONE, gl::ONE_MINUS_SRC_ALPHA);
    g.Color4f(1.0, 1.0, 1.0, 1.0);
    g.BindTexture(gl::TEXTURE_2D, c.name);
    let (a, b) = (at as f32 / c.size as f32, (at + 64) as f32 / c.size as f32);
    #[rustfmt::skip]
    let v: [f32; 16] = [
        -1.0, -1.0, a, a,  1.0, -1.0, b, a,
        -1.0, 1.0, a, b,  1.0, 1.0, b, b,
    ];
    g.EnableClientState(gl::VERTEX_ARRAY);
    g.EnableClientState(gl::TEXTURE_COORD_ARRAY);
    g.VertexPointer(2, gl::FLOAT, 16, v.as_ptr().cast());
    g.TexCoordPointer(2, gl::FLOAT, 16, v.as_ptr().add(2).cast());
    g.DrawArrays(gl::TRIANGLE_STRIP, 0, 4);
    let mut px = [0u8; 64 * 64 * 4];
    g.PixelStorei(gl::PACK_ALIGNMENT, 1);
    g.ReadPixels(
        0,
        0,
        64,
        64,
        gl::RGBA,
        gl::UNSIGNED_BYTE,
        px.as_mut_ptr().cast(),
    );
    let mut worst = 0;
    for y in 0..64 {
        for x in 0..64 {
            let want = pattern(at + x, at + y);
            for k in 0..3 {
                let got = px[(y * 64 + x) * 4 + k];
                worst = worst.max((got as i32 - want[k] as i32).abs());
            }
        }
    }
    let mid = (32 * 64 + 32) * 4;
    (worst, px[mid..mid + 4].try_into().unwrap())
}

pub fn run(options: &crate::options::Options) -> Result<(), String> {
    let mut window = Window::new("GL self-test", None, None, options);
    // The compositor's context, the game's and its loader's, as in the game.
    let mut drawer = create_gles1_ctx_no_parent_stack(&mut window, options);
    let mut fbo_tex = 0;
    unsafe {
        let mut g = drawer.make_current(&mut window);
        let g = &mut *g;
        let (mut fb, mut rb) = (0, 0);
        g.GenFramebuffersOES(1, &mut fb);
        g.BindFramebufferOES(gl::FRAMEBUFFER_OES, fb);
        g.GenRenderbuffersOES(1, &mut rb);
        g.BindRenderbufferOES(gl::RENDERBUFFER_OES, rb);
        g.RenderbufferStorageOES(gl::RENDERBUFFER_OES, gl::RGBA8_OES, 64, 64);
        g.FramebufferRenderbufferOES(
            gl::FRAMEBUFFER_OES,
            gl::COLOR_ATTACHMENT0_OES,
            gl::RENDERBUFFER_OES,
            rb,
        );
        g.Viewport(0, 0, 64, 64);
        g.GenTextures(1, &mut fbo_tex);
    }
    window.set_share_with_current_context(true);
    let mut loader = create_gles1_ctx_no_parent_stack(&mut window, options);
    let mut failed = 0;
    let mut cases = vec![];
    for (size, format, factor) in [
        (64, gl::RGBA, 2),
        (512, gl::RGBA, 2),
        (1024, gl::RGBA, 2),
        (2048, gl::RGB, 2),
        (2048, gl::RGBA, 1),
        (2048, gl::RGBA, 2),
        (64, gl::RGBA, 2),
    ] {
        let mut c = Case {
            size,
            format,
            factor,
            name: 0,
        };
        unsafe { upload(&mut *loader.make_current(&mut window), &mut c) };
        cases.push(c);
    }
    for round in 0..2 {
        for c in &cases {
            for at in [0, c.size / 2, c.size - 64] {
                let (worst, mid) =
                    unsafe { draw(&mut *drawer.make_current(&mut window), c, at) };
                let ok = worst <= 6;
                failed += !ok as i32;
                echo!(
                    "GL self-test, round {}: {}x{} format {:#x} x{} at {}: {} (worst error {}, middle pixel {:?})",
                    round, c.size, c.size, c.format, c.factor, at,
                    if ok { "ok" } else { "WRONG" }, worst, mid
                );
            }
        }
    }
    if failed > 0 {
        return Err(format!("GL self-test: {failed} pictures came out wrong."));
    }
    echo!("GL self-test passed.");
    Ok(())
}
