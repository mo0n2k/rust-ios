/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! HD texture upscaling for the app's textures (`--texture-upscale=`).
//!
//! When enabled, level 0 of every texture the app uploads is decoded to RGBA8,
//! upscaled by an integer factor ([crate::image::upscale]) and stored at the
//! larger size. Texture co-ordinates are normalized, so the app doesn't notice.
//! `glTexSubImage2D` updates are upscaled to match. Mipmap levels the app
//! provides are replaced by ones generated from the upscaled level 0, since the
//! upscaled chain doesn't line up with the app's sizes.
//!
//! Textures allocated without data (e.g. render targets) are left alone.

use crate::gles::gles11_raw as gles11; // constants only
use crate::gles::gles11_raw::types::*;
use crate::gles::GLES;
use crate::image::upscale::{upscale_rgba8, UpscaleFilter};
use std::collections::HashMap;
use std::sync::Mutex;

/// Upscaling settings taken from the options.
#[derive(Copy, Clone)]
pub struct Settings {
    pub factor: u32,
    pub filter: UpscaleFilter,
}

impl Settings {
    pub fn from_options(options: &crate::options::Options) -> Option<Settings> {
        (options.texture_upscale > 1).then_some(Settings {
            factor: options.texture_upscale,
            filter: options.texture_upscale_filter,
        })
    }
}

struct TexInfo {
    factor: u32,
    /// Whether mipmaps have been generated for the upscaled level 0.
    has_mips: bool,
}

/// Upscaled textures by name. touchHLE runs one app per process, and the
/// app's contexts share one object namespace with the compositor, so names
/// are unique.
static TEXTURES: Mutex<Option<HashMap<GLuint, TexInfo>>> = Mutex::new(None);

fn with_textures<R>(f: impl FnOnce(&mut HashMap<GLuint, TexInfo>) -> R) -> R {
    let mut lock = TEXTURES.lock().unwrap();
    f(lock.get_or_insert_with(HashMap::new))
}

/// Don't upscale textures if the result would be bigger than this many
/// pixels (memory use and load times).
const MAX_OUTPUT_PIXELS: u64 = 4096 * 4096;

unsafe fn bound_texture(gles: &mut dyn GLES) -> GLuint {
    let mut texture = 0;
    gles.GetIntegerv(gles11::TEXTURE_BINDING_2D, &mut texture);
    texture as GLuint
}

unsafe fn get_int(gles: &mut dyn GLES, pname: GLenum) -> GLint {
    let mut value = 0;
    gles.GetIntegerv(pname, &mut value);
    value
}

/// Bytes per pixel for a `glTexImage2D`-style format and type, or [None] if
/// unsupported.
pub fn bytes_per_pixel(format: GLenum, type_: GLenum) -> Option<usize> {
    match type_ {
        gles11::UNSIGNED_BYTE => match format {
            gles11::ALPHA | gles11::LUMINANCE => Some(1),
            gles11::LUMINANCE_ALPHA => Some(2),
            gles11::RGB => Some(3),
            gles11::RGBA | gles11::BGRA_EXT => Some(4),
            _ => None,
        },
        gles11::UNSIGNED_SHORT_5_6_5 if format == gles11::RGB => Some(2),
        gles11::UNSIGNED_SHORT_4_4_4_4 | gles11::UNSIGNED_SHORT_5_5_5_1
            if format == gles11::RGBA =>
        {
            Some(2)
        }
        _ => None,
    }
}

/// Exact number of bytes `glTexImage2D` reads for an image, honouring
/// `GL_UNPACK_ALIGNMENT`.
pub fn image_byte_size(width: usize, height: usize, bpp: usize, alignment: usize) -> usize {
    if width == 0 || height == 0 {
        return 0;
    }
    let row = width * bpp;
    let stride = row.div_ceil(alignment) * alignment;
    stride * (height - 1) + row
}

/// Decode pixels in a `glTexImage2D` format/type to RGBA8. Luminance is put in
/// all three colour channels, alpha-only images get black colour.
pub fn decode_to_rgba8(
    format: GLenum,
    type_: GLenum,
    width: usize,
    height: usize,
    alignment: usize,
    data: &[u8],
) -> Option<Vec<u8>> {
    let bpp = bytes_per_pixel(format, type_)?;
    let row = width * bpp;
    let stride = row.div_ceil(alignment) * alignment;
    if data.len() < image_byte_size(width, height, bpp, alignment) {
        return None;
    }
    let mut out = Vec::with_capacity(width * height * 4);
    let x5 = |v: u16| ((v << 3) | (v >> 2)) as u8;
    let x6 = |v: u16| ((v << 2) | (v >> 4)) as u8;
    let x4 = |v: u16| ((v << 4) | v) as u8;
    for y in 0..height {
        let row = &data[y * stride..][..row];
        for p in row.chunks_exact(bpp) {
            let px: [u8; 4] = match (type_, format) {
                (gles11::UNSIGNED_BYTE, gles11::ALPHA) => [0, 0, 0, p[0]],
                (gles11::UNSIGNED_BYTE, gles11::LUMINANCE) => [p[0], p[0], p[0], 255],
                (gles11::UNSIGNED_BYTE, gles11::LUMINANCE_ALPHA) => [p[0], p[0], p[0], p[1]],
                (gles11::UNSIGNED_BYTE, gles11::RGB) => [p[0], p[1], p[2], 255],
                (gles11::UNSIGNED_BYTE, gles11::RGBA) => [p[0], p[1], p[2], p[3]],
                (gles11::UNSIGNED_BYTE, _) => [p[2], p[1], p[0], p[3]], // BGRA
                (gles11::UNSIGNED_SHORT_5_6_5, _) => {
                    let v = u16::from_le_bytes([p[0], p[1]]);
                    [x5(v >> 11), x6((v >> 5) & 0x3f), x5(v & 0x1f), 255]
                }
                (gles11::UNSIGNED_SHORT_4_4_4_4, _) => {
                    let v = u16::from_le_bytes([p[0], p[1]]);
                    [x4(v >> 12), x4((v >> 8) & 0xf), x4((v >> 4) & 0xf), x4(v & 0xf)]
                }
                _ => {
                    // UNSIGNED_SHORT_5_5_5_1
                    let v = u16::from_le_bytes([p[0], p[1]]);
                    [
                        x5(v >> 11),
                        x5((v >> 6) & 0x1f),
                        x5((v >> 1) & 0x1f),
                        if v & 1 != 0 { 255 } else { 0 },
                    ]
                }
            };
            out.extend_from_slice(&px);
        }
    }
    Some(out)
}

/// The base format upscaled pixels are uploaded in (8 bits per channel).
fn upload_format(format: GLenum) -> GLenum {
    if format == gles11::BGRA_EXT {
        gles11::RGBA
    } else {
        format
    }
}

/// Convert RGBA8 back to a tightly packed 8-bit-per-channel base format.
pub fn encode_from_rgba8(format: GLenum, rgba: Vec<u8>) -> Vec<u8> {
    let pick: &[usize] = match format {
        gles11::ALPHA => &[3],
        gles11::LUMINANCE => &[0],
        gles11::LUMINANCE_ALPHA => &[0, 3],
        gles11::RGB => &[0, 1, 2],
        _ => return rgba,
    };
    let mut out = Vec::with_capacity(rgba.len() / 4 * pick.len());
    for p in rgba.chunks_exact(4) {
        for &i in pick {
            out.push(p[i]);
        }
    }
    out
}

/// Upscale and upload a level-0 image or sub-image.
#[allow(clippy::too_many_arguments)]
unsafe fn upload_upscaled(
    gles: &mut dyn GLES,
    settings: Settings,
    sub_offset: Option<(GLint, GLint)>,
    internalformat: GLint,
    width: GLsizei,
    height: GLsizei,
    format: GLenum,
    rgba: Vec<u8>,
) {
    let f = settings.factor;
    let start = std::time::Instant::now();
    let up = crate::profile::scope("texture upscale", || {
        upscale_rgba8(&rgba, width as u32, height as u32, f, settings.filter)
    });
    let took = start.elapsed();
    crate::profile::event(|| format!("upscale {width}x{height} {took:?} sub={sub_offset:?}"));
    if took.as_millis() >= 30 {
        log!("Upscaling a {}x{} texture by {}x took {:?}", width, height, f, took);
    }
    let up_format = upload_format(format);
    let data = encode_from_rgba8(up_format, up);
    let old_alignment = get_int(gles, gles11::UNPACK_ALIGNMENT);
    gles.PixelStorei(gles11::UNPACK_ALIGNMENT, 1);
    let (w, h) = (width * f as GLsizei, height * f as GLsizei);
    match sub_offset {
        None => gles.TexImage2D(
            gles11::TEXTURE_2D,
            0,
            internalformat,
            w,
            h,
            0,
            up_format,
            gles11::UNSIGNED_BYTE,
            data.as_ptr() as *const _,
        ),
        Some((x, y)) => gles.TexSubImage2D(
            gles11::TEXTURE_2D,
            0,
            x * f as GLint,
            y * f as GLint,
            w,
            h,
            up_format,
            gles11::UNSIGNED_BYTE,
            data.as_ptr() as *const _,
        ),
    }
    gles.PixelStorei(gles11::UNPACK_ALIGNMENT, old_alignment);
}

/// Shared handling of mip levels above 0 for upscaled textures: they are
/// replaced by generated ones. Returns `true` if the upload should be skipped.
unsafe fn handle_upper_level(gles: &mut dyn GLES, texture: GLuint) -> bool {
    let generate = with_textures(|t| match t.get_mut(&texture) {
        Some(info) if info.factor > 1 => Some(!std::mem::replace(&mut info.has_mips, true)),
        _ => None,
    });
    match generate {
        None => false,
        Some(generate) => {
            if generate {
                gles.GenerateMipmapOES(gles11::TEXTURE_2D);
            }
            true
        }
    }
}

/// `glTexImage2D` hook with decoded RGBA8 pixels (or [None] when the app gave
/// no data). Returns `true` if it uploaded the texture itself; otherwise the
/// caller must do the normal upload.
#[allow(clippy::too_many_arguments)]
pub unsafe fn tex_image_2d_rgba(
    gles: &mut dyn GLES,
    settings: Settings,
    target: GLenum,
    level: GLint,
    internalformat: GLint,
    width: GLsizei,
    height: GLsizei,
    format: GLenum,
    rgba: Option<Vec<u8>>,
) -> bool {
    if target != gles11::TEXTURE_2D {
        return false;
    }
    let texture = bound_texture(gles);
    if level > 0 {
        return handle_upper_level(gles, texture);
    }
    let f = settings.factor;
    let max_size = get_int(gles, gles11::MAX_TEXTURE_SIZE).max(64) as i64;
    let too_big = (width as i64 * f as i64) > max_size
        || (height as i64 * f as i64) > max_size
        || (width as u64 * height as u64 * (f * f) as u64) > MAX_OUTPUT_PIXELS;
    let Some(rgba) = rgba.filter(|_| !too_big && width > 0 && height > 0) else {
        with_textures(|t| t.remove(&texture));
        return false;
    };
    upload_upscaled(gles, settings, None, internalformat, width, height, format, rgba);
    let regenerate = with_textures(|t| {
        let had_mips = t.get(&texture).is_some_and(|i| i.factor > 1 && i.has_mips);
        t.insert(
            texture,
            TexInfo {
                factor: f,
                has_mips: had_mips,
            },
        );
        had_mips
    });
    if regenerate {
        gles.GenerateMipmapOES(gles11::TEXTURE_2D);
    }
    true
}

/// `glTexImage2D` hook. `pixels` is the app's data, already translated to a
/// host pointer (or null). See [tex_image_2d_rgba].
#[allow(clippy::too_many_arguments)]
pub unsafe fn tex_image_2d(
    gles: &mut dyn GLES,
    settings: Settings,
    target: GLenum,
    level: GLint,
    internalformat: GLint,
    width: GLsizei,
    height: GLsizei,
    format: GLenum,
    type_: GLenum,
    pixels: Option<&[u8]>,
) -> bool {
    let alignment = get_int(gles, gles11::UNPACK_ALIGNMENT).max(1) as usize;
    let rgba = pixels.and_then(|data| {
        decode_to_rgba8(format, type_, width as usize, height as usize, alignment, data)
    });
    if pixels.is_some() && rgba.is_none() {
        // Unsupported format: upload normally.
        let texture = bound_texture(gles);
        with_textures(|t| t.remove(&texture));
        return false;
    }
    tex_image_2d_rgba(
        gles,
        settings,
        target,
        level,
        internalformat,
        width,
        height,
        format,
        rgba,
    )
}

/// `glTexSubImage2D` hook. Returns `true` if it handled the update.
#[allow(clippy::too_many_arguments)]
pub unsafe fn tex_sub_image_2d(
    gles: &mut dyn GLES,
    settings: Settings,
    target: GLenum,
    level: GLint,
    xoffset: GLint,
    yoffset: GLint,
    width: GLsizei,
    height: GLsizei,
    format: GLenum,
    type_: GLenum,
    pixels: Option<&[u8]>,
) -> bool {
    if target != gles11::TEXTURE_2D {
        return false;
    }
    let texture = bound_texture(gles);
    let Some((factor, has_mips)) =
        with_textures(|t| t.get(&texture).map(|i| (i.factor, i.has_mips)))
    else {
        return false;
    };
    if factor <= 1 {
        return false;
    }
    if level > 0 {
        return handle_upper_level(gles, texture);
    }
    let alignment = get_int(gles, gles11::UNPACK_ALIGNMENT).max(1) as usize;
    let Some(rgba) = pixels.and_then(|data| {
        decode_to_rgba8(format, type_, width as usize, height as usize, alignment, data)
    }) else {
        return true; // nothing sensible to do
    };
    if width <= 0 || height <= 0 {
        return true;
    }
    let settings = Settings { factor, ..settings };
    upload_upscaled(
        gles,
        settings,
        Some((xoffset, yoffset)),
        0,
        width,
        height,
        format,
        rgba,
    );
    if has_mips {
        gles.GenerateMipmapOES(gles11::TEXTURE_2D);
    }
    true
}

/// The bound texture's contents were replaced by something that isn't
/// upscaled (e.g. `glCopyTexImage2D`).
pub unsafe fn forget_bound_texture(gles: &mut dyn GLES) {
    let texture = bound_texture(gles);
    with_textures(|t| t.remove(&texture));
}

pub fn textures_deleted(textures: &[GLuint]) {
    with_textures(|t| {
        for texture in textures {
            t.remove(texture);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_formats() {
        // RGB with 4-byte alignment: 1 pixel rows are padded to 4 bytes.
        let data = [1, 2, 3, 0, 4, 5, 6];
        assert_eq!(
            decode_to_rgba8(gles11::RGB, gles11::UNSIGNED_BYTE, 1, 2, 4, &data).unwrap(),
            vec![1, 2, 3, 255, 4, 5, 6, 255]
        );
        assert_eq!(
            decode_to_rgba8(gles11::LUMINANCE_ALPHA, gles11::UNSIGNED_BYTE, 1, 1, 4, &[9, 7])
                .unwrap(),
            vec![9, 9, 9, 7]
        );
        assert_eq!(
            decode_to_rgba8(gles11::BGRA_EXT, gles11::UNSIGNED_BYTE, 1, 1, 4, &[1, 2, 3, 4])
                .unwrap(),
            vec![3, 2, 1, 4]
        );
        // 565 white and 4444 (r=f, g=0, b=8, a=1)
        assert_eq!(
            decode_to_rgba8(gles11::RGB, gles11::UNSIGNED_SHORT_5_6_5, 1, 1, 4, &[0xff, 0xff])
                .unwrap(),
            vec![255, 255, 255, 255]
        );
        assert_eq!(
            decode_to_rgba8(
                gles11::RGBA,
                gles11::UNSIGNED_SHORT_4_4_4_4,
                1,
                1,
                4,
                &0xf081u16.to_le_bytes()
            )
            .unwrap(),
            vec![255, 0, 0x88, 0x11]
        );
        // Too little data.
        assert!(decode_to_rgba8(gles11::RGBA, gles11::UNSIGNED_BYTE, 2, 2, 4, &[0; 15]).is_none());
        // Unsupported type.
        assert!(decode_to_rgba8(gles11::RGBA, gles11::FLOAT, 1, 1, 4, &[0; 16]).is_none());
    }

    #[test]
    fn encode_round_trip() {
        let rgba = vec![1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(encode_from_rgba8(gles11::ALPHA, rgba.clone()), vec![4, 8]);
        assert_eq!(encode_from_rgba8(gles11::LUMINANCE_ALPHA, rgba.clone()), vec![1, 4, 5, 8]);
        assert_eq!(encode_from_rgba8(gles11::RGB, rgba.clone()), vec![1, 2, 3, 5, 6, 7]);
        assert_eq!(encode_from_rgba8(gles11::RGBA, rgba.clone()), rgba);
        assert_eq!(image_byte_size(3, 2, 3, 4), 12 + 9);
        assert_eq!(image_byte_size(3, 2, 3, 1), 18);
    }
}
