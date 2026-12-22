/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! GL diagnostics for the GLES1-on-GL2 layer, written to the game log.
//!
//! Drivers differ (Apple's GL 2.1 runs on Metal), so a log from a machine we
//! can't test on should say what the driver gave us and where it complained:
//! - the driver strings and the real depth, stencil and alpha bits, once;
//! - the first GL error seen after each call site;
//! - every distinct framebuffer status, renderbuffer and texture format;
//! - the GL state of each distinct draw call (arrays, types, strides,
//!   buffers, texture, blend, alpha and depth state), up to [MAX_DRAWS].
//!
//! Everything is deduplicated, so a log only grows by a few hundred lines.
//! `TOUCHHLE_GL_DIAG=0` turns it all off.
use super::gl21;
use super::gl21::types::*;
use std::collections::HashSet;
use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

/// Most distinct draw-call states to log. After that, draws are not inspected.
const MAX_DRAWS: usize = 400;
/// Most lines of each other kind.
const MAX_OTHER: usize = 200;

struct Seen {
    errors: HashSet<&'static str>,
    draws: HashSet<u64>,
    other: HashSet<String>,
}

fn seen() -> &'static Mutex<Seen> {
    static SEEN: OnceLock<Mutex<Seen>> = OnceLock::new();
    SEEN.get_or_init(|| {
        Mutex::new(Seen {
            errors: HashSet::new(),
            draws: HashSet::new(),
            other: HashSet::new(),
        })
    })
}

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("TOUCHHLE_GL_DIAG").map_or(true, |v| v != "0"))
}

static DRAWS_FULL: AtomicBool = AtomicBool::new(false);
static DRAW_COUNT: AtomicU64 = AtomicU64::new(0);

/// Log `line` once (deduplicated, capped).
fn once(line: String) {
    let mut s = seen().lock().unwrap();
    if s.other.len() < MAX_OTHER && s.other.insert(line.clone()) {
        drop(s);
        log!("{}", line);
    }
}

fn error_name(e: GLenum) -> &'static str {
    match e {
        gl21::INVALID_ENUM => "INVALID_ENUM",
        gl21::INVALID_VALUE => "INVALID_VALUE",
        gl21::INVALID_OPERATION => "INVALID_OPERATION",
        gl21::STACK_OVERFLOW => "STACK_OVERFLOW",
        gl21::STACK_UNDERFLOW => "STACK_UNDERFLOW",
        gl21::OUT_OF_MEMORY => "OUT_OF_MEMORY",
        gl21::INVALID_FRAMEBUFFER_OPERATION_EXT => "INVALID_FRAMEBUFFER_OPERATION",
        _ => "unknown",
    }
}

/// Check glGetError after a call and log the first error at each call site.
/// `detail` is only built when there is something to log.
pub unsafe fn check(site: &'static str, detail: impl FnOnce() -> String) {
    if !enabled() {
        return;
    }
    let e = gl21::GetError();
    if e == gl21::NO_ERROR {
        return;
    }
    // Drain any further queued errors so they aren't blamed on the next call.
    for _ in 0..8 {
        if gl21::GetError() == gl21::NO_ERROR {
            break;
        }
    }
    if seen().lock().unwrap().errors.insert(site) {
        log!(
            "GL error {:#x} {} first seen after {}({}) [only the first per call is logged]",
            e,
            error_name(e),
            site,
            detail()
        );
    }
}

unsafe fn get_i(pname: GLenum) -> GLint {
    let mut v: GLint = 0;
    gl21::GetIntegerv(pname, &mut v);
    v
}
unsafe fn get_f(pname: GLenum) -> GLfloat {
    let mut v: GLfloat = 0.0;
    gl21::GetFloatv(pname, &mut v);
    v
}
unsafe fn string(name: GLenum) -> String {
    let p = gl21::GetString(name);
    if p.is_null() {
        return "?".into();
    }
    CStr::from_ptr(p as *const _).to_string_lossy().into_owned()
}

/// Once per process: driver strings, default framebuffer bits and limits.
pub unsafe fn report_context() {
    static DONE: AtomicBool = AtomicBool::new(false);
    if !enabled() || DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    let ext = string(gl21::EXTENSIONS);
    let has = |n: &str| {
        if ext.split(' ').any(|e| e == n) {
            "yes"
        } else {
            "no"
        }
    };
    log!(
        "GL info: version \"{}\", vendor \"{}\", renderer \"{}\", GLSL \"{}\"",
        string(gl21::VERSION),
        string(gl21::VENDOR),
        string(gl21::RENDERER),
        string(gl21::SHADING_LANGUAGE_VERSION)
    );
    log!(
        "GL window framebuffer: red {} green {} blue {} alpha {} depth {} stencil {} samples {}; max texture {}, max texture units {}",
        get_i(gl21::RED_BITS),
        get_i(gl21::GREEN_BITS),
        get_i(gl21::BLUE_BITS),
        get_i(gl21::ALPHA_BITS),
        get_i(gl21::DEPTH_BITS),
        get_i(gl21::STENCIL_BITS),
        get_i(gl21::SAMPLES),
        get_i(gl21::MAX_TEXTURE_SIZE),
        get_i(gl21::MAX_TEXTURE_UNITS),
    );
    log!(
        "GL extensions: framebuffer_object {}, packed_depth_stencil {}, texture_non_power_of_two {}, texture_env_combine {}, texture_env_dot3 {}, ES2_compatibility {}",
        has("GL_EXT_framebuffer_object"),
        has("GL_EXT_packed_depth_stencil"),
        has("GL_ARB_texture_non_power_of_two"),
        has("GL_ARB_texture_env_combine"),
        has("GL_ARB_texture_env_dot3"),
        has("GL_ARB_ES2_compatibility"),
    );
    check("context setup", String::new);
}

/// After glCheckFramebufferStatus: log each distinct result with the bound
/// framebuffer's real bits (the app's own depth buffer lives here).
pub unsafe fn framebuffer_status(status: GLenum) {
    if !enabled() {
        return;
    }
    let fb = get_i(gl21::FRAMEBUFFER_BINDING_EXT);
    let state = if status == gl21::FRAMEBUFFER_COMPLETE_EXT {
        "complete".to_string()
    } else {
        format!("INCOMPLETE {status:#x}")
    };
    once(format!(
        "GL framebuffer {} is {}: red {} green {} blue {} alpha {} depth {} stencil {}",
        fb,
        state,
        get_i(gl21::RED_BITS),
        get_i(gl21::GREEN_BITS),
        get_i(gl21::BLUE_BITS),
        get_i(gl21::ALPHA_BITS),
        get_i(gl21::DEPTH_BITS),
        get_i(gl21::STENCIL_BITS),
    ));
}

/// Log a distinct format-ish event (renderbuffer storage, texture upload).
pub fn note(line: String) {
    if enabled() {
        once(line);
    }
}

/// Note which GL context does `kind` of work (the first time per context).
/// Cheap enough to call on every draw.
pub fn context(kind: &'static str) {
    if !enabled() {
        return;
    }
    static LAST_DRAW: AtomicUsize = AtomicUsize::new(0);
    static LAST_UPLOAD: AtomicUsize = AtomicUsize::new(0);
    let ctx = unsafe { sdl2_sys::SDL_GL_GetCurrentContext() } as usize;
    let last = if kind == "draws" {
        &LAST_DRAW
    } else {
        &LAST_UPLOAD
    };
    if last.swap(ctx, Ordering::Relaxed) != ctx {
        once(format!("GL {kind} happen in context {ctx:#x}"));
    }
}

/// Textures at least this wide are followed from upload to draw on macOS, or
/// anywhere with `TOUCHHLE_GL_DIAG=2`. Reading them back takes a moment, once.
const BIG: GLsizei = 2048;
/// Different draws to log per big texture: another part of the picture, or
/// the same part going from invisible to faded to solid.
const BIG_DRAWS: usize = 16;
/// A big texture that still has draws to log.
struct Big {
    tex: GLint,
    /// The different draws logged so far.
    draws: Vec<String>,
    /// The picture, kept until the first draw in case the driver lost it.
    pixels: Vec<u8>,
}
static BIG_TEXTURES: Mutex<Vec<Big>> = Mutex::new(Vec::new());
static BIG_LEFT: AtomicUsize = AtomicUsize::new(0);

fn follow_big() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        enabled() && (cfg!(target_os = "macos") || std::env::var("TOUCHHLE_GL_DIAG").is_ok_and(|v| v == "2"))
    })
}

fn visible_percent(rgba: &[u8]) -> f32 {
    let seen = rgba.chunks_exact(4).filter(|p| p[3] != 0).count();
    seen as f32 * 400.0 / rgba.len().max(1) as f32
}

/// After a big RGBA picture was uploaded: log how much of it is visible.
pub unsafe fn big_upload(width: GLsizei, height: GLsizei, pixels: *const GLvoid) {
    if !follow_big() || width < BIG || height < BIG || pixels.is_null() {
        return;
    }
    let data = std::slice::from_raw_parts(pixels.cast::<u8>(), width as usize * height as usize * 4);
    let tex = get_i(gl21::TEXTURE_BINDING_2D);
    let mut list = BIG_TEXTURES.lock().unwrap();
    list.retain(|t| t.tex != tex);
    list.push(Big {
        tex,
        draws: Vec::new(),
        pixels: data.to_vec(),
    });
    BIG_LEFT.store(list.len(), Ordering::Relaxed);
    log!(
        "GL big texture {} uploaded: {}x{}, {:.1}% visible",
        tex,
        width,
        height,
        visible_percent(data)
    );
}

/// Before a draw: for the first draws with a big texture, log what the driver
/// really holds and where the corners end up on the screen (-1 to 1). If the
/// driver lost the picture on its way from the other context, send it again.
pub unsafe fn big_draw(first: GLint, count: GLsizei) {
    if BIG_LEFT.load(Ordering::Relaxed) == 0 || gl21::IsEnabled(gl21::TEXTURE_2D) != gl21::TRUE {
        return;
    }
    let tex = get_i(gl21::TEXTURE_BINDING_2D);
    let mut list = BIG_TEXTURES.lock().unwrap();
    let Some(i) = list.iter().position(|t| t.tex == tex) else {
        return;
    };
    let (mut mv, mut pr, mut color) = ([0f32; 16], [0f32; 16], [0f32; 4]);
    gl21::GetFloatv(gl21::MODELVIEW_MATRIX, mv.as_mut_ptr());
    gl21::GetFloatv(gl21::PROJECTION_MATRIX, pr.as_mut_ptr());
    gl21::GetFloatv(gl21::CURRENT_COLOR, color.as_mut_ptr());
    let mul = |m: &[f32; 16], v: [f32; 4]| -> [f32; 4] {
        std::array::from_fn(|r| (0..4).map(|c| m[c * 4 + r] * v[c]).sum())
    };
    // Only plain float arrays in the app's memory, which is what games use.
    let read = |ty, size, stride, ptr, buf, i: usize| -> Option<[f32; 4]> {
        let n = get_i(size) as usize;
        if get_i(ty) as GLenum != gl21::FLOAT || get_i(buf) != 0 || !(2..=4).contains(&n) {
            return None;
        }
        let step = match get_i(stride) {
            0 => n * 4,
            s => s as usize,
        };
        let mut p: *mut GLvoid = std::ptr::null_mut();
        #[allow(clippy::unnecessary_mut_passed)]
        gl21::GetPointerv(ptr, &mut p);
        if p.is_null() {
            return None;
        }
        let mut out = [0.0, 0.0, 0.0, 1.0];
        let at = p.cast::<u8>().add(i * step).cast::<f32>();
        for (k, o) in out.iter_mut().enumerate().take(n) {
            *o = at.add(k).read_unaligned();
        }
        Some(out)
    };
    let mut corners = String::new();
    let mut part = format!("{}", (color[3] * 1.99).ceil());
    for i in first as usize..first as usize + count.clamp(0, 4) as usize {
        let v = read(
            gl21::VERTEX_ARRAY_TYPE,
            gl21::VERTEX_ARRAY_SIZE,
            gl21::VERTEX_ARRAY_STRIDE,
            gl21::VERTEX_ARRAY_POINTER,
            gl21::VERTEX_ARRAY_BUFFER_BINDING,
            i,
        );
        let t = read(
            gl21::TEXTURE_COORD_ARRAY_TYPE,
            gl21::TEXTURE_COORD_ARRAY_SIZE,
            gl21::TEXTURE_COORD_ARRAY_STRIDE,
            gl21::TEXTURE_COORD_ARRAY_POINTER,
            gl21::TEXTURE_COORD_ARRAY_BUFFER_BINDING,
            i,
        );
        if let Some(v) = v {
            let p = mul(&pr, mul(&mv, v));
            corners += &format!(" ({:.3}, {:.3}, {:.3})", p[0] / p[3], p[1] / p[3], p[2] / p[3]);
            part += &format!(" {:.1} {:.1}", p[0] / p[3], p[1] / p[3]);
        }
        if let Some(t) = t {
            corners += &format!("=tex ({:.4}, {:.4})", t[0], t[1]);
            part += &format!(" {:.3} {:.3}", t[0], t[1]);
        }
    }
    if list[i].draws.contains(&part) {
        return;
    }
    list[i].draws.push(part);
    let nth = list[i].draws.len();
    let sent = std::mem::take(&mut list[i].pixels);
    if nth == BIG_DRAWS {
        list.remove(i);
        BIG_LEFT.store(list.len(), Ordering::Relaxed);
    }
    drop(list);
    let mut holds = String::new();
    if nth == 1 {
        let (mut w, mut h) = (0, 0);
        gl21::GetTexLevelParameteriv(gl21::TEXTURE_2D, 0, gl21::TEXTURE_WIDTH, &mut w);
        gl21::GetTexLevelParameteriv(gl21::TEXTURE_2D, 0, gl21::TEXTURE_HEIGHT, &mut h);
        let mut px = vec![0u8; w as usize * h as usize * 4];
        let (align, row) = (get_i(gl21::PACK_ALIGNMENT), get_i(gl21::PACK_ROW_LENGTH));
        gl21::PixelStorei(gl21::PACK_ALIGNMENT, 1);
        gl21::PixelStorei(gl21::PACK_ROW_LENGTH, 0);
        gl21::GetTexImage(
            gl21::TEXTURE_2D,
            0,
            gl21::RGBA,
            gl21::UNSIGNED_BYTE,
            px.as_mut_ptr().cast(),
        );
        gl21::PixelStorei(gl21::PACK_ALIGNMENT, align);
        gl21::PixelStorei(gl21::PACK_ROW_LENGTH, row);
        check("glGetTexImage", || format!("{w}x{h}"));
        let (want, got) = (visible_percent(&sent), visible_percent(&px));
        holds = format!(", the driver holds {w}x{h}, {got:.1}% visible");
        if got < want / 2.0 && sent.len() == px.len() {
            let (align, row) = (get_i(gl21::UNPACK_ALIGNMENT), get_i(gl21::UNPACK_ROW_LENGTH));
            gl21::PixelStorei(gl21::UNPACK_ALIGNMENT, 1);
            gl21::PixelStorei(gl21::UNPACK_ROW_LENGTH, 0);
            gl21::TexSubImage2D(
                gl21::TEXTURE_2D,
                0,
                0,
                0,
                w,
                h,
                gl21::RGBA,
                gl21::UNSIGNED_BYTE,
                sent.as_ptr().cast(),
            );
            gl21::PixelStorei(gl21::UNPACK_ALIGNMENT, align);
            gl21::PixelStorei(gl21::UNPACK_ROW_LENGTH, row);
            check("glTexSubImage2D (sent again)", || format!("{w}x{h}"));
            holds += &format!(" instead of {want:.1}%, SENT AGAIN");
        }
    }
    log!("GL big texture {tex} draw {nth}{holds}: colour {color:?}, corners{corners}");
}

/// Before a draw call: log its state the first time this state is seen.
pub unsafe fn draw(call: &str, mode: GLenum, count: GLsizei, index_type: GLenum, indices: usize) {
    if !enabled() || DRAWS_FULL.load(Ordering::Relaxed) {
        return;
    }
    let n = DRAW_COUNT.fetch_add(1, Ordering::Relaxed);

    let mut arrays = String::new();
    for (name, label, ty, size, stride, ptr, buf) in [
        (
            gl21::VERTEX_ARRAY,
            "vertex",
            gl21::VERTEX_ARRAY_TYPE,
            Some(gl21::VERTEX_ARRAY_SIZE),
            gl21::VERTEX_ARRAY_STRIDE,
            gl21::VERTEX_ARRAY_POINTER,
            gl21::VERTEX_ARRAY_BUFFER_BINDING,
        ),
        (
            gl21::NORMAL_ARRAY,
            "normal",
            gl21::NORMAL_ARRAY_TYPE,
            None,
            gl21::NORMAL_ARRAY_STRIDE,
            gl21::NORMAL_ARRAY_POINTER,
            gl21::NORMAL_ARRAY_BUFFER_BINDING,
        ),
        (
            gl21::COLOR_ARRAY,
            "color",
            gl21::COLOR_ARRAY_TYPE,
            Some(gl21::COLOR_ARRAY_SIZE),
            gl21::COLOR_ARRAY_STRIDE,
            gl21::COLOR_ARRAY_POINTER,
            gl21::COLOR_ARRAY_BUFFER_BINDING,
        ),
        (
            gl21::TEXTURE_COORD_ARRAY,
            "texcoord",
            gl21::TEXTURE_COORD_ARRAY_TYPE,
            Some(gl21::TEXTURE_COORD_ARRAY_SIZE),
            gl21::TEXTURE_COORD_ARRAY_STRIDE,
            gl21::TEXTURE_COORD_ARRAY_POINTER,
            gl21::TEXTURE_COORD_ARRAY_BUFFER_BINDING,
        ),
    ] {
        if gl21::IsEnabled(name) != gl21::TRUE {
            continue;
        }
        let mut p: *mut GLvoid = std::ptr::null_mut();
        #[allow(clippy::unnecessary_mut_passed)]
        gl21::GetPointerv(ptr, &mut p);
        let b = get_i(buf);
        arrays.push_str(&format!(
            " {}={}x{:#x}/stride {}/{}{}",
            label,
            size.map_or(3, |s| get_i(s)),
            get_i(ty),
            get_i(stride),
            if b != 0 { "vbo " } else { "client " },
            // Offset alignment matters for Metal-backed drivers.
            (p as usize) % 4,
        ));
    }

    let cap = |c: GLenum| {
        if gl21::IsEnabled(c) == gl21::TRUE {
            1
        } else {
            0
        }
    };
    let tex_on = cap(gl21::TEXTURE_2D);
    let (tex, tex_fmt, tex_w, tex_h) = if tex_on == 1 {
        let mut f = 0;
        let mut w = 0;
        let mut h = 0;
        gl21::GetTexLevelParameteriv(gl21::TEXTURE_2D, 0, gl21::TEXTURE_INTERNAL_FORMAT, &mut f);
        gl21::GetTexLevelParameteriv(gl21::TEXTURE_2D, 0, gl21::TEXTURE_WIDTH, &mut w);
        gl21::GetTexLevelParameteriv(gl21::TEXTURE_2D, 0, gl21::TEXTURE_HEIGHT, &mut h);
        (get_i(gl21::TEXTURE_BINDING_2D), f, w, h)
    } else {
        (0, 0, 0, 0)
    };
    let mut env_mode = 0;
    gl21::GetTexEnviv(gl21::TEXTURE_ENV, gl21::TEXTURE_ENV_MODE, &mut env_mode);
    let mut min_filter = 0;
    if tex_on == 1 {
        gl21::GetTexParameteriv(gl21::TEXTURE_2D, gl21::TEXTURE_MIN_FILTER, &mut min_filter);
    }
    let mut depth_range = [0.0f32; 2];
    gl21::GetFloatv(gl21::DEPTH_RANGE, depth_range.as_mut_ptr());

    // Key: everything except the texture name and the draw size, so each
    // distinct way of drawing is logged once.
    let state = format!(
        "{call} mode {mode:#x} index {index_type:#x}{arrays} | tex2d {tex_on} fmt {tex_fmt:#x} {} min {min_filter:#x} env {env_mode:#x} | blend {} {:#x}/{:#x} | alpha test {} {:#x} {:.2} | depth test {} func {:#x} mask {} range {:.2}-{:.2} | lighting {} color material {} normalize {} rescale {} cull {} fog {} | clip planes {:#b} stencil {} unit1 tex {} point sprite {} | fb {} viewport {:?}",
        if tex_on == 0 {
            ""
        } else if (tex_w & (tex_w - 1)) != 0 || (tex_h & (tex_h - 1)) != 0 {
            "npot"
        } else {
            "pot"
        },
        cap(gl21::BLEND),
        get_i(gl21::BLEND_SRC),
        get_i(gl21::BLEND_DST),
        cap(gl21::ALPHA_TEST),
        get_i(gl21::ALPHA_TEST_FUNC),
        get_f(gl21::ALPHA_TEST_REF),
        cap(gl21::DEPTH_TEST),
        get_i(gl21::DEPTH_FUNC),
        get_i(gl21::DEPTH_WRITEMASK),
        depth_range[0],
        depth_range[1],
        cap(gl21::LIGHTING),
        cap(gl21::COLOR_MATERIAL),
        cap(gl21::NORMALIZE),
        cap(gl21::RESCALE_NORMAL),
        cap(gl21::CULL_FACE),
        cap(gl21::FOG),
        (0..6).fold(0u32, |m, i| m | (cap(gl21::CLIP_PLANE0 + i) << i)),
        cap(gl21::STENCIL_TEST),
        {
            let active = get_i(gl21::ACTIVE_TEXTURE) as GLenum;
            gl21::ActiveTexture(gl21::TEXTURE1);
            let on = cap(gl21::TEXTURE_2D);
            gl21::ActiveTexture(active);
            on
        },
        cap(gl21::POINT_SPRITE),
        get_i(gl21::FRAMEBUFFER_BINDING_EXT),
        {
            let mut v = [0; 4];
            gl21::GetIntegerv(gl21::VIEWPORT, v.as_mut_ptr());
            v
        },
    );
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        state.hash(&mut h);
        h.finish()
    };
    let mut s = seen().lock().unwrap();
    if !s.draws.insert(key) {
        return;
    }
    let full = s.draws.len() >= MAX_DRAWS;
    drop(s);
    log!(
        "GL draw #{n} (count {count}, indices {}{indices:#x}, tex {tex} {tex_w}x{tex_h}): {state}",
        if get_i(gl21::ELEMENT_ARRAY_BUFFER_BINDING) != 0 {
            "vbo+"
        } else {
            ""
        },
    );
    if full {
        DRAWS_FULL.store(true, Ordering::Relaxed);
        log!("GL draw logging stops here ({MAX_DRAWS} distinct states)");
    }
}
