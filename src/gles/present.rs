/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Utilities for presenting frames to the window using an abstract OpenGL ES
//! implementation.

use super::gles11_raw as gles11; // constants and types only
use super::GLES;
use crate::matrix::Matrix;
use std::time::{Duration, Instant};

pub struct FpsCounter {
    time: std::time::Instant,
    frames: u32,
}
impl FpsCounter {
    pub fn start() -> Self {
        FpsCounter {
            time: Instant::now(),
            frames: 0,
        }
    }

    pub fn count_frame(&mut self, label: std::fmt::Arguments<'_>) {
        self.frames += 1;
        let now = Instant::now();
        let duration = now - self.time;
        if duration >= Duration::from_secs(1) {
            self.time = now;
            echo!(
                "touchHLE: {} FPS: {:.2}",
                label,
                std::mem::take(&mut self.frames) as f32 / duration.as_secs_f32()
            );
        }
    }
}

/// Present the the latest frame (e.g. the app's splash screen or rendering
/// output), provided as a texture bound to `GL_TEXTURE_2D`, by drawing it on
/// the window. It may be rotated, scaled and/or letterboxed as necessary. The
/// virtual cursor is also drawn if it should be currently visible.
///
/// The provided context must be current.
pub unsafe fn present_frame(
    gles: &mut dyn GLES,
    viewport: (u32, u32, u32, u32),
    rotation_matrix: Matrix<2>,
    virtual_cursor_visible_at: Option<(f32, f32, bool)>,
) {
    // While this is a generic utility, it is closely tied to
    // crate::frameworks::opengles::eagl::present_renderbuffer, which handles
    // backing up and restoring OpenGL ES state that this function might touch,
    // so these need to be updated in tandem.

    use gles11::types::*;

    // Draw the quad
    gles.Viewport(
        viewport.0 as _,
        viewport.1 as _,
        viewport.2 as _,
        viewport.3 as _,
    );
    gles.ClearColor(0.0, 0.0, 0.0, 1.0);
    gles.Clear(gles11::COLOR_BUFFER_BIT | gles11::DEPTH_BUFFER_BIT | gles11::STENCIL_BUFFER_BIT);
    gles.BindBuffer(gles11::ARRAY_BUFFER, 0);
    let vertices: [f32; 12] = [
        -1.0, -1.0, -1.0, 1.0, 1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0,
    ];
    gles.EnableClientState(gles11::VERTEX_ARRAY);
    gles.VertexPointer(2, gles11::FLOAT, 0, vertices.as_ptr() as *const GLvoid);
    let tex_coords: [f32; 12] = [0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    gles.EnableClientState(gles11::TEXTURE_COORD_ARRAY);
    gles.TexCoordPointer(2, gles11::FLOAT, 0, tex_coords.as_ptr() as *const GLvoid);
    let matrix = Matrix::<4>::from(&rotation_matrix);
    gles.MatrixMode(gles11::TEXTURE);
    gles.LoadMatrixf(matrix.columns().as_ptr() as *const _);
    gles.Enable(gles11::TEXTURE_2D);
    let colors = crate::access::begin_colors();
    gles.DrawArrays(gles11::TRIANGLES, 0, 6);
    if colors {
        crate::access::end_colors();
    }
    // clean this up so we don't need to worry about it in e.g. Core Animation
    gles.LoadIdentity();

    // Display virtual cursor
    if let Some((x, y, pressed)) = virtual_cursor_visible_at {
        let (vx, vy, vw, vh) = viewport;
        let x = x - vx as f32;
        let y = y - vy as f32;

        gles.DisableClientState(gles11::TEXTURE_COORD_ARRAY);
        gles.Disable(gles11::TEXTURE_2D);

        gles.Enable(gles11::BLEND);
        gles.BlendFunc(gles11::ONE, gles11::ONE_MINUS_SRC_ALPHA);
        gles.Color4f(0.0, 0.0, 0.0, if pressed { 2.0 / 3.0 } else { 1.0 / 3.0 });

        let radius = 10.0;

        let mut vertices = vertices;
        for i in (0..vertices.len()).step_by(2) {
            vertices[i] = (vertices[i] * radius + x) / (vw as f32 / 2.0) - 1.0;
            vertices[i + 1] = 1.0 - (vertices[i + 1] * radius + y) / (vh as f32 / 2.0);
        }
        gles.VertexPointer(2, gles11::FLOAT, 0, vertices.as_ptr() as *const GLvoid);
        gles.DrawArrays(gles11::TRIANGLES, 0, 6);
    }

    draw_fps_overlay(gles, viewport);
    crate::p2p::overlay::draw(gles, viewport);
    crate::quit_prompt::draw(gles, viewport);
    crate::gamepad::picture((viewport.2 as f32, viewport.3 as f32), |pic, at| {
        // Only its place counts, so the look is any.
        let look = FpsOverlay {
            corner: 0,
            scale: 1.0,
            color: 0,
            background: 0.0,
        };
        draw_picture(gles, viewport, &look, pic, Some(at))
    });
}

/// Settings for the on-screen frame rate counter (`--show-fps`).
#[derive(Clone, Copy, Debug)]
pub struct FpsOverlay {
    /// 0 top left, 1 top right, 2 bottom left, 3 bottom right.
    pub corner: u8,
    /// Size of one font pixel, in window pixels.
    pub scale: f32,
    /// Text colour, 0xRRGGBB.
    pub color: u32,
    /// Opacity of the dark box behind the text, 0 to 1.
    pub background: f32,
}

pub static FPS_OVERLAY: std::sync::Mutex<Option<FpsOverlay>> = std::sync::Mutex::new(None);

/// Count a presented frame and draw the performance overlay if it is shown.
/// Called at the end of [present_frame], with its viewport still set.
unsafe fn draw_fps_overlay(gles: &mut dyn GLES, viewport: (u32, u32, u32, u32)) {
    // Without --show-fps the overlay can still be toggled on (F1), with the
    // default look.
    let mut o = FPS_OVERLAY.lock().unwrap().unwrap_or(FpsOverlay {
        corner: 0,
        scale: 3.0,
        color: 0xffffff,
        background: 0.75,
    });
    o.scale *= crate::access::text_scale();
    let view = (viewport.2 as f32, viewport.3 as f32);
    crate::perf_overlay::waves::picture(view, |pic, at| {
        draw_picture(gles, viewport, &o, pic, Some(at))
    });
    crate::perf_overlay::combat::pictures(view, |pic, at| {
        draw_picture(gles, viewport, &o, pic, Some(at))
    });
    let _ = crate::perf_overlay::frame(&o, view, |pic, at| {
        draw_picture(gles, viewport, &o, pic, at)
    });
    // "Saved", at the bottom left: nothing of the game's is there. On the
    // other side when the frame rate counter has that corner.
    if let Some(pic) = crate::perf_overlay::save_note(&o) {
        let corner = if o.corner == 2 { 3 } else { 2 };
        draw_picture(gles, viewport, &FpsOverlay { corner, ..o }, &pic, None);
    }
}

/// Draw the overlay picture at `at` (top-left, viewport pixels), or in the
/// [FpsOverlay] corner.
unsafe fn draw_picture(
    gles: &mut dyn GLES,
    viewport: (u32, u32, u32, u32),
    o: &FpsOverlay,
    pic: &crate::perf_overlay::Picture,
    at: Option<(f32, f32)>,
) {
    use gles11::types::*;
    let (vw, vh) = (viewport.2 as f32, viewport.3 as f32);
    let (bw, bh) = (pic.w as f32, pic.h as f32);
    let margin = 10.0;
    let (bx, by) = at.unwrap_or((
        if o.corner & 1 == 0 { margin } else { vw - margin - bw },
        if o.corner < 2 { margin } else { vh - margin - bh },
    ));
    let (x0, x1) = (bx / (vw / 2.0) - 1.0, (bx + bw) / (vw / 2.0) - 1.0);
    let (y0, y1) = (1.0 - by / (vh / 2.0), 1.0 - (by + bh) / (vh / 2.0));
    let verts: [f32; 12] = [x0, y0, x1, y0, x0, y1, x1, y0, x1, y1, x0, y1];
    let tex: [f32; 12] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0];

    let mut old_tex: GLint = 0;
    gles.GetIntegerv(gles11::TEXTURE_BINDING_2D, &mut old_tex);
    let mut t: GLuint = 0;
    gles.GenTextures(1, &mut t);
    gles.BindTexture(gles11::TEXTURE_2D, t);
    gles.TexParameteri(gles11::TEXTURE_2D, gles11::TEXTURE_MIN_FILTER, gles11::LINEAR as _);
    gles.TexParameteri(gles11::TEXTURE_2D, gles11::TEXTURE_MAG_FILTER, gles11::LINEAR as _);
    gles.TexParameteri(gles11::TEXTURE_2D, gles11::TEXTURE_WRAP_S, gles11::CLAMP_TO_EDGE as _);
    gles.TexParameteri(gles11::TEXTURE_2D, gles11::TEXTURE_WRAP_T, gles11::CLAMP_TO_EDGE as _);
    gles.TexImage2D(
        gles11::TEXTURE_2D,
        0,
        gles11::RGBA as _,
        pic.w as _,
        pic.h as _,
        0,
        gles11::RGBA,
        gles11::UNSIGNED_BYTE,
        pic.rgba.as_ptr() as *const GLvoid,
    );
    gles.MatrixMode(gles11::TEXTURE);
    gles.LoadIdentity();
    gles.Enable(gles11::TEXTURE_2D);
    gles.Enable(gles11::BLEND);
    gles.BlendFunc(gles11::ONE, gles11::ONE_MINUS_SRC_ALPHA);
    gles.Color4f(1.0, 1.0, 1.0, 1.0);
    gles.EnableClientState(gles11::VERTEX_ARRAY);
    gles.EnableClientState(gles11::TEXTURE_COORD_ARRAY);
    gles.VertexPointer(2, gles11::FLOAT, 0, verts.as_ptr() as *const GLvoid);
    gles.TexCoordPointer(2, gles11::FLOAT, 0, tex.as_ptr() as *const GLvoid);
    gles.DrawArrays(gles11::TRIANGLES, 0, 6);
    gles.DeleteTextures(1, &t);
    gles.BindTexture(gles11::TEXTURE_2D, old_tex as GLuint);
}
