//! In-game connection panel: ping, loss, traffic, sync and players, at four
//! detail levels (off, simple, detailed, full) cycled with the net stats hotkey (F2 by
//! default, rebindable in the launcher). Drawn over the game at
//! present time like the frame rate counter, in the same dark rounded box.

use super::{Detail, NetStats};
use crate::gles::gles11_raw as gles11;
use crate::gles::GLES;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::Instant;

static DETAIL: AtomicU8 = AtomicU8::new(0);

pub fn set_detail(d: Detail) {
    DETAIL.store(d as u8, Ordering::Relaxed);
}
pub fn detail() -> Detail {
    Detail::from_index(DETAIL.load(Ordering::Relaxed))
}

/// Next detail level.
pub fn cycle() {
    let d = detail().next();
    set_detail(d);
    log!("Multiplayer: connection panel {:?}", d);
}

fn ms(v: Option<f32>) -> String {
    v.map_or("-".into(), |v| format!("{:.0} ms", v))
}

fn rate(bytes: f32) -> String {
    if bytes >= 1024.0 * 1024.0 {
        format!("{:.1} MB/s", bytes / (1024.0 * 1024.0))
    } else if bytes >= 1024.0 {
        format!("{:.1} KB/s", bytes / 1024.0)
    } else {
        format!("{:.0} B/s", bytes)
    }
}

/// The panel's text lines for a detail level.
pub fn lines(s: &NetStats, d: Detail) -> Vec<String> {
    let mut l = Vec::new();
    match d {
        Detail::Off => {}
        Detail::Simple => {
            l.push(if s.host {
                format!("Host · ping {}", ms(s.ping))
            } else {
                format!("Ping {}", ms(s.ping))
            });
        }
        Detail::Detailed | Detail::Full => {
            l.push(format!("{} · {}", if s.host { "Host" } else { "Player" }, s.state));
            l.push(format!(
                "Ping {}  avg {}  jitter {}",
                ms(s.ping),
                ms(s.ping_avg),
                ms(s.jitter)
            ));
            l.push(format!("Loss {:.1}%", s.loss));
            l.push(format!("In {}  Out {}", rate(s.bytes_in), rate(s.bytes_out)));
            l.push(format!(
                "Sync {}",
                s.sync_age
                    .map_or("none yet".into(), |a| format!("{:.1} s ago ({} total)", a, s.syncs))
            ));
            l.push(format!(
                "Desyncs {} found, {} fixed{}",
                s.desyncs,
                s.repaired,
                s.last_resync
                    .map_or(String::new(), |a| format!(", last {:.0} s ago", a))
            ));
            if d == Detail::Full {
                l.push(format!("Msgs in {:.0}/s  out {:.0}/s", s.msgs_in, s.msgs_out));
                l.push(format!("Missed snapshots {}", s.sync_failures));
                l.push(format!("Protocol {}  Build {}", s.protocol, s.build));
                for (name, slot, ping, legit) in &s.players {
                    l.push(format!(
                        "P{} {}{}  {}",
                        slot,
                        name,
                        if *legit { " (legit)" } else { "" },
                        if *slot == 1 && s.host { "host".into() } else { ms(*ping) }
                    ));
                }
            }
        }
    }
    l
}

struct Picture {
    key: String,
    w: u32,
    h: u32,
    rgba: Vec<u8>,
    made: Instant,
}
static PICTURE: Mutex<Option<Picture>> = Mutex::new(None);

fn font() -> &'static rusttype::Font<'static> {
    static FONT: std::sync::OnceLock<rusttype::Font<'static>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        rusttype::Font::try_from_bytes(include_bytes!("../../touchHLE_fonts/Inter.ttf")).unwrap()
    })
}

/// Text lines and (when Full) a ping graph in a dark rounded box, as
/// premultiplied RGBA.
fn render(lines: &[String], graph: Option<&[f32]>, px: f32) -> (u32, u32, Vec<u8>) {
    use rusttype::{point, Scale};
    let font = font();
    let scale = Scale::uniform(px);
    let vm = font.v_metrics(scale);
    let line_h = (vm.ascent - vm.descent + px * 0.25).ceil();
    let width_of = |t: &str| {
        font.layout(t, scale, point(0.0, 0.0))
            .last()
            .map(|g| g.position().x + g.unpositioned().h_metrics().advance_width)
            .unwrap_or(0.0)
    };
    let text_w = lines.iter().map(|t| width_of(t)).fold(0.0f32, f32::max);
    let graph_h = if graph.is_some() { (px * 3.0).round() } else { 0.0 };
    let pad = (px * 0.6).round();
    let w = (text_w.max(if graph.is_some() { px * 12.0 } else { 0.0 }) + pad * 2.0).ceil() as u32;
    let h = (line_h * lines.len() as f32 + graph_h + pad * 2.0 + if graph.is_some() { pad * 0.5 } else { 0.0 }).ceil() as u32;
    let mut buf = vec![[0f32; 4]; (w * h) as usize];
    let r = 8.0f32;
    let (fw, fh) = (w as f32, h as f32);
    for y in 0..h {
        for x in 0..w {
            let (px_, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let cx = px_.clamp(r, fw - r);
            let cy = py.clamp(r, fh - r);
            let d = ((px_ - cx).powi(2) + (py - cy).powi(2)).sqrt();
            let a = 0.6 * (r - d + 0.5).clamp(0.0, 1.0);
            let base = 12.0 / 255.0;
            buf[(y * w + x) as usize] = [base * a, base * a, (base + 0.03) * a, a];
        }
    }
    let mut blend = |x: i32, y: i32, c: [f32; 3], a: f32| {
        if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
            return;
        }
        let p = &mut buf[(y as u32 * w + x as u32) as usize];
        let a = a.clamp(0.0, 1.0);
        *p = [
            c[0] * a + p[0] * (1.0 - a),
            c[1] * a + p[1] * (1.0 - a),
            c[2] * a + p[2] * (1.0 - a),
            a + p[3] * (1.0 - a),
        ];
    };
    for (i, t) in lines.iter().enumerate() {
        let base_y = pad + vm.ascent + line_h * i as f32;
        for g in font.layout(t, scale, point(pad, base_y)) {
            let Some(bb) = g.pixel_bounding_box() else { continue };
            g.draw(|gx, gy, v| blend(bb.min.x + gx as i32, bb.min.y + gy as i32, [1.0, 1.0, 1.0], v));
        }
    }
    if let Some(samples) = graph {
        let top = pad + line_h * lines.len() as f32 + pad * 0.5;
        let gw = w as f32 - pad * 2.0;
        // Faint baseline box.
        for x in 0..gw as i32 {
            blend(pad as i32 + x, (top + graph_h) as i32, [1.0, 1.0, 1.0], 0.25);
        }
        if !samples.is_empty() {
            let top_ms = samples.iter().copied().fold(50.0f32, f32::max) * 1.1;
            let n = samples.len().max(2);
            for (i, &s) in samples.iter().enumerate() {
                let x0 = pad + gw * i as f32 / (n - 1) as f32;
                let bh = (s / top_ms * graph_h).max(1.0);
                // Green under 80 ms, amber under 200, red above.
                let c = if s < 80.0 {
                    [0.35, 0.85, 0.45]
                } else if s < 200.0 {
                    [0.95, 0.75, 0.25]
                } else {
                    [0.95, 0.35, 0.3]
                };
                let bar_w = (gw / n as f32).max(1.0);
                for dx in 0..bar_w.ceil() as i32 {
                    for dy in 0..bh.ceil() as i32 {
                        blend(x0 as i32 + dx, (top + graph_h) as i32 - dy, c, 0.9);
                    }
                }
            }
        }
    }
    let rgba = buf
        .iter()
        .flat_map(|p| p.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8))
        .collect();
    (w, h, rgba)
}

/// Draws the panel if multiplayer is on and the panel is shown. Called at
/// the end of presenting a frame, with the frame's viewport set.
///
/// # Safety
/// The GLES context must be current.
pub unsafe fn draw(gles: &mut dyn GLES, viewport: (u32, u32, u32, u32)) {
    draw_label(gles, viewport);
    let d = detail();
    if d == Detail::Off {
        return;
    }
    let Some(stats) = super::net_stats() else {
        return;
    };
    let (vw, vh) = (viewport.2 as f32, viewport.3 as f32);
    // Text size follows the window so tiled or small windows stay readable.
    let px = ((vh * 0.019).clamp(9.0, 24.0) * crate::access::text_scale()).round();
    let mut pic = PICTURE.lock().unwrap();
    // Text changes a few times a second at most.
    let stale = pic.as_ref().is_none_or(|p| p.made.elapsed().as_millis() > 250);
    if stale {
        let text = lines(&stats, d);
        let key = format!("{:?}{}{}", d, px, text.join("\n"));
        if pic.as_ref().is_none_or(|p| p.key != key || d == Detail::Full) {
            let graph = (d == Detail::Full).then_some(stats.history.as_slice());
            let (w, h, rgba) = render(&text, graph, px);
            *pic = Some(Picture { key, w, h, rgba, made: Instant::now() });
        } else if let Some(p) = pic.as_mut() {
            p.made = Instant::now();
        }
    }
    let Some(pic) = pic.as_ref() else { return };
    let bw = pic.w as f32;
    // Top right, below the wave bar.
    blit(gles, (vw, vh), pic, (vw - px * 0.7 - bw, vh * 0.065));
}

/// "Watching", in the middle under the wave bar.
unsafe fn draw_label(gles: &mut dyn GLES, viewport: (u32, u32, u32, u32)) {
    static LABEL: Mutex<Option<Picture>> = Mutex::new(None);
    let Some((text, top)) = super::watch::label() else {
        return;
    };
    let (vw, vh) = (viewport.2 as f32, viewport.3 as f32);
    let px = (vh * 0.019).clamp(9.0, 24.0).round();
    let mut label = LABEL.lock().unwrap();
    let key = format!("{px}{text}");
    if label.as_ref().is_none_or(|p| p.key != key) {
        let (w, h, rgba) = render(&[text], None, px);
        *label = Some(Picture { key, w, h, rgba, made: Instant::now() });
    }
    let Some(pic) = label.as_ref() else { return };
    let at = (((vw - pic.w as f32) / 2.0).round(), (vh * top).round());
    blit(gles, (vw, vh), pic, at);
}

/// Draws a picture with its top left corner at (bx, by), in pixels.
unsafe fn blit(gles: &mut dyn GLES, (vw, vh): (f32, f32), pic: &Picture, (bx, by): (f32, f32)) {
    use gles11::types::*;
    let (bw, bh) = (pic.w as f32, pic.h as f32);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_levels_grow() {
        let s = NetStats {
            host: false,
            state: "Connected".into(),
            ping: Some(23.4),
            players: vec![("A".into(), 1, None, true), ("B".into(), 2, Some(30.0), false)],
            ..Default::default()
        };
        assert!(lines(&s, Detail::Off).is_empty());
        assert_eq!(lines(&s, Detail::Simple), vec!["Ping 23 ms".to_string()]);
        let d = lines(&s, Detail::Detailed).len();
        let f = lines(&s, Detail::Full).len();
        assert!(d >= 4 && f > d + 2);
        assert_eq!(Detail::Full.next(), Detail::Off);
    }
}
