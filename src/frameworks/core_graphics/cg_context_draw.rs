/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Path drawing (lines, rectangles, ellipses, arcs, curves), stroke colour,
//! linear gradients, `CGLayer` and simple text (`CGContextSelectFont`).
//!
//! Shapes are flattened to polygons in device space and filled with a
//! scanline rasterizer (non-zero winding); strokes are drawn as one polygon
//! per segment. No anti-aliasing yet.

use super::cg_affine_transform::CGAffineTransformIdentity;
use super::cg_bitmap_context::CGBitmapContextDrawer;
use super::cg_color::CGColorRef;
use super::cg_color_space::CGColorSpaceRef;
use super::cg_context::{CGContextHostObject, CGContextRef};
use super::cg_image::CGImageRef;
use super::{cg_bitmap_context, cg_color, CGFloat, CGPoint, CGRect, CGSize};
use crate::dyld::{export_c_func, FunctionExports};
use crate::font::Font;
use crate::frameworks::core_foundation::CFTypeRef;
use crate::frameworks::uikit;
use crate::mem::{ConstPtr, ConstVoidPtr, GuestUSize, MutPtr};
use crate::objc::{objc_classes, release, ClassExports, HostObject};
use crate::Environment;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

type RGBA = (CGFloat, CGFloat, CGFloat, CGFloat);

pub struct DrawState {
    /// Finished and open subpaths, in device pixels.
    subpaths: Vec<Vec<(f32, f32)>>,
    closed: Vec<bool>,
    stroke_color: RGBA,
    line_width: CGFloat,
    alpha: CGFloat,
    font_bold: bool,
}
impl Default for DrawState {
    fn default() -> Self {
        DrawState {
            subpaths: Vec::new(),
            closed: Vec::new(),
            stroke_color: (0.0, 0.0, 0.0, 1.0),
            line_width: 1.0,
            alpha: 1.0,
            font_bold: false,
        }
    }
}

fn state(env: &mut Environment, c: CGContextRef) -> &mut DrawState {
    &mut env.objc.borrow_mut::<CGContextHostObject>(c).draw
}

fn to_device(env: &mut Environment, c: CGContextRef, x: CGFloat, y: CGFloat) -> (f32, f32) {
    let t = env.objc.borrow::<CGContextHostObject>(c).transform;
    let p = t.apply_to_point(CGPoint { x, y });
    (p.x, p.y)
}

fn move_to(env: &mut Environment, c: CGContextRef, x: CGFloat, y: CGFloat) {
    let p = to_device(env, c, x, y);
    let s = state(env, c);
    s.subpaths.push(vec![p]);
    s.closed.push(false);
}

fn line_to(env: &mut Environment, c: CGContextRef, x: CGFloat, y: CGFloat) {
    let p = to_device(env, c, x, y);
    let s = state(env, c);
    match s.subpaths.last_mut() {
        Some(sp) if !*s.closed.last().unwrap() => sp.push(p),
        _ => {
            s.subpaths.push(vec![p]);
            s.closed.push(false);
        }
    }
}

/// Current point in user space, if any (approximate: via inverse transform).
fn current_point(env: &mut Environment, c: CGContextRef) -> Option<CGPoint> {
    let t = env.objc.borrow::<CGContextHostObject>(c).transform;
    let s = &env.objc.borrow::<CGContextHostObject>(c).draw;
    let &(x, y) = s.subpaths.last()?.last()?;
    Some(t.invert().apply_to_point(CGPoint { x, y }))
}

fn CGContextBeginPath(env: &mut Environment, c: CGContextRef) {
    let s = state(env, c);
    s.subpaths.clear();
    s.closed.clear();
}
fn CGContextMoveToPoint(env: &mut Environment, c: CGContextRef, x: CGFloat, y: CGFloat) {
    move_to(env, c, x, y);
}
fn CGContextAddLineToPoint(env: &mut Environment, c: CGContextRef, x: CGFloat, y: CGFloat) {
    line_to(env, c, x, y);
}
fn CGContextClosePath(env: &mut Environment, c: CGContextRef) {
    let s = state(env, c);
    if let Some(cl) = s.closed.last_mut() {
        *cl = true;
    }
}
fn CGContextAddRect(env: &mut Environment, c: CGContextRef, r: CGRect) {
    let (x, y, w, h) = (r.origin.x, r.origin.y, r.size.width, r.size.height);
    move_to(env, c, x, y);
    line_to(env, c, x + w, y);
    line_to(env, c, x + w, y + h);
    line_to(env, c, x, y + h);
    CGContextClosePath(env, c);
}
fn add_ellipse(env: &mut Environment, c: CGContextRef, r: CGRect) {
    let (cx, cy) = (r.origin.x + r.size.width / 2.0, r.origin.y + r.size.height / 2.0);
    let (rx, ry) = (r.size.width / 2.0, r.size.height / 2.0);
    let n = 48;
    for i in 0..=n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        let (x, y) = (cx + rx * a.cos(), cy + ry * a.sin());
        if i == 0 {
            move_to(env, c, x, y);
        } else {
            line_to(env, c, x, y);
        }
    }
    CGContextClosePath(env, c);
}
fn CGContextAddEllipseInRect(env: &mut Environment, c: CGContextRef, r: CGRect) {
    add_ellipse(env, c, r);
}
fn CGContextAddArc(
    env: &mut Environment,
    c: CGContextRef,
    x: CGFloat,
    y: CGFloat,
    radius: CGFloat,
    start: CGFloat,
    end: CGFloat,
    clockwise: i32,
) {
    let tau = std::f32::consts::TAU;
    let mut sweep = end - start;
    if clockwise != 0 {
        while sweep > 0.0 {
            sweep -= tau;
        }
    } else {
        while sweep < 0.0 {
            sweep += tau;
        }
    }
    let n = ((sweep.abs() / tau) * 64.0).ceil().max(2.0) as i32;
    for i in 0..=n {
        let a = start + sweep * i as f32 / n as f32;
        let (px, py) = (x + radius * a.cos(), y + radius * a.sin());
        let has_current = current_point(env, c).is_some();
        if i == 0 && !has_current {
            move_to(env, c, px, py);
        } else {
            line_to(env, c, px, py);
        }
    }
}
fn CGContextAddArcToPoint(
    env: &mut Environment,
    c: CGContextRef,
    x1: CGFloat,
    y1: CGFloat,
    x2: CGFloat,
    y2: CGFloat,
    radius: CGFloat,
) {
    let Some(p0) = current_point(env, c) else {
        move_to(env, c, x1, y1);
        return;
    };
    // Tangent arc between the lines p0->p1 and p1->p2.
    let (ax, ay) = (p0.x - x1, p0.y - y1);
    let (bx, by) = (x2 - x1, y2 - y1);
    let (la, lb) = ((ax * ax + ay * ay).sqrt(), (bx * bx + by * by).sqrt());
    if la == 0.0 || lb == 0.0 || radius == 0.0 {
        line_to(env, c, x1, y1);
        return;
    }
    let (ux, uy, vx, vy) = (ax / la, ay / la, bx / lb, by / lb);
    let cos = (ux * vx + uy * vy).clamp(-1.0, 1.0);
    let angle = cos.acos();
    if angle.abs() < 1e-4 || (std::f32::consts::PI - angle).abs() < 1e-4 {
        line_to(env, c, x1, y1);
        return;
    }
    let dist = radius / (angle / 2.0).tan();
    let (t1x, t1y) = (x1 + ux * dist, y1 + uy * dist);
    let (t2x, t2y) = (x1 + vx * dist, y1 + vy * dist);
    let (bisx, bisy) = (ux + vx, uy + vy);
    let bl = (bisx * bisx + bisy * bisy).sqrt();
    let cd = radius / (angle / 2.0).sin();
    let (cx, cy) = (x1 + bisx / bl * cd, y1 + bisy / bl * cd);
    line_to(env, c, t1x, t1y);
    let a0 = (t1y - cy).atan2(t1x - cx);
    let a1 = (t2y - cy).atan2(t2x - cx);
    let mut sweep = a1 - a0;
    while sweep > std::f32::consts::PI {
        sweep -= std::f32::consts::TAU;
    }
    while sweep < -std::f32::consts::PI {
        sweep += std::f32::consts::TAU;
    }
    let n = 16;
    for i in 1..=n {
        let a = a0 + sweep * i as f32 / n as f32;
        line_to(env, c, cx + radius * a.cos(), cy + radius * a.sin());
    }
}
fn CGContextAddCurveToPoint(
    env: &mut Environment,
    c: CGContextRef,
    c1x: CGFloat,
    c1y: CGFloat,
    c2x: CGFloat,
    c2y: CGFloat,
    x: CGFloat,
    y: CGFloat,
) {
    let Some(p0) = current_point(env, c) else {
        move_to(env, c, x, y);
        return;
    };
    let n = 24;
    for i in 1..=n {
        let t = i as f32 / n as f32;
        let u = 1.0 - t;
        let (a, b, cc, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        line_to(
            env,
            c,
            a * p0.x + b * c1x + cc * c2x + d * x,
            a * p0.y + b * c1y + cc * c2y + d * y,
        );
    }
}

/// Fill polygons (device space) with non-zero winding.
fn fill_polygons(env: &mut Environment, c: CGContextRef, polys: &[Vec<(f32, f32)>], color: RGBA) {
    let alpha = state(env, c).alpha;
    let mut drawer = CGBitmapContextDrawer::new(&env.objc, &mut env.mem, c);
    drawer.set_color((color.0, color.1, color.2, color.3 * alpha));
    let color = drawer.rgb_fill_color();
    let (w, h) = (drawer.width() as i32, drawer.height() as i32);
    let mut edges = Vec::new();
    let (mut ymin, mut ymax) = (f32::MAX, f32::MIN);
    for poly in polys {
        if poly.len() < 3 {
            continue;
        }
        for i in 0..poly.len() {
            let a = poly[i];
            let b = poly[(i + 1) % poly.len()];
            if a.1 != b.1 {
                edges.push((a, b));
            }
            ymin = ymin.min(a.1);
            ymax = ymax.max(a.1);
        }
    }
    if edges.is_empty() {
        return;
    }
    let y0 = (ymin.floor() as i32).max(0);
    let y1 = (ymax.ceil() as i32).min(h);
    let mut xs: Vec<(f32, i32)> = Vec::new();
    for y in y0..y1 {
        let sy = y as f32 + 0.5;
        xs.clear();
        for &((ax, ay), (bx, by)) in &edges {
            let (lo, hi, dir) = if ay < by { (ay, by, 1) } else { (by, ay, -1) };
            if sy >= lo && sy < hi {
                let t = (sy - ay) / (by - ay);
                xs.push((ax + t * (bx - ax), dir));
            }
        }
        xs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        let mut winding = 0;
        for i in 0..xs.len() {
            let was_inside = winding != 0;
            winding += xs[i].1;
            if !was_inside && winding != 0 {
                // span starts at xs[i]; ends where winding returns to 0
                let start = xs[i].0;
                let mut wind = winding;
                let mut end = start;
                for x in xs.iter().skip(i + 1) {
                    wind += x.1;
                    if wind == 0 {
                        end = x.0;
                        break;
                    }
                }
                let xa = ((start - 0.5).ceil() as i32).max(0);
                let xb = ((end - 0.5).ceil() as i32).min(w);
                for x in xa..xb {
                    drawer.put_pixel((x, y), color, true);
                }
            }
        }
    }
}

fn stroke_polylines(
    env: &mut Environment,
    c: CGContextRef,
    lines: &[(Vec<(f32, f32)>, bool)],
    color: RGBA,
) {
    let (lw, t) = {
        let h = env.objc.borrow::<CGContextHostObject>(c);
        (h.draw.line_width, h.transform)
    };
    // Line width in device pixels (uniform scale assumed).
    let scale = (t.a * t.d - t.b * t.c).abs().sqrt();
    let half = (lw * scale / 2.0).max(0.5);
    let mut quads = Vec::new();
    for (pts, closed) in lines {
        let n = pts.len();
        let segs = if *closed { n } else { n.saturating_sub(1) };
        for i in 0..segs {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = (dx * dx + dy * dy).sqrt();
            if len == 0.0 {
                continue;
            }
            let (nx, ny) = (-dy / len * half, dx / len * half);
            // extend a little to join segments
            let (ex, ey) = (dx / len * half * 0.5, dy / len * half * 0.5);
            quads.push(vec![
                (a.0 + nx - ex, a.1 + ny - ey),
                (b.0 + nx + ex, b.1 + ny + ey),
                (b.0 - nx + ex, b.1 - ny + ey),
                (a.0 - nx - ex, a.1 - ny - ey),
            ]);
        }
    }
    // Each quad separately so overlaps don't cancel; draw in one pass by
    // filling them all (non-zero winding handles overlaps of same direction).
    for q in quads {
        fill_polygons(env, c, &[q], color);
    }
}

fn take_path(env: &mut Environment, c: CGContextRef) -> (Vec<Vec<(f32, f32)>>, Vec<bool>) {
    let s = state(env, c);
    (std::mem::take(&mut s.subpaths), std::mem::take(&mut s.closed))
}

fn fill_color(env: &mut Environment, c: CGContextRef) -> RGBA {
    env.objc.borrow::<CGContextHostObject>(c).rgb_fill_color
}

fn CGContextFillPath(env: &mut Environment, c: CGContextRef) {
    let (paths, _) = take_path(env, c);
    let color = fill_color(env, c);
    fill_polygons(env, c, &paths, color);
}
fn CGContextEOFillPath(env: &mut Environment, c: CGContextRef) {
    CGContextFillPath(env, c);
}
fn CGContextStrokePath(env: &mut Environment, c: CGContextRef) {
    let (paths, closed) = take_path(env, c);
    let color = state(env, c).stroke_color;
    let lines: Vec<_> = paths.into_iter().zip(closed).collect();
    stroke_polylines(env, c, &lines, color);
}
fn CGContextDrawPath(env: &mut Environment, c: CGContextRef, mode: i32) {
    // 0 fill, 1 eofill, 2 stroke, 3 fill+stroke, 4 eofill+stroke
    let (paths, closed) = take_path(env, c);
    if mode != 2 {
        let color = fill_color(env, c);
        fill_polygons(env, c, &paths, color);
    }
    if mode >= 2 {
        let color = state(env, c).stroke_color;
        let lines: Vec<_> = paths.into_iter().zip(closed).collect();
        stroke_polylines(env, c, &lines, color);
    }
}
fn CGContextClip(env: &mut Environment, c: CGContextRef) {
    // TODO: path clipping. The path is consumed, as in CG.
    take_path(env, c);
}
fn CGContextEOClip(env: &mut Environment, c: CGContextRef) {
    take_path(env, c);
}
fn CGContextFillEllipseInRect(env: &mut Environment, c: CGContextRef, r: CGRect) {
    let saved = take_path(env, c);
    add_ellipse(env, c, r);
    CGContextFillPath(env, c);
    let s = state(env, c);
    s.subpaths = saved.0;
    s.closed = saved.1;
}
fn CGContextStrokeEllipseInRect(env: &mut Environment, c: CGContextRef, r: CGRect) {
    let saved = take_path(env, c);
    add_ellipse(env, c, r);
    CGContextStrokePath(env, c);
    let s = state(env, c);
    s.subpaths = saved.0;
    s.closed = saved.1;
}
fn CGContextStrokeRect(env: &mut Environment, c: CGContextRef, r: CGRect) {
    let saved = take_path(env, c);
    CGContextAddRect(env, c, r);
    CGContextStrokePath(env, c);
    let s = state(env, c);
    s.subpaths = saved.0;
    s.closed = saved.1;
}
fn CGContextStrokeLineSegments(
    env: &mut Environment,
    c: CGContextRef,
    points: ConstPtr<CGPoint>,
    count: GuestUSize,
) {
    let mut lines = Vec::new();
    for i in (0..count / 2 * 2).step_by(2) {
        let a: CGPoint = env.mem.read(points + i);
        let b: CGPoint = env.mem.read(points + i + 1);
        lines.push((vec![to_device(env, c, a.x, a.y), to_device(env, c, b.x, b.y)], false));
    }
    let color = state(env, c).stroke_color;
    stroke_polylines(env, c, &lines, color);
}

fn CGContextSetLineWidth(env: &mut Environment, c: CGContextRef, w: CGFloat) {
    state(env, c).line_width = w;
}
fn CGContextSetLineCap(_env: &mut Environment, _c: CGContextRef, _cap: i32) {}
fn CGContextSetLineJoin(_env: &mut Environment, _c: CGContextRef, _join: i32) {}
fn CGContextSetAlpha(env: &mut Environment, c: CGContextRef, a: CGFloat) {
    state(env, c).alpha = a.clamp(0.0, 1.0);
}
fn CGContextSetShadow(_env: &mut Environment, _c: CGContextRef, _offset: CGSize, _blur: CGFloat) {
    // TODO: shadows aren't drawn.
}
fn CGContextSetRGBStrokeColor(
    env: &mut Environment,
    c: CGContextRef,
    r: CGFloat,
    g: CGFloat,
    b: CGFloat,
    a: CGFloat,
) {
    state(env, c).stroke_color = (r, g, b, a);
}
fn CGContextSetGrayStrokeColor(env: &mut Environment, c: CGContextRef, g: CGFloat, a: CGFloat) {
    state(env, c).stroke_color = (g, g, g, a);
}
fn CGContextSetStrokeColorWithColor(env: &mut Environment, c: CGContextRef, color: CGColorRef) {
    let rgba = cg_color::to_rgba(&env.objc, color);
    state(env, c).stroke_color = rgba;
}
fn CGContextSetStrokeColorSpace(_env: &mut Environment, _c: CGContextRef, _s: CGColorSpaceRef) {}
fn read_components(env: &mut Environment, comps: ConstPtr<CGFloat>) -> RGBA {
    // Assumes an RGB(A) colour space, the common case.
    let v: Vec<CGFloat> = (0..4).map(|i| env.mem.read(comps + i)).collect();
    (v[0], v[1], v[2], v[3])
}
fn CGContextSetStrokeColor(env: &mut Environment, c: CGContextRef, comps: ConstPtr<CGFloat>) {
    let rgba = read_components(env, comps);
    state(env, c).stroke_color = rgba;
}
fn CGContextSetFillColor(env: &mut Environment, c: CGContextRef, comps: ConstPtr<CGFloat>) {
    let rgba = read_components(env, comps);
    env.objc.borrow_mut::<CGContextHostObject>(c).rgb_fill_color = rgba;
}

// Gradients

pub struct Gradient {
    stops: Vec<(f32, RGBA)>,
}
impl HostObject for Gradient {}

pub type CGGradientRef = CFTypeRef;

fn CGGradientCreateWithColorComponents(
    env: &mut Environment,
    _space: CGColorSpaceRef,
    components: ConstPtr<CGFloat>,
    locations: ConstPtr<CGFloat>,
    count: GuestUSize,
) -> CGGradientRef {
    let mut stops = Vec::new();
    for i in 0..count {
        let base = components + i * 4;
        let rgba = (
            env.mem.read(base),
            env.mem.read(base + 1),
            env.mem.read(base + 2),
            env.mem.read(base + 3),
        );
        let loc = if locations.is_null() {
            if count > 1 { i as f32 / (count - 1) as f32 } else { 0.0 }
        } else {
            env.mem.read(locations + i)
        };
        stops.push((loc, rgba));
    }
    stops.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let isa = env.objc.get_known_class("_touchHLE_CGGradient", &mut env.mem);
    env.objc.alloc_object(isa, Box::new(Gradient { stops }), &mut env.mem)
}
fn CGGradientRetain(env: &mut Environment, g: CGGradientRef) -> CGGradientRef {
    if !g.is_null() {
        crate::objc::retain(env, g);
    }
    g
}
fn CGGradientRelease(env: &mut Environment, g: CGGradientRef) {
    if !g.is_null() {
        release(env, g);
    }
}
fn gradient_at(stops: &[(f32, RGBA)], t: f32) -> RGBA {
    if t <= stops[0].0 {
        return stops[0].1;
    }
    for w in stops.windows(2) {
        let (a, b) = (w[0], w[1]);
        if t <= b.0 {
            let f = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 0.0 };
            return (
                a.1 .0 + (b.1 .0 - a.1 .0) * f,
                a.1 .1 + (b.1 .1 - a.1 .1) * f,
                a.1 .2 + (b.1 .2 - a.1 .2) * f,
                a.1 .3 + (b.1 .3 - a.1 .3) * f,
            );
        }
    }
    stops.last().unwrap().1
}
fn CGContextDrawLinearGradient(
    env: &mut Environment,
    c: CGContextRef,
    gradient: CGGradientRef,
    start: CGPoint,
    end: CGPoint,
    options: u32,
) {
    let stops = env.objc.borrow::<Gradient>(gradient).stops.clone();
    if stops.is_empty() {
        return;
    }
    let s = to_device(env, c, start.x, start.y);
    let e = to_device(env, c, end.x, end.y);
    let (dx, dy) = (e.0 - s.0, e.1 - s.1);
    let len2 = dx * dx + dy * dy;
    let alpha = state(env, c).alpha;
    let mut drawer = CGBitmapContextDrawer::new(&env.objc, &mut env.mem, c);
    let (w, h) = (drawer.width() as i32, drawer.height() as i32);
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5 - s.0, y as f32 + 0.5 - s.1);
            let t = if len2 > 0.0 { (px * dx + py * dy) / len2 } else { 0.0 };
            if (t < 0.0 && options & 1 == 0) || (t > 1.0 && options & 2 == 0) {
                continue;
            }
            let col = gradient_at(&stops, t.clamp(0.0, 1.0));
            drawer.set_color((col.0, col.1, col.2, col.3 * alpha));
            let col = drawer.rgb_fill_color();
            drawer.put_pixel((x, y), col, true);
        }
    }
}

// CGLayer: an offscreen bitmap context.

pub struct Layer {
    context: CGContextRef,
    size: CGSize,
}
impl HostObject for Layer {}
pub type CGLayerRef = CFTypeRef;

fn CGLayerCreateWithContext(
    env: &mut Environment,
    _context: CGContextRef,
    size: CGSize,
    _aux: ConstVoidPtr,
) -> CGLayerRef {
    let space = super::cg_color_space::CGColorSpaceCreateDeviceRGB(env);
    let ctx = cg_bitmap_context::CGBitmapContextCreate(
        env,
        crate::mem::Ptr::null(),
        size.width.max(1.0) as GuestUSize,
        size.height.max(1.0) as GuestUSize,
        8,
        0,
        space,
        1, // kCGImageAlphaPremultipliedLast
    );
    super::cg_color_space::CGColorSpaceRelease(env, space);
    let isa = env.objc.get_known_class("_touchHLE_CGLayer", &mut env.mem);
    env.objc.alloc_object(isa, Box::new(Layer { context: ctx, size }), &mut env.mem)
}
fn CGLayerGetContext(env: &mut Environment, layer: CGLayerRef) -> CGContextRef {
    env.objc.borrow::<Layer>(layer).context
}
fn CGLayerGetSize(env: &mut Environment, layer: CGLayerRef) -> CGSize {
    env.objc.borrow::<Layer>(layer).size
}
fn CGLayerRelease(env: &mut Environment, layer: CGLayerRef) {
    if !layer.is_null() {
        release(env, layer);
    }
}
fn CGContextDrawLayerInRect(env: &mut Environment, c: CGContextRef, rect: CGRect, layer: CGLayerRef) {
    let ctx = env.objc.borrow::<Layer>(layer).context;
    let image: CGImageRef = cg_bitmap_context::CGBitmapContextCreateImage(env, ctx);
    cg_bitmap_context::draw_image(env, c, rect, image);
    super::cg_image::CGImageRelease(env, image);
}
fn CGContextDrawLayerAtPoint(env: &mut Environment, c: CGContextRef, p: CGPoint, layer: CGLayerRef) {
    let size = env.objc.borrow::<Layer>(layer).size;
    CGContextDrawLayerInRect(env, c, CGRect { origin: p, size }, layer);
}

// Text

static FONTS: OnceLock<(Font, Font)> = OnceLock::new();

fn CGContextSelectFont(
    env: &mut Environment,
    c: CGContextRef,
    name: ConstPtr<u8>,
    size: CGFloat,
    _encoding: i32,
) {
    let name = env.mem.cstr_at_utf8(name).unwrap_or("").to_lowercase();
    let host = env.objc.borrow_mut::<CGContextHostObject>(c);
    host.font_size = size;
    host.draw.font_bold = name.contains("bold");
}
fn CGContextShowTextAtPoint(
    env: &mut Environment,
    c: CGContextRef,
    x: CGFloat,
    y: CGFloat,
    text: ConstPtr<u8>,
    length: GuestUSize,
) {
    let bytes = env.mem.bytes_at(text, length).to_vec();
    let text: String = bytes.iter().map(|&b| b as char).collect(); // MacRoman ~ Latin-1
    let (font_size, bold, transform) = {
        let h = env.objc.borrow::<CGContextHostObject>(c);
        (h.font_size, h.draw.font_bold, h.text_transform.unwrap_or(CGAffineTransformIdentity))
    };
    let fonts = FONTS.get_or_init(|| (Font::sans_regular(), Font::sans_bold()));
    let font = if bold { &fonts.1 } else { &fonts.0 };
    let glyphs: Vec<_> = text.encode_utf16().map(|u| font.glyph_id_for_char(u)).collect();
    let mut drawer = CGBitmapContextDrawer::new(&env.objc, &mut env.mem, c);
    let fill = drawer.rgb_fill_color();
    font.draw_glyphs(font_size, glyphs, (x, y), transform, |g| {
        uikit::ui_font::draw_font_glyph(&mut drawer, g, fill, None, None)
    });
}

// Colours and images

static COMPONENT_BUFFERS: Mutex<Option<HashMap<u32, u32>>> = Mutex::new(None);

fn CGColorGetComponents(env: &mut Environment, color: CGColorRef) -> ConstPtr<CGFloat> {
    let (r, g, b, a) = cg_color::to_rgba(&env.objc, color);
    let key = color.to_bits();
    let ptr = {
        let mut map = COMPONENT_BUFFERS.lock().unwrap();
        map.get_or_insert_with(HashMap::new).get(&key).copied()
    };
    let ptr: MutPtr<CGFloat> = match ptr {
        Some(p) => crate::mem::Ptr::from_bits(p),
        None => {
            let p = env.mem.alloc(16).cast();
            COMPONENT_BUFFERS.lock().unwrap().as_mut().unwrap().insert(key, p.to_bits());
            p
        }
    };
    for (i, v) in [r, g, b, a].into_iter().enumerate() {
        env.mem.write(ptr + i as GuestUSize, v);
    }
    ptr.cast_const()
}
fn CGColorGetNumberOfComponents(_env: &mut Environment, _color: CGColorRef) -> GuestUSize {
    4
}
fn CGImageGetBitmapInfo(_env: &mut Environment, _image: CGImageRef) -> u32 {
    3 // kCGImageAlphaLast: touchHLE images are straight-alpha RGBA
}

pub const CLASSES: ClassExports = objc_classes! {
(env, this, _cmd);
@implementation _touchHLE_CGGradient: NSObject
@end
@implementation _touchHLE_CGLayer: NSObject
- (())dealloc {
    let ctx = env.objc.borrow::<Layer>(this).context;
    super::cg_context::CGContextRelease(env, ctx);
    env.objc.dealloc_object(this, &mut env.mem)
}
@end
};

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(CGContextBeginPath(_)),
    export_c_func!(CGContextMoveToPoint(_, _, _)),
    export_c_func!(CGContextAddLineToPoint(_, _, _)),
    export_c_func!(CGContextClosePath(_)),
    export_c_func!(CGContextAddRect(_, _)),
    export_c_func!(CGContextAddEllipseInRect(_, _)),
    export_c_func!(CGContextAddArc(_, _, _, _, _, _, _)),
    export_c_func!(CGContextAddArcToPoint(_, _, _, _, _, _)),
    export_c_func!(CGContextAddCurveToPoint(_, _, _, _, _, _, _)),
    export_c_func!(CGContextFillPath(_)),
    export_c_func!(CGContextEOFillPath(_)),
    export_c_func!(CGContextStrokePath(_)),
    export_c_func!(CGContextDrawPath(_, _)),
    export_c_func!(CGContextClip(_)),
    export_c_func!(CGContextEOClip(_)),
    export_c_func!(CGContextFillEllipseInRect(_, _)),
    export_c_func!(CGContextStrokeEllipseInRect(_, _)),
    export_c_func!(CGContextStrokeRect(_, _)),
    export_c_func!(CGContextStrokeLineSegments(_, _, _)),
    export_c_func!(CGContextSetLineWidth(_, _)),
    export_c_func!(CGContextSetLineCap(_, _)),
    export_c_func!(CGContextSetLineJoin(_, _)),
    export_c_func!(CGContextSetAlpha(_, _)),
    export_c_func!(CGContextSetShadow(_, _, _)),
    export_c_func!(CGContextSetRGBStrokeColor(_, _, _, _, _)),
    export_c_func!(CGContextSetGrayStrokeColor(_, _, _)),
    export_c_func!(CGContextSetStrokeColorWithColor(_, _)),
    export_c_func!(CGContextSetStrokeColorSpace(_, _)),
    export_c_func!(CGContextSetStrokeColor(_, _)),
    export_c_func!(CGContextSetFillColor(_, _)),
    export_c_func!(CGGradientCreateWithColorComponents(_, _, _, _)),
    export_c_func!(CGGradientRetain(_)),
    export_c_func!(CGGradientRelease(_)),
    export_c_func!(CGContextDrawLinearGradient(_, _, _, _, _)),
    export_c_func!(CGLayerCreateWithContext(_, _, _)),
    export_c_func!(CGLayerGetContext(_)),
    export_c_func!(CGLayerGetSize(_)),
    export_c_func!(CGLayerRelease(_)),
    export_c_func!(CGContextDrawLayerInRect(_, _, _)),
    export_c_func!(CGContextDrawLayerAtPoint(_, _, _)),
    export_c_func!(CGContextSelectFont(_, _, _, _)),
    export_c_func!(CGContextShowTextAtPoint(_, _, _, _, _)),
    export_c_func!(CGColorGetComponents(_)),
    export_c_func!(CGColorGetNumberOfComponents(_)),
    export_c_func!(CGImageGetBitmapInfo(_)),
];
