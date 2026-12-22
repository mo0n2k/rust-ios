/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `CGBitmapContext.h`

use super::cg_affine_transform::{CGAffineTransform, CGAffineTransformIdentity};
use super::cg_color_space::{
    kCGColorSpaceGenericGray, kCGColorSpaceGenericRGB, CGColorSpaceHostObject, CGColorSpaceRef,
};
use super::cg_context::{
    kCGBlendModeCopy, kCGBlendModeDarken, kCGBlendModeLighten, kCGBlendModeMultiply,
    kCGBlendModeNormal, kCGBlendModeScreen, CGBlendMode, CGContextHostObject, CGContextRef,
    CGContextSubclass,
};
use super::cg_image::{
    self, kCGBitmapAlphaInfoMask, kCGBitmapByteOrderMask, kCGImageAlphaFirst, kCGImageAlphaLast,
    kCGImageAlphaNone, kCGImageAlphaNoneSkipFirst, kCGImageAlphaNoneSkipLast, kCGImageAlphaOnly,
    kCGImageAlphaPremultipliedFirst, kCGImageAlphaPremultipliedLast, kCGImageByteOrder32Big,
    kCGImageByteOrderDefault, CGBitmapInfo, CGImageAlphaInfo, CGImageRef,
};
use super::{CGFloat, CGPoint, CGRect};
use crate::dyld::{export_c_func, FunctionExports};
use crate::image::{gamma_decode, gamma_encode, Image};
use crate::mem::{GuestUSize, Mem, MutVoidPtr, Ptr};
use crate::objc::ObjC;
use crate::Environment;

#[derive(Copy, Clone)]
pub(super) struct CGBitmapContextData {
    pub(super) data: MutVoidPtr,
    pub(super) data_is_owned: bool,
    width: GuestUSize,
    height: GuestUSize,
    bits_per_component: GuestUSize,
    bytes_per_row: GuestUSize,
    color_space: &'static str,
    alpha_info: CGImageAlphaInfo,
}

pub fn CGBitmapContextCreate(
    env: &mut Environment,
    data: MutVoidPtr,
    width: GuestUSize,
    height: GuestUSize,
    bits_per_component: GuestUSize,
    bytes_per_row: GuestUSize,
    color_space: CGColorSpaceRef,
    bitmap_info: u32,
) -> CGContextRef {
    assert!(bits_per_component == 8); // TODO: support other bit depths

    let color_space = env.objc.borrow::<CGColorSpaceHostObject>(color_space).name;

    let component_count = match color_space {
        kCGColorSpaceGenericRGB => components_for_rgb(bitmap_info).unwrap(),
        kCGColorSpaceGenericGray => components_for_gray(bitmap_info).unwrap(),
        _ => unimplemented!("support other color spaces"),
    };

    let (data, data_is_owned, bytes_per_row) = if data.is_null() {
        let bytes_per_row = if bytes_per_row == 0 {
            width.checked_mul(component_count).unwrap()
        } else {
            bytes_per_row
        };
        let total_size = bytes_per_row.checked_mul(height).unwrap();
        let data = env.mem.alloc(total_size);
        (data, true, bytes_per_row)
    } else {
        assert!(bytes_per_row != 0);
        (data, false, bytes_per_row)
    };

    let host_object = CGContextHostObject {
        subclass: CGContextSubclass::CGBitmapContext(CGBitmapContextData {
            data,
            data_is_owned,
            width,
            height,
            bits_per_component,
            bytes_per_row,
            color_space,
            alpha_info: bitmap_info & kCGBitmapAlphaInfoMask,
        }),
        // TODO: is this the correct default?
        rgb_fill_color: (0.0, 0.0, 0.0, 0.0),
        font: Ptr::null(),
        font_size: 14.0,
        transform: CGAffineTransformIdentity,
        blend_mode: kCGBlendModeNormal,
        text_transform: None,
        state_stack: Vec::new(),
        clip_mask: None,
        draw: Default::default(),
    };
    let isa = env
        .objc
        .get_known_class("_touchHLE_CGContext", &mut env.mem);
    env.objc
        .alloc_object(isa, Box::new(host_object), &mut env.mem)
}

fn CGBitmapContextGetData(env: &mut Environment, context: CGContextRef) -> MutVoidPtr {
    let host_obj = env.objc.borrow::<CGContextHostObject>(context);
    let CGContextSubclass::CGBitmapContext(bitmap_data) = host_obj.subclass;
    bitmap_data.data
}

pub fn CGBitmapContextGetWidth(env: &mut Environment, context: CGContextRef) -> GuestUSize {
    let host_obj = env.objc.borrow::<CGContextHostObject>(context);
    let CGContextSubclass::CGBitmapContext(bitmap_data) = host_obj.subclass;
    bitmap_data.width
}

pub fn CGBitmapContextGetHeight(env: &mut Environment, context: CGContextRef) -> GuestUSize {
    let host_obj = env.objc.borrow::<CGContextHostObject>(context);
    let CGContextSubclass::CGBitmapContext(bitmap_data) = host_obj.subclass;
    bitmap_data.height
}

fn CGBitmapContextGetBytesPerRow(env: &mut Environment, context: CGContextRef) -> GuestUSize {
    let host_obj = env.objc.borrow::<CGContextHostObject>(context);
    let CGContextSubclass::CGBitmapContext(bitmap_data) = host_obj.subclass;
    bitmap_data.bytes_per_row
}

pub fn CGBitmapContextCreateImage(env: &mut Environment, context: CGContextRef) -> CGImageRef {
    // TODO: Image::from_pixel_vec() should not exist, and this function should
    // support any bitmap format.
    let host_obj = env.objc.borrow::<CGContextHostObject>(context);
    let CGContextSubclass::CGBitmapContext(bitmap_data) = host_obj.subclass;
    assert!(
        bitmap_data.bits_per_component == 8
            && bitmap_data.bytes_per_row == bitmap_data.width * 4
            && bitmap_data.color_space == kCGColorSpaceGenericRGB
            && matches!(
                bitmap_data.alpha_info,
                kCGImageAlphaNoneSkipLast | kCGImageAlphaPremultipliedLast
            )
    );
    let pixels = env
        .mem
        .bytes_at(
            bitmap_data.data.cast(),
            bitmap_data.bytes_per_row * bitmap_data.height,
        )
        .to_vec();
    cg_image::from_image(
        env,
        Image::from_pixel_vec(pixels, (bitmap_data.width, bitmap_data.height)),
    )
}

fn components_for_rgb(bitmap_info: CGBitmapInfo) -> Result<GuestUSize, ()> {
    let byte_order = bitmap_info & kCGBitmapByteOrderMask;
    if byte_order != kCGImageByteOrderDefault && byte_order != kCGImageByteOrder32Big {
        // TODO: little-endian layouts store channels reversed. Treat them
        // as big-endian rather than crash; colours may be swapped.
        log_dbg!(
            "CGBitmapContext: byte order {:#x} treated as big-endian",
            byte_order
        );
    }

    let alpha_info = bitmap_info & kCGBitmapAlphaInfoMask;
    if (alpha_info | byte_order) != bitmap_info {
        return Err(()); // TODO: handle other cases (float)
    }
    match alpha_info & kCGBitmapAlphaInfoMask {
        kCGImageAlphaNone => Ok(3), // RGB
        kCGImageAlphaPremultipliedLast
        | kCGImageAlphaPremultipliedFirst
        | kCGImageAlphaLast
        | kCGImageAlphaFirst
        | kCGImageAlphaNoneSkipLast
        | kCGImageAlphaNoneSkipFirst => Ok(4), // RGBA/ARGB/RGBX/XRGB
        kCGImageAlphaOnly => Ok(1), // A
        _ => Err(()),               // unknown values
    }
}

fn components_for_gray(bitmap_info: CGBitmapInfo) -> Result<GuestUSize, ()> {
    let byte_order = bitmap_info & kCGBitmapByteOrderMask;
    if byte_order != kCGImageByteOrderDefault && byte_order != kCGImageByteOrder32Big {
        // TODO: little-endian layouts store channels reversed. Treat them
        // as big-endian rather than crash; colours may be swapped.
        log_dbg!(
            "CGBitmapContext: byte order {:#x} treated as big-endian",
            byte_order
        );
    }

    let alpha_info = bitmap_info & kCGBitmapAlphaInfoMask;
    if (alpha_info | byte_order) != bitmap_info {
        return Err(()); // TODO: handle other cases (float)
    }
    match alpha_info & kCGBitmapAlphaInfoMask {
        kCGImageAlphaNone => Ok(1), // gray
        kCGImageAlphaPremultipliedLast
        | kCGImageAlphaPremultipliedFirst
        | kCGImageAlphaLast
        | kCGImageAlphaFirst
        | kCGImageAlphaNoneSkipLast
        | kCGImageAlphaNoneSkipFirst => Ok(2), // gray + alpha
        kCGImageAlphaOnly => Ok(1), // A
        _ => Err(()),               // unknown values
    }
}

fn bytes_per_pixel(data: &CGBitmapContextData) -> GuestUSize {
    let &CGBitmapContextData {
        bits_per_component,
        color_space,
        alpha_info,
        ..
    } = data;
    assert!(bits_per_component == 8);
    match color_space {
        kCGColorSpaceGenericRGB => components_for_rgb(alpha_info).unwrap(),
        kCGColorSpaceGenericGray => components_for_gray(alpha_info).unwrap(),
        _ => unimplemented!("support other color spaces"),
    }
}

fn get_pixels<'a>(data: &CGBitmapContextData, mem: &'a mut Mem) -> &'a mut [u8] {
    let pixel_data_size = data.height.checked_mul(data.bytes_per_row).unwrap();
    mem.bytes_at_mut(data.data.cast(), pixel_data_size)
}

/// Blends two RGBA non gamma-encoded values, with straight alpha,
/// using a blend mode.
fn blend_straight(
    bg: (f32, f32, f32, f32),
    fg: (f32, f32, f32, f32),
    blend_mode: CGBlendMode,
) -> (f32, f32, f32, f32) {
    if blend_mode != kCGBlendModeNormal {
        let pre = |c: (f32, f32, f32, f32)| (c.0 * c.3, c.1 * c.3, c.2 * c.3, c.3);
        let r = blend_premultiplied(pre(bg), pre(fg), blend_mode);
        return if r.3 == 0.0 {
            (0.0, 0.0, 0.0, 0.0)
        } else {
            (r.0 / r.3, r.1 / r.3, r.2 / r.3, r.3)
        };
    }
    if fg.3 == 0.0 {
        // If fg.3 == 0.0 we attempt to blend fully transparent color.
        bg
    } else {
        let neg_fg_a = 1.0 - fg.3;
        let new_a = fg.3 + bg.3 * neg_fg_a; // Can't be 0 if fg.3 != 0
        (
            (fg.0 * fg.3 + bg.0 * bg.3 * neg_fg_a) / new_a,
            (fg.1 * fg.3 + bg.1 * bg.3 * neg_fg_a) / new_a,
            (fg.2 * fg.3 + bg.2 * bg.3 * neg_fg_a) / new_a,
            new_a,
        )
    }
}

/// Blends two RGBA non gamma-encoded values, with premultiplied alpha,
/// using a blend mode.
/// See [Blending](https://www.w3.org/TR/compositing-1/#blending) for details.
fn blend_premultiplied(
    bg: (f32, f32, f32, f32),
    fg: (f32, f32, f32, f32),
    blend_mode: CGBlendMode,
) -> (f32, f32, f32, f32) {
    if blend_mode == kCGBlendModeCopy {
        return fg;
    }
    // Porter-Duff modes (CGBlendMode values 16 to 27).
    let pd = |fa: f32, ba: f32| {
        (
            fg.0 * fa + bg.0 * ba,
            fg.1 * fa + bg.1 * ba,
            fg.2 * fa + bg.2 * ba,
            fg.3 * fa + bg.3 * ba,
        )
    };
    match blend_mode {
        16 => return (0.0, 0.0, 0.0, 0.0),       // Clear
        18 => return pd(bg.3, 0.0),              // SourceIn
        19 => return pd(1.0 - bg.3, 0.0),        // SourceOut
        20 => return pd(bg.3, 1.0 - fg.3),       // SourceAtop
        21 => return pd(1.0 - bg.3, 1.0),        // DestinationOver
        22 => return pd(0.0, fg.3),              // DestinationIn
        23 => return pd(0.0, 1.0 - fg.3),        // DestinationOut
        24 => return pd(1.0 - bg.3, fg.3),       // DestinationAtop
        25 => return pd(1.0 - bg.3, 1.0 - fg.3), // XOR
        27 => {
            // PlusLighter
            let s = pd(1.0, 1.0);
            return (s.0.min(1.0), s.1.min(1.0), s.2.min(1.0), s.3.min(1.0));
        }
        _ => {}
    }
    // Blend
    let blend_res = match blend_mode {
        kCGBlendModeNormal => (bg.3 * fg.0, bg.3 * fg.1, bg.3 * fg.2),
        kCGBlendModeMultiply => (bg.0 * fg.0, bg.1 * fg.1, bg.2 * fg.2),
        kCGBlendModeScreen => (
            fg.3 * bg.0 + bg.3 * fg.0 - bg.0 * fg.0,
            fg.3 * bg.1 + bg.3 * fg.1 - bg.1 * fg.1,
            fg.3 * bg.2 + bg.3 * fg.2 - bg.2 * fg.2,
        ),
        kCGBlendModeDarken => (
            (fg.3 * bg.0).min(bg.3 * fg.0),
            (fg.3 * bg.1).min(bg.3 * fg.1),
            (fg.3 * bg.2).min(bg.3 * fg.2),
        ),
        kCGBlendModeLighten => (
            (fg.3 * bg.0).max(bg.3 * fg.0),
            (fg.3 * bg.1).max(bg.3 * fg.1),
            (fg.3 * bg.2).max(bg.3 * fg.2),
        ),
        _ => unimplemented!("blend mode {}", blend_mode),
    };
    // Compose
    let neg_bg_a = 1.0 - bg.3;
    let neg_fg_a = 1.0 - fg.3;
    (
        fg.0 * neg_bg_a + blend_res.0 + bg.0 * neg_fg_a,
        fg.1 * neg_bg_a + blend_res.1 + bg.1 * neg_fg_a,
        fg.2 * neg_bg_a + blend_res.2 + bg.2 * neg_fg_a,
        fg.3 + bg.3 * neg_fg_a,
    )
}

/// per component offsets (r, g, b, a)
fn pixel_offsets(data: &CGBitmapContextData) -> (usize, usize, usize, Option<usize>) {
    match data.color_space {
        kCGColorSpaceGenericRGB => {
            match data.alpha_info {
                kCGImageAlphaNone => (0, 1, 2, None),
                kCGImageAlphaPremultipliedLast | kCGImageAlphaLast => (0, 1, 2, Some(3)),
                kCGImageAlphaPremultipliedFirst | kCGImageAlphaFirst => (1, 2, 3, Some(0)),
                kCGImageAlphaNoneSkipLast => (0, 1, 2, None),
                kCGImageAlphaNoneSkipFirst => (1, 2, 3, None),
                kCGImageAlphaOnly => (0, 0, 0, Some(0)),
                _ => unreachable!(), // checked by bytes_per_pixel
            }
        }
        kCGColorSpaceGenericGray => {
            // TODO: this is probably isn't doing RGB to grayscale conversion
            // properly
            match data.alpha_info {
                kCGImageAlphaNone => (0, 0, 0, None),
                kCGImageAlphaPremultipliedLast | kCGImageAlphaLast => (0, 0, 0, Some(1)),
                kCGImageAlphaPremultipliedFirst | kCGImageAlphaFirst => (1, 1, 1, Some(0)),
                kCGImageAlphaNoneSkipLast => (0, 0, 0, None),
                kCGImageAlphaNoneSkipFirst => (1, 1, 1, None),
                kCGImageAlphaOnly => (0, 0, 0, Some(0)),
                _ => unreachable!(), // checked by bytes_per_pixel
            }
        }
        _ => unimplemented!(),
    }
}

/// Get gamma-decoded RGBA value.
fn get_pixel(
    data: &CGBitmapContextData,
    pixels: &mut [u8],
    first_component_idx: usize,
) -> (f32, f32, f32, f32) {
    let pixel_offset = pixel_offsets(data);
    let pixel = (
        pixels[first_component_idx + pixel_offset.0] as f32 / 255.0,
        pixels[first_component_idx + pixel_offset.1] as f32 / 255.0,
        pixels[first_component_idx + pixel_offset.2] as f32 / 255.0,
        if let Some(alpha_offest) = pixel_offset.3 {
            pixels[first_component_idx + alpha_offest] as f32 / 255.0
        } else {
            1.0
        },
    );

    (
        gamma_decode(pixel.0),
        gamma_decode(pixel.1),
        gamma_decode(pixel.2),
        pixel.3,
    )
}

fn put_pixel(
    data: &CGBitmapContextData,
    pixels: &mut [u8],
    coords: (i32, i32),
    pixel: (CGFloat, CGFloat, CGFloat, CGFloat),
    blend: bool,
    blend_mode: CGBlendMode,
) {
    let (x, y) = coords;
    if x < 0 || y < 0 {
        return;
    }
    let (x, y) = (x as GuestUSize, y as GuestUSize);
    if x >= data.width || y >= data.height {
        return;
    }

    // CG's co-ordinate system puts the origin in the bottom-left corner, but it
    // *seems* like the rows are nonetheless in top-to-bottom order?
    let y = data.height - 1 - y;

    let pixel_size = bytes_per_pixel(data);
    let first_component_idx = (y * data.bytes_per_row + x * pixel_size) as usize;

    let bg_pixel = get_pixel(data, pixels, first_component_idx);

    // Blending like this must be done in linear RGB, so this must come before
    // gamma encoding.
    let (r, g, b, a) = if blend {
        match data.alpha_info {
            kCGImageAlphaLast | kCGImageAlphaFirst => blend_straight(bg_pixel, pixel, blend_mode),
            kCGImageAlphaPremultipliedLast | kCGImageAlphaPremultipliedFirst => {
                blend_premultiplied(bg_pixel, pixel, blend_mode)
            }
            kCGImageAlphaOnly => (
                pixel.0,
                pixel.1,
                pixel.2,
                pixel.3 + bg_pixel.3 * (1.0 - pixel.3),
            ),
            _ => {
                assert_eq!(blend_mode, kCGBlendModeNormal); // TODO
                pixel
            }
        }
    } else {
        pixel
    };

    // Alpha is always linear.
    let (r, g, b) = (gamma_encode(r), gamma_encode(g), gamma_encode(b));
    let pixel_offset = pixel_offsets(data);
    match data.alpha_info {
        kCGImageAlphaOnly => {
            pixels[first_component_idx] = (a * 255.0) as u8;
        }
        _ => {
            pixels[first_component_idx + pixel_offset.0] = (r * 255.0) as u8;
            pixels[first_component_idx + pixel_offset.1] = (g * 255.0) as u8;
            pixels[first_component_idx + pixel_offset.2] = (b * 255.0) as u8;
            if let Some(alpha_offset) = pixel_offset.3 {
                pixels[first_component_idx + alpha_offset] = (a * 255.0) as u8;
            }
        }
    }
}

/// What [put_pixel] stores for each value of a premultiplied colour and alpha
/// channel, when drawn with normal blending on a transparent black pixel.
static DRAWN_ON_NOTHING: std::sync::LazyLock<([u8; 256], [u8; 256])> =
    std::sync::LazyLock::new(|| {
        let value = |i: usize| i as f32 / 255.0;
        (
            std::array::from_fn(|i| (gamma_encode(gamma_decode(value(i))) * 255.0) as u8),
            std::array::from_fn(|i| (value(i) * 255.0) as u8),
        )
    });

/// Abstract interface for use by host code that wants to draw in a bitmap
/// context.
pub struct CGBitmapContextDrawer<'a> {
    bitmap_info: CGBitmapContextData,
    rgb_fill_color: (CGFloat, CGFloat, CGFloat, CGFloat),
    blend_mode: CGBlendMode,
    transform: CGAffineTransform,
    pixels: &'a mut [u8],
}
impl CGBitmapContextDrawer<'_> {
    pub fn new<'a>(
        objc: &ObjC,
        mem: &'a mut Mem,
        context: CGContextRef,
    ) -> CGBitmapContextDrawer<'a> {
        let &CGContextHostObject {
            subclass: CGContextSubclass::CGBitmapContext(bitmap_info),
            rgb_fill_color,
            transform,
            blend_mode,
            ..
        } = objc.borrow(context);

        let pixels = get_pixels(&bitmap_info, mem);

        CGBitmapContextDrawer {
            bitmap_info,
            rgb_fill_color,
            blend_mode,
            transform,
            pixels,
        }
    }

    pub fn width(&self) -> GuestUSize {
        self.bitmap_info.width
    }
    /// Use another colour (sRGB, straight alpha) as the "fill" colour for
    /// this drawer, e.g. to stroke.
    pub fn set_color(&mut self, rgba: (CGFloat, CGFloat, CGFloat, CGFloat)) {
        self.rgb_fill_color = rgba;
    }
    pub fn transform(&self) -> CGAffineTransform {
        self.transform
    }
    /// If the current transform magnifies user space by about an integer
    /// factor of 2 or more (e.g. a layer drawn at a higher render scale),
    /// returns that factor, so text can be rasterized at full resolution
    /// rather than magnified. Otherwise 1.
    pub fn supersample_factor(&self) -> f32 {
        let t = self.transform;
        let scale = (t.a * t.d - t.b * t.c).abs().sqrt();
        if scale.is_finite() && scale >= 1.5 {
            scale.round().min(4.0)
        } else {
            1.0
        }
    }
    /// Make co-ordinates passed to this drawer `factor` times larger than
    /// the context's user space.
    pub fn prescale(&mut self, factor: f32) {
        self.transform = self.transform.scale(1.0 / factor, 1.0 / factor);
    }
    pub fn height(&self) -> GuestUSize {
        self.bitmap_info.height
    }
    /// Get the current fill color. The returned color is linear RGB, not sRGB.
    /// It has premultiplied alpha if the context does.
    pub fn rgb_fill_color(&self) -> (CGFloat, CGFloat, CGFloat, CGFloat) {
        let multiply_by = match self.bitmap_info.alpha_info {
            kCGImageAlphaPremultipliedLast | kCGImageAlphaPremultipliedFirst => {
                self.rgb_fill_color.3
            }
            _ => 1.0,
        };
        // Multiplying before decoding matches the Simulator's output.
        (
            gamma_decode(self.rgb_fill_color.0 * multiply_by),
            gamma_decode(self.rgb_fill_color.1 * multiply_by),
            gamma_decode(self.rgb_fill_color.2 * multiply_by),
            self.rgb_fill_color.3, // alpha is always linear
        )
    }
    /// Set the pixel at `coords` to `color`. `color` must be linear RGB, not
    /// sRGB! Note that `coords` are absolute: you must do transformation
    /// yourself.
    pub fn put_pixel(
        &mut self,
        coords: (i32, i32),
        color: (CGFloat, CGFloat, CGFloat, CGFloat),
        blend: bool,
    ) {
        put_pixel(
            &self.bitmap_info,
            self.pixels,
            coords,
            color,
            blend,
            self.blend_mode,
        )
    }

    /// Fast path for drawing an opaque 8-bit pixel with normal blending into
    /// a 4-byte RGB context: the result is just the pixel itself, so the
    /// float blending and gamma round trip can be skipped. Returns false when
    /// the slow path must be used.
    pub fn put_opaque_rgba8(&mut self, coords: (i32, i32), rgba: [u8; 4]) -> bool {
        let data = &self.bitmap_info;
        if rgba[3] != 255
            || self.blend_mode != kCGBlendModeNormal
            || data.color_space != kCGColorSpaceGenericRGB
            || data.alpha_info == kCGImageAlphaOnly
            || bytes_per_pixel(data) != 4
        {
            return false;
        }
        let (x, y) = coords;
        if x < 0 || y < 0 || x as GuestUSize >= data.width || y as GuestUSize >= data.height {
            return true;
        }
        let y = data.height - 1 - y as GuestUSize;
        let idx = (y * data.bytes_per_row + x as GuestUSize * 4) as usize;
        let (r, g, b, a) = pixel_offsets(data);
        self.pixels[idx + r] = rgba[0];
        self.pixels[idx + g] = rgba[1];
        self.pixels[idx + b] = rgba[2];
        if let Some(a) = a {
            self.pixels[idx + a] = 255;
        }
        true
    }

    /// Clears `rect` like the generic loop in [fill_rect], but a row at a time,
    /// for a transform without rotation or shear. Returns false (doing
    /// nothing) if the case doesn't apply.
    fn clear_rect_axis_aligned(&mut self, rect: CGRect) -> bool {
        let inv = self.transform.invert();
        let data = self.bitmap_info;
        if inv.b != 0.0
            || inv.c != 0.0
            || data.color_space != kCGColorSpaceGenericRGB
            || !matches!(
                data.alpha_info,
                kCGImageAlphaPremultipliedLast
                    | kCGImageAlphaPremultipliedFirst
                    | kCGImageAlphaLast
                    | kCGImageAlphaFirst
            )
        {
            return false;
        }
        let bounding_rect = self.transform.apply_to_rect(rect);
        // The pixels along one axis whose centre is inside, as in
        // [Self::iter_transformed_pixels]. They are always contiguous.
        let inside = |start: f32, size: f32, limit: GuestUSize, a: f32, t: f32, from: f32, to: f32| {
            let pixels = start.round().max(0.0) as GuestUSize
                ..(start + size).round().min(limit as f32) as GuestUSize;
            let mut inside = pixels.filter(|&i| {
                let untransformed = a * (i as f32 + 0.5) + t;
                (0.0..1.0).contains(&((untransformed - from) / to))
            });
            let first = inside.next()?;
            Some(first as usize..inside.last().unwrap_or(first) as usize + 1)
        };
        let (at, size) = (bounding_rect.origin, bounding_rect.size);
        let (from, to) = (rect.origin, rect.size);
        let (Some(xs), Some(ys)) = (
            inside(at.x, size.width, data.width, inv.a, inv.tx, from.x, to.width),
            inside(at.y, size.height, data.height, inv.d, inv.ty, from.y, to.height),
        ) else {
            return true;
        };
        for y in ys {
            let row = (data.height as usize - 1 - y) * data.bytes_per_row as usize;
            self.pixels[row + xs.start * 4..row + xs.end * 4].fill(0);
        }
        true
    }

    /// Draws `image` into `rect` like the generic loop in [draw_image], but
    /// row by row for the common case of a transform without rotation or
    /// shear. Returns false (drawing nothing) if the case doesn't apply.
    fn draw_image_axis_aligned(&mut self, rect: CGRect, image: &Image) -> bool {
        let inv = self.transform.invert();
        if inv.b != 0.0 || inv.c != 0.0 || rect.size.width <= 0.0 || rect.size.height <= 0.0 {
            return false;
        }
        let bounding_rect = self.transform.apply_to_rect(rect);
        let x_start = bounding_rect.origin.x.round().max(0.0) as GuestUSize;
        let y_start = bounding_rect.origin.y.round().max(0.0) as GuestUSize;
        let x_end = (bounding_rect.origin.x + bounding_rect.size.width)
            .round()
            .min(self.width() as f32) as GuestUSize;
        let y_end = (bounding_rect.origin.y + bounding_rect.size.height)
            .round()
            .min(self.height() as f32) as GuestUSize;
        let (iw, ih) = image.dimensions();
        let pixels = image.pixels();
        // Texel column for each destination column, computed once.
        let cols: Vec<Option<usize>> = (x_start..x_end)
            .map(|x| {
                let ux = inv.a * (x as f32 + 0.5) + inv.tx;
                let xw = (ux - rect.origin.x) / rect.size.width;
                (0.0..1.0)
                    .contains(&xw)
                    .then(|| ((iw as f32 * xw) as i32).clamp(0, iw as i32 - 1) as usize)
            })
            .collect();
        // The usual context can be written to directly: opaque pixels are copied,
        // and pixels drawn on nothing only go through the colour conversion.
        let direct = self.blend_mode == kCGBlendModeNormal
            && self.bitmap_info.color_space == kCGColorSpaceGenericRGB
            && self.bitmap_info.alpha_info == kCGImageAlphaPremultipliedLast;
        for y in y_start..y_end {
            let uy = inv.d * (y as f32 + 0.5) + inv.ty;
            let yw = (uy - rect.origin.y) / rect.size.height;
            if !(0.0..1.0).contains(&yw) {
                continue;
            }
            let ty = (ih as f32 * (1.0 - yw)) as i32;
            if ty < 0 || ty >= ih as i32 {
                continue;
            }
            let row = &pixels[ty as usize * iw as usize * 4..][..iw as usize * 4];
            if direct {
                let data = self.bitmap_info;
                let to = (data.height - 1 - y) as usize * data.bytes_per_row as usize
                    + x_start as usize * 4;
                let to = &mut self.pixels[to..][..cols.len() * 4];
                let mut slow = Vec::new();
                for (i, (to, tx)) in to.chunks_exact_mut(4).zip(&cols).enumerate() {
                    let Some(tx) = *tx else { continue };
                    let from: [u8; 4] = row[tx * 4..tx * 4 + 4].try_into().unwrap();
                    if from[3] == 255 {
                        to.copy_from_slice(&from);
                    } else if *to == [0; 4] {
                        let [r, g, b, a] = from.map(usize::from);
                        let (colour, alpha) = &*DRAWN_ON_NOTHING;
                        to.copy_from_slice(&[colour[r], colour[g], colour[b], alpha[a]]);
                    } else {
                        slow.push((i, tx));
                    }
                }
                for (i, tx) in slow {
                    if let Some(color) = image.get_pixel((tx as i32, ty)) {
                        let coords = (x_start as i32 + i as i32, y as i32);
                        self.put_pixel(coords, color, /* blend: */ true);
                    }
                }
                continue;
            }
            for (x, tx) in (x_start..x_end).zip(cols.iter()) {
                let Some(tx) = *tx else { continue };
                let rgba: [u8; 4] = row[tx * 4..tx * 4 + 4].try_into().unwrap();
                let coords = (x as i32, y as i32);
                if !self.put_opaque_rgba8(coords, rgba) {
                    if let Some(color) = image.get_pixel((tx as i32, ty)) {
                        self.put_pixel(coords, color, /* blend: */ true);
                    }
                }
            }
        }
        true
    }

    /// Takes a [CGRect] and applies the current transform to it, and iterates
    /// over the transformed, clipped, absolute integer pixel co-ordinates in
    /// raster order for the target bitmap while providing floating-point
    /// co-ordinates from (0,0) to (1,1) as a reference for sampling e.g. a
    /// texture.
    pub fn iter_transformed_pixels(
        &self,
        untransformed_rect: CGRect,
    ) -> impl Iterator<Item = ((i32, i32), (f32, f32))> {
        let bounding_rect = self.transform.apply_to_rect(untransformed_rect);

        let x_start = bounding_rect.origin.x.round().max(0.0) as GuestUSize;
        let y_start = bounding_rect.origin.y.round().max(0.0) as GuestUSize;
        let x_end = (bounding_rect.origin.x + bounding_rect.size.width)
            .round()
            .min(self.width() as f32) as GuestUSize;
        let y_end = (bounding_rect.origin.y + bounding_rect.size.height)
            .round()
            .min(self.height() as f32) as GuestUSize;

        let inverse_transform = self.transform.invert();

        // TODO: Doing a matrix multiply per-pixel is not optimally efficient.
        // A scanline rasterizer would be better, though we should probably use
        // an existing library for this.
        (y_start..y_end).flat_map(move |y| {
            (x_start..x_end).flat_map(move |x| {
                let untransformed = inverse_transform.apply_to_point(CGPoint {
                    x: x as f32 + 0.5,
                    y: y as f32 + 0.5,
                });
                let x_within =
                    (untransformed.x - untransformed_rect.origin.x) / untransformed_rect.size.width;
                let y_within = (untransformed.y - untransformed_rect.origin.y)
                    / untransformed_rect.size.height;
                if !(0.0..1.0).contains(&x_within) || !(0.0..1.0).contains(&y_within) {
                    None
                } else {
                    Some(((x as i32, y as i32), (x_within, y_within)))
                }
            })
        })
    }
}

#[cfg(test)]
#[test]
fn fast_paths_match_generic_code() {
    use super::CGSize;
    let (w, h) = (23u32, 17u32);
    let info = CGBitmapContextData {
        data: crate::mem::Ptr::null(),
        data_is_owned: false,
        width: w,
        height: h,
        bits_per_component: 8,
        bytes_per_row: w * 4,
        color_space: kCGColorSpaceGenericRGB,
        alpha_info: kCGImageAlphaPremultipliedLast,
    };
    // Every value of alpha, on an empty and on a used background.
    let image: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let a = i % 256;
            [a * (i % 7) / 6, a * (i % 5) / 4, a, a].map(|c| c as u8)
        })
        .collect();
    let image = Image::from_pixel_vec(image, (w, h));
    let used: Vec<u8> = (0..w * h * 4).map(|i| (i % 3 * 60) as u8).collect();
    let scale = CGAffineTransform::make_scale(1.7, 1.3);
    for transform in [CGAffineTransformIdentity, scale, scale.translate(2.3, -4.6)] {
        for background in [vec![0; used.len()], used.clone()] {
            for rect in [(0.0, 0.0, 23.0, 17.0), (2.2, 3.7, 8.5, 6.1), (-3.0, 5.0, 60.0, 2.0)] {
                let rect = CGRect {
                    origin: CGPoint { x: rect.0, y: rect.1 },
                    size: CGSize { width: rect.2, height: rect.3 },
                };
                let draw = |f: &dyn Fn(&mut CGBitmapContextDrawer)| {
                    let mut pixels = background.clone();
                    f(&mut CGBitmapContextDrawer {
                        bitmap_info: info,
                        rgb_fill_color: (0.0, 0.0, 0.0, 0.0),
                        blend_mode: kCGBlendModeNormal,
                        transform,
                        pixels: &mut pixels,
                    });
                    pixels
                };
                let cleared = draw(&|d| assert!(d.clear_rect_axis_aligned(rect)));
                let generic = draw(&|d| {
                    for (at, _) in d.iter_transformed_pixels(rect) {
                        d.put_pixel(at, (0.0, 0.0, 0.0, 0.0), false);
                    }
                });
                assert!(cleared == generic, "clear {rect:?}");
                let drawn = draw(&|d| assert!(d.draw_image_axis_aligned(rect, &image)));
                let generic = draw(&|d| {
                    for (at, (u, v)) in d.iter_transformed_pixels(rect) {
                        let texel = ((w as f32 * u) as i32, (h as f32 * (1.0 - v)) as i32);
                        let i = (texel.1 as usize * w as usize + texel.0 as usize) * 4;
                        let Some(rgba) = image.pixels().get(i..i + 4) else {
                            continue;
                        };
                        if !d.put_opaque_rgba8(at, rgba.try_into().unwrap()) {
                            d.put_pixel(at, image.get_pixel(texel).unwrap(), true);
                        }
                    }
                });
                assert!(drawn == generic, "draw {rect:?}");
            }
        }
    }
}

#[cfg(test)]
#[test]
fn test_iter_transformed_pixels() {
    use super::CGSize;

    fn make_context(
        width: GuestUSize,
        height: GuestUSize,
        transform: CGAffineTransform,
    ) -> CGBitmapContextDrawer<'static> {
        CGBitmapContextDrawer {
            bitmap_info: CGBitmapContextData {
                data: crate::mem::Ptr::null(),
                data_is_owned: false,
                width,
                height,
                bits_per_component: 8,
                bytes_per_row: 3 * width,
                color_space: "kCGColorSpaceGenericRGB",
                alpha_info: 0,
            },
            rgb_fill_color: (0.0, 0.0, 0.0, 0.0),
            blend_mode: kCGBlendModeNormal,
            transform,
            pixels: &mut [],
        }
    }

    let square_2x2_at_0_0 = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: 2.0,
            height: 2.0,
        },
    };
    let square_2x2_at_2_2 = CGRect {
        origin: CGPoint { x: 2.0, y: 2.0 },
        size: CGSize {
            width: 2.0,
            height: 2.0,
        },
    };
    let square_4x4_at_0_0 = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: 4.0,
            height: 4.0,
        },
    };

    let upright_square_2x2_at_0_0 = [
        ((0, 0), (0.25, 0.25)),
        ((1, 0), (0.75, 0.25)),
        ((0, 1), (0.25, 0.75)),
        ((1, 1), (0.75, 0.75)),
    ];
    let inverted_square_2x2_at_0_0 = [
        ((0, 0), (0.75, 0.75)),
        ((1, 0), (0.25, 0.75)),
        ((0, 1), (0.75, 0.25)),
        ((1, 1), (0.25, 0.25)),
    ];
    let corner_pixel_of_upright_square_2x2_at_1_1 = [((1, 1), (0.25, 0.25))];

    // Constructed by hand so the results are precise
    let rotation_by_180deg = CGAffineTransform {
        a: -1.0,
        c: 0.0,
        b: 0.0,
        d: -1.0,
        tx: 0.0,
        ty: 0.0,
    };

    assert!(make_context(2, 2, CGAffineTransformIdentity)
        .iter_transformed_pixels(square_2x2_at_0_0)
        .eq(upright_square_2x2_at_0_0.into_iter()));
    assert!(
        make_context(2, 2, CGAffineTransform::make_translation(-2.0, -2.0))
            .iter_transformed_pixels(square_2x2_at_2_2)
            .eq(upright_square_2x2_at_0_0.into_iter())
    );
    assert!(
        make_context(2, 2, CGAffineTransform::make_translation(-1.0, -1.0))
            .iter_transformed_pixels(square_2x2_at_2_2)
            .eq(corner_pixel_of_upright_square_2x2_at_1_1.into_iter())
    );
    assert!(make_context(2, 2, CGAffineTransform::make_scale(0.5, 0.5))
        .iter_transformed_pixels(square_4x4_at_0_0)
        .eq(upright_square_2x2_at_0_0.into_iter()));
    assert!(make_context(2, 2, rotation_by_180deg.translate(-2.0, -2.0))
        .iter_transformed_pixels(square_2x2_at_0_0)
        .eq(inverted_square_2x2_at_0_0.into_iter()));
}

/// Implementation of `CGContextFillRect` (`clear` == [false]) and
/// `CGContextClearRect` (`clear` == [true]) for `CGBitmapContext`.
pub(super) fn fill_rect(env: &mut Environment, context: CGContextRef, rect: CGRect, clear: bool) {
    let mask = env.objc.borrow::<CGContextHostObject>(context).clip_mask;
    if let (Some((mask_rect, mask_image, _)), false) = (mask, clear) {
        let image = cg_image::borrow_image(&env.objc, mask_image);
        let (iw, ih) = image.dimensions();
        let mut drawer = CGBitmapContextDrawer::new(&env.objc, &mut env.mem, context);
        let color = drawer.rgb_fill_color();
        for ((x, y), (u, v)) in drawer.iter_transformed_pixels(rect) {
            let ux = rect.origin.x + u * rect.size.width;
            let uy = rect.origin.y + v * rect.size.height;
            let mu = (ux - mask_rect.origin.x) / mask_rect.size.width;
            let mv = (uy - mask_rect.origin.y) / mask_rect.size.height;
            if !(0.0..1.0).contains(&mu) || !(0.0..1.0).contains(&mv) {
                continue;
            }
            let tx = (iw as f32 * mu) as i32;
            let ty = (ih as f32 * (1.0 - mv)) as i32;
            let Some((_, _, _, a)) = image.get_pixel((tx, ty)) else {
                continue;
            };
            if a <= 0.0 {
                continue;
            }
            let c = (color.0 * a, color.1 * a, color.2 * a, color.3 * a);
            drawer.put_pixel((x, y), c, /* blend: */ true);
        }
        return;
    }
    let mut drawer = CGBitmapContextDrawer::new(&env.objc, &mut env.mem, context);
    let color = if clear {
        (0.0, 0.0, 0.0, 0.0)
    } else {
        drawer.rgb_fill_color()
    };
    if clear && drawer.clear_rect_axis_aligned(rect) {
        return;
    }
    // TODO: correct anti-aliasing
    for ((x, y), _) in drawer.iter_transformed_pixels(rect) {
        drawer.put_pixel((x, y), color, /* blend: */ !clear)
    }
}

/// Implementation of `CGContextDrawImage` for `CGBitmapContext`.
pub(super) fn draw_image(
    env: &mut Environment,
    context: CGContextRef,
    rect: CGRect,
    image: CGImageRef,
) {
    // Like Apple's, drawing a NULL image does nothing.
    if image == crate::objc::nil || context == crate::objc::nil {
        log!("CGContextDrawImage: NULL image or context, nothing drawn");
        return;
    }
    let image = cg_image::borrow_image(&env.objc, image);
    let started = std::time::Instant::now();

    let mut drawer = CGBitmapContextDrawer::new(&env.objc, &mut env.mem, context);

    //let _ = std::fs::write(
    //  format!(
    //      "image-{:?}-{:?}.data",
    //      (image as *const _ as *const ()),
    //      image.dimensions()
    //  ),
    //  image.pixels()
    //);

    //let _ = std::fs::write(
    //  format!(
    //      "bitmap-{:?}-{:?}-before.data",
    //      (image as *const _ as *const ()),
    //      (drawer.width(), drawer.height())
    //  ),
    //  &drawer.pixels
    //);

    let (image_width, image_height) = image.dimensions();

    // TODO: non-nearest-neighbour filtering? (what does CG actually do?)

    if drawer.draw_image_axis_aligned(rect, image) {
        if started.elapsed().as_millis() > 30 && std::env::var_os("TOUCHHLE_LOG_TIME").is_some() {
            log!(
                "CGContextDrawImage {:?} took {:?}",
                image.dimensions(),
                started.elapsed()
            );
        }
        return;
    }

    for ((x, y), (texel_x, texel_y)) in drawer.iter_transformed_pixels(rect) {
        let texel_x = (image_width as f32 * texel_x) as i32;
        // Image is in top-to-bottom order, but the bitmap is bottom-to-top
        let texel_y = (image_height as f32 * (1.0 - texel_y)) as i32;
        if texel_x >= 0
            && texel_y >= 0
            && (texel_x as u32) < image_width
            && (texel_y as u32) < image_height
        {
            let i = (texel_y as usize * image_width as usize + texel_x as usize) * 4;
            let rgba: [u8; 4] = image.pixels()[i..i + 4].try_into().unwrap();
            if drawer.put_opaque_rgba8((x, y), rgba) {
                continue;
            }
        }
        // FIXME: might need alpha format conversion here
        if let Some(color) = image.get_pixel((texel_x, texel_y)) {
            drawer.put_pixel((x, y), color, /* blend: */ true)
        }
    }
    if started.elapsed().as_millis() > 30 {
        log_dbg!(
            "CGContextDrawImage {:?} took {:?}",
            image.dimensions(),
            started.elapsed()
        );
        if std::env::var_os("TOUCHHLE_LOG_TIME").is_some() {
            log!(
                "CGContextDrawImage {:?} took {:?}",
                image.dimensions(),
                started.elapsed()
            );
        }
    }

    //let _ = std::fs::write(
    //  format!(
    //      "bitmap-{:?}-{:?}-after.data",
    //      (image as *const _ as *const ()),
    //      (drawer.width(), drawer.height())
    //  ),
    //  &drawer.pixels
    //);
}

#[allow(rustdoc::broken_intra_doc_links)] // https://github.com/rust-lang/rust/issues/83049
/// Shortcut for [crate::frameworks::core_animation::composition]. This is a
/// workaround for not having a `&mut Environment` that should eventually be
/// removed somehow (TODO).
pub fn get_data(objc: &ObjC, context: CGContextRef) -> (GuestUSize, GuestUSize, MutVoidPtr) {
    let host_obj = objc.borrow::<CGContextHostObject>(context);
    let CGContextSubclass::CGBitmapContext(bitmap_data) = host_obj.subclass;
    (bitmap_data.width, bitmap_data.height, bitmap_data.data)
}

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(CGBitmapContextCreate(_, _, _, _, _, _, _)),
    export_c_func!(CGBitmapContextCreateImage(_)),
    export_c_func!(CGBitmapContextGetData(_)),
    export_c_func!(CGBitmapContextGetWidth(_)),
    export_c_func!(CGBitmapContextGetHeight(_)),
    export_c_func!(CGBitmapContextGetBytesPerRow(_)),
];
