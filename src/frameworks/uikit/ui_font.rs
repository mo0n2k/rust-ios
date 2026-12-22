/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `UIFont`.

use super::ui_graphics::UIGraphicsGetCurrentContext;
use crate::font::{Font, TextAlignment, WrapMode};
use crate::frameworks::core_graphics::cg_bitmap_context::CGBitmapContextDrawer;
use crate::frameworks::core_graphics::{CGFloat, CGPoint, CGRect, CGSize};
use crate::frameworks::foundation::ns_string::{from_rust_string, get_static_str, to_rust_string};
use crate::frameworks::foundation::NSInteger;
use crate::objc::{autorelease, id, msg, nil, objc_classes, release, retain, Class, ClassExports, HostObject};
use crate::Environment;
use std::collections::HashMap;
use std::ops::Range;

#[derive(Default)]
pub(super) struct State {
    fonts: HashMap<FontKind, Font>,
    sans_regular_ja: Option<Font>,
    sans_bold_ja: Option<Font>,
    /// Fonts shipped in the app bundle: (normalized name, kind). Loaded on
    /// first use; their `Font`s go into `fonts`.
    bundle_fonts: Option<Vec<(String, FontKind)>>,
}
impl State {
    fn get_font_by_kind(&mut self, font_kind: FontKind) -> &Font {
        self.fonts
            .entry(font_kind)
            .or_insert_with(|| match font_kind {
                FontKind::MonoRegular => Font::mono_regular(),
                FontKind::MonoBold => Font::mono_bold(),
                FontKind::MonoBoldItalic => Font::mono_bold_italic(),
                FontKind::MonoItalic => Font::mono_italic(),
                FontKind::SansRegular => Font::sans_regular(),
                FontKind::SansBold => Font::sans_bold(),
                FontKind::SansBoldItalic => Font::sans_bold_italic(),
                FontKind::SansItalic => Font::sans_italic(),
                FontKind::SerifRegular => Font::serif_regular(),
                FontKind::SerifBold => Font::serif_bold(),
                FontKind::SerifBoldItalic => Font::serif_bold_italic(),
                FontKind::SerifItalic => Font::serif_italic(),
                FontKind::Inter => Font::inter(),
                FontKind::Bundle(_) => unreachable!(), // inserted when loaded
            })
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
enum FontKind {
    MonoRegular,
    MonoBold,
    MonoBoldItalic,
    MonoItalic,
    SansRegular,
    SansBold,
    SansBoldItalic,
    SansItalic,
    SerifRegular,
    SerifBold,
    SerifBoldItalic,
    SerifItalic,
    /// Inter, used by touchHLE's own UI (see `UI_FONT_NAME`).
    Inter,
    /// The n-th font the app ships in its bundle.
    Bundle(u16),
}

/// Lower-case a font name and drop spaces, dashes and `Regular`, so that
/// `Kautiva Pro`, `KautivaPro-Regular` and the file `Kautiva Pro.otf` match.
fn normalize_font_name(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_'))
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .replace("regular", "")
}

/// Find a font the app ships with this name, loading the app's fonts first.
fn find_bundle_font(env: &mut Environment, name: &str) -> Option<FontKind> {
    if env.framework_state.uikit.ui_font.bundle_fonts.is_none() {
        let mut list = Vec::new();
        let files: Vec<String> = env.bundle.app_fonts().iter().map(|s| s.to_string()).collect();
        for file in files {
            let path = format!("{}/{}", env.bundle.bundle_path().as_str(), file);
            let Ok(bytes) = env.fs.read(crate::fs::GuestPath::new(&path)) else {
                log!("Couldn't read app font {}", path);
                continue;
            };
            let Some(font) = Font::try_from_vec(bytes) else {
                log!("Couldn't parse app font {}", path);
                continue;
            };
            let stem = file.rsplit('/').next().unwrap();
            let stem = stem.rsplit_once('.').map_or(stem, |(s, _)| s);
            let kind = FontKind::Bundle(list.len() as u16);
            env.framework_state.uikit.ui_font.fonts.insert(kind, font);
            log_dbg!("Loaded app font {} as {:?}", path, normalize_font_name(stem));
            list.push((normalize_font_name(stem), kind));
        }
        env.framework_state.uikit.ui_font.bundle_fonts = Some(list);
    }
    let wanted = normalize_font_name(name);
    env.framework_state.uikit.ui_font.bundle_fonts.as_ref().unwrap().iter().find(|(n, _)| *n == wanted).map(|&(_, k)| k)
}

struct UIFontHostObject {
    size: CGFloat,
    kind: FontKind,
    /// The font name reported by `fontName`. For fonts created with
    /// `fontWithName:size:` this is the requested name, even when touchHLE
    /// substitutes a different font for rendering, so that apps comparing
    /// font names keep working.
    name: String,
}
impl HostObject for UIFontHostObject {}

/// Name reported by `fontName` for the system fonts. iPhone OS uses Helvetica
/// as its system font.
fn system_font_name(kind: FontKind) -> &'static str {
    match kind {
        FontKind::SansBold => "Helvetica-Bold",
        FontKind::SansItalic => "Helvetica-Oblique",
        _ => "Helvetica",
    }
}

/// Font name for touchHLE's own UI, such as `UIAlertView`: maps to Inter.
pub const UI_FONT_NAME: &str = "touchHLE-Inter";

/// Line break mode.
///
/// This is put here for convenience since it's font-related.
/// Apple puts it in its own header, also in UIKit.
pub type UILineBreakMode = NSInteger;
pub const UILineBreakModeWordWrap: UILineBreakMode = 0;
pub const UILineBreakModeCharacterWrap: UILineBreakMode = 1;
#[allow(dead_code)]
pub const UILineBreakModeClip: UILineBreakMode = 2;
#[allow(dead_code)]
pub const UILineBreakModeHeadTruncation: UILineBreakMode = 3;
pub const UILineBreakModeTailTruncation: UILineBreakMode = 4;
#[allow(dead_code)]
pub const UILineBreakModeMiddleTruncation: UILineBreakMode = 5;

/// Text alignment.
///
/// This is put here for convenience since it's font-related.
/// Apple puts it in its own header, also in UIKit.
pub type UITextAlignment = NSInteger;
pub const UITextAlignmentLeft: UITextAlignment = 0;
pub const UITextAlignmentCenter: UITextAlignment = 1;
pub const UITextAlignmentRight: UITextAlignment = 2;

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation UIFont: NSObject

// Values are checked against iPhone 3GS, iOS 4.0.1
+ (CGFloat)labelFontSize {
    17.0
}
+ (CGFloat)buttonFontSize {
    18.0
}
+ (CGFloat)smallSystemFontSize {
    12.0
}
+ (CGFloat)systemFontSize {
    14.0
}

+ (id)systemFontOfSize:(CGFloat)size {
    let host_object = UIFontHostObject {
        size,
        kind: FontKind::SansRegular,
        name: system_font_name(FontKind::SansRegular).to_string(),
    };
    let new = env.objc.alloc_object(this, Box::new(host_object), &mut env.mem);
    autorelease(env, new)
}
+ (id)boldSystemFontOfSize:(CGFloat)size {
    let host_object = UIFontHostObject {
        size,
        kind: FontKind::SansBold,
        name: system_font_name(FontKind::SansBold).to_string(),
    };
    let new = env.objc.alloc_object(this, Box::new(host_object), &mut env.mem);
    autorelease(env, new)
}
+ (id)italicSystemFontOfSize:(CGFloat)size {
    let host_object = UIFontHostObject {
        size,
        kind: FontKind::SansItalic,
        name: system_font_name(FontKind::SansItalic).to_string(),
    };
    let new = env.objc.alloc_object(this, Box::new(host_object), &mut env.mem);
    autorelease(env, new)
}
+ (id)fontWithName:(id)fontName // NSString*
            size:(CGFloat)fontSize {
    let font_name = to_rust_string(env, fontName).to_string();
    let bundle_kind = find_bundle_font(env, &font_name);
    let host_object = UIFontHostObject {
        kind: bundle_kind.or_else(|| get_equivalent_font(&font_name)).unwrap_or_else(|| {
            log!("No replacement found for font {}. Using system font instead.", font_name);
            FontKind::SansRegular
        }),
        size: fontSize,
        name: font_name,
    };
    let new = env.objc.alloc_object(this, Box::new(host_object), &mut env.mem);
    autorelease(env, new)
}

- (id)initWithCoder:(id)coder {
    // Nibs archive fonts by name and size. Return a font made the usual way.
    let key = get_static_str(env, "UIFontPointSize");
    let size: f32 = msg![env; coder decodeFloatForKey:key];
    let key = get_static_str(env, "UISystemFont");
    let system: bool = msg![env; coder decodeBoolForKey:key];
    let key = get_static_str(env, "UIFontTraits");
    let traits: NSInteger = msg![env; coder decodeIntegerForKey:key];
    let key = get_static_str(env, "UIFontName");
    let name: id = msg![env; coder decodeObjectForKey:key];
    let class: Class = msg![env; this class];
    let font: id = if system || name == nil {
        if traits & 2 != 0 {
            msg![env; class boldSystemFontOfSize:size]
        } else if traits & 1 != 0 {
            msg![env; class italicSystemFontOfSize:size]
        } else {
            msg![env; class systemFontOfSize:size]
        }
    } else {
        msg![env; class fontWithName:name size:size]
    };
    retain(env, font);
    release(env, this);
    font
}

- (id)fontWithSize:(CGFloat)size {
    let host = env.objc.borrow::<UIFontHostObject>(this);
    let host_object = UIFontHostObject { size, kind: host.kind, name: host.name.clone() };
    let class: Class = msg![env; this class];
    let new = env.objc.alloc_object(class, Box::new(host_object), &mut env.mem);
    autorelease(env, new)
}

- (id)copyWithZone:(crate::objc::NSZonePtr)_zone {
    retain(env, this)
}

- (id)fontName {
    // NSString*
    let name = env.objc.borrow::<UIFontHostObject>(this).name.clone();
    let name = from_rust_string(env, name);
    autorelease(env, name)
}

- (CGFloat)pointSize {
    env.objc.borrow::<UIFontHostObject>(this).size
}

- (CGFloat)ascender {
    let host_object = env.objc.borrow::<UIFontHostObject>(this);
    let font = env.framework_state.uikit.ui_font.get_font_by_kind(host_object.kind);
    font.ascent(host_object.size)
}
- (CGFloat)descender {
    let host_object = env.objc.borrow::<UIFontHostObject>(this);
    let font = env.framework_state.uikit.ui_font.get_font_by_kind(host_object.kind);
    font.descent(host_object.size)
}
- (CGFloat)leading {
    let host_object = env.objc.borrow::<UIFontHostObject>(this);
    let font = env.framework_state.uikit.ui_font.get_font_by_kind(host_object.kind);
    font.line_gap(host_object.size)
}

- (CGFloat)lineHeight {
    // This is calculated based on the documentation:
    // https://developer.apple.com/library/archive/documentation/TextFonts/Conceptual/CocoaTextArchitecture/FontHandling/FontHandling.html
    let ascender: CGFloat = msg![env; this ascender];
    let descender: CGFloat = msg![env; this descender];
    let leading: CGFloat = msg![env; this leading];
    assert!(descender <= 0.0);
    ascender + leading - descender
}

@end

};

fn convert_line_break_mode(ui_mode: UILineBreakMode) -> WrapMode {
    match ui_mode {
        UILineBreakModeWordWrap => WrapMode::Word,
        UILineBreakModeCharacterWrap => WrapMode::Char,
        // TODO: support this properly; fake support is so that UILabel works,
        // which has this as its default line break mode
        UILineBreakModeTailTruncation => WrapMode::Word,
        _ => unimplemented!("TODO: line break mode {}", ui_mode),
    }
}

#[rustfmt::skip]
fn get_font<'a>(state: &'a mut State, kind: FontKind, text: &str) -> &'a Font {
    // The default fonts (see font.rs) are the Liberation family, which are a
    // good substitute for Helvetica, the iPhone OS system font. Unfortunately,
    // there is no CJK support in these fonts. To support Super Monkey Ball in
    // Japanese, let's fall back to Noto Sans JP when necessary.
    // FIXME: This heuristic is incomplete and a proper font fallback system
    // should be used instead.
    for c in text.chars() {
        let c = c as u32;
        if (0x3000..=0x30FF).contains(&c) || // JA punctuation, kana
           (0xFF00..=0xFFEF).contains(&c) || // full-width/half-width chars
           (0x4e00..=0x9FA0).contains(&c) || // various kanji
           (0x3400..=0x4DBF).contains(&c) { // more kanji
            match kind {
                // CJK has no italic equivalent
                FontKind::MonoRegular | FontKind::MonoItalic | FontKind::SansRegular | FontKind::SansItalic | FontKind::SerifRegular | FontKind::SerifItalic | FontKind::Inter | FontKind::Bundle(_) => {
                    if state.sans_regular_ja.is_none() {
                        state.sans_regular_ja = Some(Font::sans_regular_ja());
                    }
                    return state.sans_regular_ja.as_ref().unwrap();
                },
                FontKind::MonoBold | FontKind::MonoBoldItalic | FontKind::SansBold | FontKind::SansBoldItalic | FontKind::SerifBold | FontKind::SerifBoldItalic => {
                    if state.sans_bold_ja.is_none() {
                        state.sans_bold_ja = Some(Font::sans_bold_ja());
                    }
                    return state.sans_bold_ja.as_ref().unwrap();
                },
            }
        }
    }

    // A translation can have letters the game's own font lacks.
    if let FontKind::Bundle(_) = kind {
        if crate::lang::game_can_draw() && !text.is_ascii() {
            let font = state.get_font_by_kind(kind);
            let missing = |c: char| {
                c.is_alphabetic() && (c as u32) < 0x1_0000 && font.glyph_id_for_char(c as u16).0 == 0
            };
            if text.chars().any(missing) {
                return state.get_font_by_kind(FontKind::SansBold);
            }
        }
    }

    state.get_font_by_kind(kind)
}

/// Called by the `sizeWithFont:` method family on `NSString`.
pub fn size_with_font(
    env: &mut Environment,
    font: id,
    text: &str,
    constrained: Option<(CGSize, UILineBreakMode)>,
) -> CGSize {
    let translated = crate::lang::game(text);
    let text = translated.as_deref().unwrap_or(text);
    let host_object = env.objc.borrow::<UIFontHostObject>(font);

    let font = get_font(
        &mut env.framework_state.uikit.ui_font,
        host_object.kind,
        text,
    );

    let wrap = constrained.map(|(size, ui_mode)| (size.width, convert_line_break_mode(ui_mode)));

    // Like iOS, only count the whole lines that fit in the constrained height.
    let fitted = constrained.and_then(|(size, _)| {
        fit_height(size.height).and_then(|h| font.fit_to_height(host_object.size, text, wrap, h, false))
    });
    let text = fitted.as_deref().unwrap_or(text);

    let (width, height) = font.calculate_text_size(host_object.size, text, wrap);

    CGSize { width, height }
}

/// The height limit for line fitting: none for a zero or negative height,
/// which some apps pass to mean "unconstrained".
fn fit_height(height: CGFloat) -> Option<CGFloat> {
    (height > 0.0).then_some(height)
}

/// Determine how the text lines will be rendered given a constraint
pub fn break_lines_with_font<'a>(
    env: &mut Environment,
    font: id,
    text: &'a str,
    constrained: Option<(CGSize, UILineBreakMode)>,
) -> Vec<(f32, &'a str)> {
    let host_object = env.objc.borrow::<UIFontHostObject>(font);

    let font = get_font(
        &mut env.framework_state.uikit.ui_font,
        host_object.kind,
        text,
    );

    let wrap = constrained.map(|(size, ui_mode)| (size.width, convert_line_break_mode(ui_mode)));

    font.break_lines(host_object.size, text, wrap)
}

#[inline(always)]
pub fn draw_font_glyph(
    drawer: &mut CGBitmapContextDrawer,
    raster_glyph: crate::font::RasterGlyph,
    fill_color: (f32, f32, f32, f32),
    clip_x: Option<Range<f32>>,
    clip_y: Option<Range<f32>>,
) {
    let mut glyph_rect = {
        let (x, y) = raster_glyph.origin();
        let (width, height) = raster_glyph.dimensions();
        CGRect {
            origin: CGPoint { x, y },
            size: CGSize {
                width: width as f32,
                height: height as f32,
            },
        }
    };
    // The code in font.rs won't and can't clip glyphs hanging over the right
    // and bottom sides of the rect, so it has to be done here. Bear in mind
    // that this must not incorrectly affect the texture co-ordinates, otherwise
    // the glyphs become squashed instead.
    // Note that there isn't clipping for the other sides currently because it
    // doesn't seem to be needed.
    if let Some(clip_x) = clip_x {
        if glyph_rect.origin.x >= clip_x.end {
            return;
        }
        if glyph_rect.origin.x + glyph_rect.size.width > clip_x.end {
            glyph_rect.size.width = clip_x.end - glyph_rect.origin.x;
        }
    }
    if let Some(clip_y) = clip_y {
        if glyph_rect.origin.y >= clip_y.end {
            return;
        }
        if glyph_rect.origin.y + glyph_rect.size.height > clip_y.end {
            glyph_rect.size.height = clip_y.end - glyph_rect.origin.y;
        }
    }

    for ((x, y), (tex_x, tex_y)) in drawer.iter_transformed_pixels(glyph_rect) {
        // TODO: bilinear sampling
        let coverage = raster_glyph.pixel_at((
            (tex_x * glyph_rect.size.width - 0.5).round() as i32,
            (tex_y * glyph_rect.size.height - 0.5).round() as i32,
        ));
        let (r, g, b, a) = fill_color;
        let (r, g, b, a) = (r * coverage, g * coverage, b * coverage, a * coverage);
        drawer.put_pixel((x, y), (r, g, b, a), /* blend: */ true);
    }
}

/// Called by the `drawAtPoint:` method family on `NSString`.
pub fn draw_at_point(
    env: &mut Environment,
    font: id,
    text: &str,
    point: CGPoint,
    width_and_line_break_mode: Option<(CGFloat, UILineBreakMode)>,
) -> CGSize {
    let translated = crate::lang::game(text);
    let text = translated.as_deref().unwrap_or(text);
    let context = UIGraphicsGetCurrentContext(env);

    let host_object = env.objc.borrow::<UIFontHostObject>(font);

    let font = get_font(
        &mut env.framework_state.uikit.ui_font,
        host_object.kind,
        text,
    );

    let width_and_line_break_mode =
        width_and_line_break_mode.map(|(width, ui_mode)| (width, convert_line_break_mode(ui_mode)));
    let clip_x = width_and_line_break_mode.map(|(width, _)| point.x..(point.x + width));
    let (width, height) =
        font.calculate_text_size(host_object.size, text, width_and_line_break_mode);

    let mut drawer = CGBitmapContextDrawer::new(&env.objc, &mut env.mem, context);
    let fill_color = drawer.rgb_fill_color();
    // Rasterize at device resolution in magnified (HD) contexts.
    let s = drawer.supersample_factor();
    drawer.prescale(s);
    let clip_x = clip_x.map(|r| (r.start * s)..(r.end * s));

    font.draw(
        host_object.size * s,
        text,
        (point.x * s, point.y * s),
        width_and_line_break_mode.map(|(width, mode)| (width * s, mode)),
        TextAlignment::Left,
        |raster_glyph| {
            draw_font_glyph(
                &mut drawer,
                raster_glyph,
                fill_color,
                clip_x.clone(),
                /* clip_y: */ None,
            )
        },
    );

    CGSize { width, height }
}

/// Called by the `drawInRect:` method family on `NSString`.
pub fn draw_in_rect(
    env: &mut Environment,
    font: id,
    text: &str,
    rect: CGRect,
    line_break_mode: UILineBreakMode,
    alignment: UITextAlignment,
) -> CGSize {
    let translated = crate::lang::game(text);
    let text = translated.as_deref().unwrap_or(text);
    let context = UIGraphicsGetCurrentContext(env);

    let text_size = size_with_font(env, font, text, Some((rect.size, line_break_mode)));

    let host_object = env.objc.borrow::<UIFontHostObject>(font);

    let font = get_font(
        &mut env.framework_state.uikit.ui_font,
        host_object.kind,
        text,
    );

    // Like iOS, draw only the whole lines that fit in the rect, so a line
    // isn't half cut off; tail truncation marks the cut with an ellipsis.
    let fitted = fit_height(rect.size.height).and_then(|h| {
        font.fit_to_height(
            host_object.size,
            text,
            Some((rect.size.width, convert_line_break_mode(line_break_mode))),
            h,
            line_break_mode == UILineBreakModeTailTruncation,
        )
    });
    let text = fitted.as_deref().unwrap_or(text);

    let mut drawer = CGBitmapContextDrawer::new(&env.objc, &mut env.mem, context);
    let fill_color = drawer.rgb_fill_color();
    // Rasterize at device resolution in magnified (HD) contexts.
    let s = drawer.supersample_factor();
    drawer.prescale(s);
    let rect = CGRect {
        origin: CGPoint {
            x: rect.origin.x * s,
            y: rect.origin.y * s,
        },
        size: CGSize {
            width: rect.size.width * s,
            height: rect.size.height * s,
        },
    };

    let (origin_x_offset, alignment) = match alignment {
        UITextAlignmentLeft => (0.0, TextAlignment::Left),
        UITextAlignmentCenter => (rect.size.width / 2.0, TextAlignment::Center),
        UITextAlignmentRight => (rect.size.width, TextAlignment::Right),
        _ => unimplemented!(),
    };

    font.draw(
        host_object.size * s,
        text,
        (rect.origin.x + origin_x_offset, rect.origin.y),
        Some((rect.size.width, convert_line_break_mode(line_break_mode))),
        alignment,
        |raster_glyph| {
            draw_font_glyph(
                &mut drawer,
                raster_glyph,
                fill_color,
                /* clip_x: */ Some(rect.origin.x..(rect.origin.x + rect.size.width)),
                /* clip_y: */ Some(rect.origin.y..(rect.origin.y + rect.size.height)),
            )
        },
    );

    text_size
}

fn get_equivalent_font(system_font: &str) -> Option<FontKind> {
    // Maps every font found in every font family in an iOS 2 Simulator
    match system_font {
        // Font Family: Courier
        "Courier" => None,
        "Courier-BoldOblique" => None,
        "Courier-Oblique" => None,
        "Courier-Bold" => None,
        // Font Family: AppleGothic
        "AppleGothic" => None,
        // Font Family: Arial
        "ArialMT" => Some(FontKind::SansRegular),
        "Arial-BoldMT" => Some(FontKind::SansBold),
        "Arial-BoldItalicMT" => Some(FontKind::SansBoldItalic),
        "Arial-ItalicMT" => Some(FontKind::SansItalic),
        // Font Family: STHeiti TC
        "STHeitiTC-Light" => None,
        "STHeitiTC-Medium" => None,
        // Font Family: Hiragino Kaku Gothic ProN
        "HiraKakuProN-W6" => None,
        "HiraKakuProN-W3" => None,
        // Font Family: Courier New
        "CourierNewPS-BoldMT" => Some(FontKind::MonoRegular),
        "CourierNewPS-ItalicMT" => Some(FontKind::MonoBold),
        "CourierNewPS-BoldItalicMT" => Some(FontKind::MonoBoldItalic),
        "CourierNewPSMT" => Some(FontKind::MonoItalic),
        // Font Family: Zapfino
        "Zapfino" => None,
        // Font Family: Arial Unicode MS
        "ArialUnicodeMS" => None,
        // Font Family: STHeiti SC
        "STHeitiSC-Medium" => None,
        "STHeitiSC-Light" => None,
        // Font Family: American Typewriter
        "AmericanTypewriter" => Some(FontKind::MonoRegular),
        "AmericanTypewriter-Bold" => Some(FontKind::MonoBold),
        // Font Family: Helvetica
        "Helvetica-Oblique" => Some(FontKind::SansItalic),
        "Helvetica-BoldOblique" => Some(FontKind::SansBoldItalic),
        "Helvetica" => Some(FontKind::SansRegular),
        "Helvetica-Bold" => Some(FontKind::SansBold),
        // Not an iOS font: touchHLE's own UI (alerts) asks for it.
        UI_FONT_NAME => Some(FontKind::Inter),
        // Font Family: Marker Felt
        "MarkerFelt-Thin" => None,
        // Font Family: Helvetica Neue
        "HelveticaNeue" => Some(FontKind::SansRegular),
        "HelveticaNeue-Bold" => Some(FontKind::SansBold),
        // Font Family: DB LCD Temp
        "DBLCDTempBlack" => None,
        // Font Family: Verdana
        "Verdana-Bold" => None,
        "Verdana-BoldItalic" => None,
        "Verdana" => None,
        "Verdana-Italic" => None,
        // Font Family: Times New Roman
        "TimesNewRomanPSMT" => Some(FontKind::SerifRegular),
        "TimesNewRomanPS-BoldMT" => Some(FontKind::SerifBold),
        "TimesNewRomanPS-BoldItalicMT" => Some(FontKind::SerifBoldItalic),
        "TimesNewRomanPS-ItalicMT" => Some(FontKind::SerifItalic),
        // Font Family: Georgia
        "Georgia-Bold" => None,
        "Georgia" => None,
        "Georgia-BoldItalic" => None,
        "Georgia-Italic" => None,
        _ => None,
    }
}
