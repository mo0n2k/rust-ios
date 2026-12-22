/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `UILabel`.

use crate::frameworks::core_graphics::cg_context::CGContextSetRGBFillColor;
use crate::frameworks::core_graphics::{CGFloat, CGPoint, CGRect, CGSize};
use crate::frameworks::foundation::ns_string::{from_rust_string, get_static_str, to_rust_string};
use crate::frameworks::foundation::NSInteger;
use crate::frameworks::uikit::ui_color;
use crate::frameworks::uikit::ui_font::{
    UILineBreakMode, UILineBreakModeHeadTruncation, UILineBreakModeMiddleTruncation,
    UILineBreakModeTailTruncation, UITextAlignment, UITextAlignmentCenter,
    UITextAlignmentLeft, UITextAlignmentRight,
};
use crate::frameworks::uikit::ui_graphics::UIGraphicsGetCurrentContext;
use crate::objc::{
    autorelease, id, impl_HostObject_with_superclass, msg, msg_class, msg_super, nil,
    objc_classes, release, retain, todo_objc_setter, ClassExports, NSZonePtr,
};

type UIBaselineAdjustment = NSInteger;

pub struct UILabelHostObject {
    superclass: super::UIViewHostObject,
    /// `NSString*`
    text: id,
    /// `UIFont*`
    font: id,
    /// `UIColor*`
    text_color: id,
    text_alignment: UITextAlignment,
    line_break_mode: UILineBreakMode,
    number_of_lines: NSInteger,
    adjusts_font_size: bool,
    minimum_font_size: CGFloat,
    minimum_scale_factor: CGFloat,
    /// `UIColor*`, nil for no shadow
    shadow_color: id,
    shadow_offset: CGSize,
}
impl_HostObject_with_superclass!(UILabelHostObject);
impl Default for UILabelHostObject {
    fn default() -> Self {
        UILabelHostObject {
            superclass: Default::default(),
            text: nil,
            font: nil,
            text_color: nil,
            text_alignment: UITextAlignmentLeft,
            line_break_mode: UILineBreakModeTailTruncation,
            number_of_lines: 1,
            adjusts_font_size: false,
            minimum_font_size: 0.0,
            minimum_scale_factor: 0.0,
            shadow_color: nil,
            shadow_offset: CGSize { width: 0.0, height: -1.0 },
        }
    }
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation UILabel: UIView

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<UILabelHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

- (id)initWithCoder:(id)coder {
    let this: id = msg_super![env; this initWithCoder:coder];

    // TODO: Decode other property values from the coder
    () = msg![env; this setFont:nil];

    let key_ns_string = get_static_str(env, "UIText");
    let text: id = msg![env; coder decodeObjectForKey:key_ns_string];
    () = msg![env; this setText:text];

    let key_ns_string = get_static_str(env, "UITextColor");
    let text_color: id = msg![env; coder decodeObjectForKey:key_ns_string];
    () = msg![env; this setTextColor:text_color];

    let key_ns_string = get_static_str(env, "UIBackgroundColor");
    let bg_color: id = msg![env; coder decodeObjectForKey:key_ns_string];
    let bg_color = if bg_color == nil {
        // Setting nil to the background color will fall back
        // to a white color, but testing with BoD screens,
        // it seems to use the transparent one
        msg_class![env; UIColor clearColor]
    } else {
        bg_color
    };
    () = msg![env; this setBackgroundColor:bg_color];

    let key = get_static_str(env, "UIFont");
    if msg![env; coder containsValueForKey:key] {
        let font: id = msg![env; coder decodeObjectForKey:key];
        () = msg![env; this setFont:font];
    }
    let key = get_static_str(env, "UITextAlignment");
    let value: NSInteger = msg![env; coder decodeIntegerForKey:key];
    () = msg![env; this setTextAlignment:value];
    let key = get_static_str(env, "UINumberOfLines");
    if msg![env; coder containsValueForKey:key] {
        let value: NSInteger = msg![env; coder decodeIntegerForKey:key];
        () = msg![env; this setNumberOfLines:value];
    }
    let key = get_static_str(env, "UILineBreakMode");
    if msg![env; coder containsValueForKey:key] {
        let value: NSInteger = msg![env; coder decodeIntegerForKey:key];
        () = msg![env; this setLineBreakMode:value];
    }
    let key = get_static_str(env, "UIAdjustsFontSizeToFit");
    let adjusts: bool = msg![env; coder decodeBoolForKey:key];
    let key = get_static_str(env, "UIMinimumFontSize");
    let minimum_font_size: f32 = msg![env; coder decodeFloatForKey:key];
    let key = get_static_str(env, "UIMinimumScaleFactor");
    let minimum_scale_factor: f32 = msg![env; coder decodeFloatForKey:key];
    let key = get_static_str(env, "UIShadowColor");
    let shadow_color: id = msg![env; coder decodeObjectForKey:key];
    () = msg![env; this setShadowColor:shadow_color];
    let key = get_static_str(env, "UIShadowOffset");
    if msg![env; coder containsValueForKey:key] {
        let offset: CGSize = msg![env; coder decodeCGSizeForKey:key];
        () = msg![env; this setShadowOffset:offset];
    }
    {
        let host = env.objc.borrow_mut::<UILabelHostObject>(this);
        host.adjusts_font_size = adjusts;
        host.minimum_font_size = minimum_font_size;
        host.minimum_scale_factor = minimum_scale_factor;
    }

    // Built-in views don't have user-controlled opaqueness.
    () = msg_super![env; this setOpaque:false];
    this
}

- (id)initWithFrame:(CGRect)frame {
    let this: id = msg_super![env; this initWithFrame:frame];
    // These aren't redundant, the setters fetch the real defaults.
    () = msg![env; this setFont:nil];
    () = msg![env; this setTextColor:nil];
    () = msg![env; this setBackgroundColor:nil];
    // Built-in views don't have user-controlled opaqueness.
    () = msg_super![env; this setOpaque:false];
    this
}

- (())dealloc {
    let &UILabelHostObject {
        text,
        font,
        text_color,
        shadow_color,
        ..
    } = env.objc.borrow(this);
    release(env, shadow_color);
    release(env, text);
    release(env, font);
    release(env, text_color);
    msg_super![env; this dealloc]
}

// TODO: initWithCoder:

- (CGSize)sizeThatFits:(CGSize)size {
    let text: id = msg![env; this text];
    if text == nil {
        return CGSize { width: 0.0, height: 0.0 };
    }
    let font: id = msg![env; this font];
    let lines: NSInteger = msg![env; this numberOfLines];
    if lines == 1 {
        msg![env; text sizeWithFont:font]
    } else {
        let limit = CGSize { width: if size.width > 0.0 { size.width } else { 100000.0 }, height: 100000.0 };
        msg![env; text sizeWithFont:font constrainedToSize:limit]
    }
}

- (id)text {
    env.objc.borrow::<UILabelHostObject>(this).text
}
- (())setText:(id)new_text { // NSString*
    let new_text: id = msg![env; new_text copy];
    let old_text = std::mem::replace(
        &mut env.objc.borrow_mut::<UILabelHostObject>(this).text,
        new_text
    );
    release(env, old_text);

    () = msg![env; this setNeedsDisplay];
}

- (id)font {
    env.objc.borrow::<UILabelHostObject>(this).font
}
- (())setFont:(id)new_font { // UIFont*
    let new_font: id = if new_font == nil {
        // reset to default
        let size: CGFloat = 17.0;
        msg_class![env; UIFont systemFontOfSize:size]
    } else {
        new_font
    };

    let old_font = std::mem::replace(
        &mut env.objc.borrow_mut::<UILabelHostObject>(this).font,
        new_font
    );
    retain(env, new_font);
    release(env, old_font);

    () = msg![env; this setNeedsDisplay];
}

- (bool)adjustsFontSizeToFitWidth {
    env.objc.borrow::<UILabelHostObject>(this).adjusts_font_size
}
- (())setAdjustsFontSizeToFitWidth:(bool)adjusts {
    env.objc.borrow_mut::<UILabelHostObject>(this).adjusts_font_size = adjusts;
    () = msg![env; this setNeedsDisplay];
}

- (CGFloat)minimumFontSize {
    env.objc.borrow::<UILabelHostObject>(this).minimum_font_size
}
- (())setMinimumFontSize:(CGFloat)size {
    env.objc.borrow_mut::<UILabelHostObject>(this).minimum_font_size = size;
    () = msg![env; this setNeedsDisplay];
}
- (CGFloat)minimumScaleFactor {
    env.objc.borrow::<UILabelHostObject>(this).minimum_scale_factor
}
- (())setMinimumScaleFactor:(CGFloat)factor {
    env.objc.borrow_mut::<UILabelHostObject>(this).minimum_scale_factor = factor;
    () = msg![env; this setNeedsDisplay];
}

- (id)textColor {
    env.objc.borrow::<UILabelHostObject>(this).text_color
}
- (())setTextColor:(id)new_text_color { // UIFont*
    let new_text_color: id = if new_text_color == nil {
        msg_class![env; UIColor blackColor]
    } else {
        new_text_color
    };

    let old_text_color = std::mem::replace(
        &mut env.objc.borrow_mut::<UILabelHostObject>(this).text_color,
        new_text_color
    );
    retain(env, new_text_color);
    release(env, old_text_color);

    () = msg![env; this setNeedsDisplay];
}

- (())setBackgroundColor:(id)color { // UIColor*
    // This overrides the standard setBackgroundColor: accessor on UIView.
    // UILabel seems to default to white, and setting the background color to
    // nil also just gives white, rather than the normal transparency. I don't
    // know how or why it does that, but overriding this setter seems like a
    // reasonable way to match that behavior.
    let color: id = if color == nil {
        msg_class![env; UIColor whiteColor]
    } else {
        color
    };
    msg_super![env; this setBackgroundColor:color]
}

- (id)shadowColor {
    env.objc.borrow::<UILabelHostObject>(this).shadow_color
}
- (())setShadowColor:(id)color { // UIColor*
    retain(env, color);
    let old = std::mem::replace(&mut env.objc.borrow_mut::<UILabelHostObject>(this).shadow_color, color);
    release(env, old);
    () = msg![env; this setNeedsDisplay];
}
- (CGSize)shadowOffset {
    env.objc.borrow::<UILabelHostObject>(this).shadow_offset
}
- (())setShadowOffset:(CGSize)value {
    env.objc.borrow_mut::<UILabelHostObject>(this).shadow_offset = value;
    () = msg![env; this setNeedsDisplay];
}

- (())setOpaque:(bool)_opaque {
    // Built-in views don't have user-controlled opaqueness.
}

- (UITextAlignment)textAlignment {
    env.objc.borrow::<UILabelHostObject>(this).text_alignment
}
- (())setTextAlignment:(UITextAlignment)text_alignment { // UIFont*
    env.objc.borrow_mut::<UILabelHostObject>(this).text_alignment = text_alignment;
    () = msg![env; this setNeedsDisplay];
}

- (UILineBreakMode)lineBreakMode {
    env.objc.borrow::<UILabelHostObject>(this).line_break_mode
}
- (())setLineBreakMode:(UILineBreakMode)line_break_mode { // UIFont*
    env.objc.borrow_mut::<UILabelHostObject>(this).line_break_mode = line_break_mode;
    () = msg![env; this setNeedsDisplay];
}

- (NSInteger)numberOfLines {
    env.objc.borrow::<UILabelHostObject>(this).number_of_lines
}
- (())setNumberOfLines:(NSInteger)number {
    env.objc.borrow_mut::<UILabelHostObject>(this).number_of_lines = number;
    () = msg![env; this setNeedsDisplay];
}

- (())setBaselineAdjustment:(UIBaselineAdjustment)value {
    todo_objc_setter!(this, value);
}

- (())drawRect:(CGRect)_rect {
    let bounds: CGRect = msg![env; this bounds];
    let context = UIGraphicsGetCurrentContext(env);

    let &mut UILabelHostObject {
        text,
        font,
        text_color,
        text_alignment,
        line_break_mode,
        number_of_lines,
        adjusts_font_size,
        minimum_font_size,
        minimum_scale_factor,
        shadow_color,
        shadow_offset,
        ..
    } = env.objc.borrow_mut(this);
    if text == nil {
        return;
    }

    let single_line = number_of_lines == 1;
    let mut font = font;
    let mut text = text;

    // Translated here (not only when drawing), so that it can be made to fit.
    let translation = crate::lang::game(&to_rust_string(env, text));
    let (adjusts_font_size, minimum_scale_factor) = if translation.is_some() {
        (true, 0.6)
    } else {
        (adjusts_font_size, minimum_scale_factor)
    };
    if let Some(t) = &translation {
        text = from_rust_string(env, t.to_string());
        autorelease(env, text);
        let point_size: CGFloat = msg![env; font pointSize];
        let mut size = point_size;
        while !single_line && size > point_size * 0.6 {
            let limit = CGSize { width: bounds.size.width, height: 100000.0 };
            let needed: CGSize = msg![env; text sizeWithFont:font constrainedToSize:limit];
            if needed.height <= bounds.size.height {
                break;
            }
            size -= 0.5;
            font = msg![env; font fontWithSize:size];
        }
    }

    if single_line {
        let size: CGSize = msg![env; text sizeWithFont:font];
        // Shrink to fit, as UIKit does for adjustsFontSizeToFitWidth.
        if adjusts_font_size && size.width > bounds.size.width && size.width > 0.0 {
            let point_size: CGFloat = msg![env; font pointSize];
            let floor = minimum_font_size
                .max(point_size * minimum_scale_factor)
                .max(1.0)
                .min(point_size);
            let mut new_size = (point_size * bounds.size.width / size.width).max(floor);
            loop {
                let candidate: id = msg![env; font fontWithSize:new_size];
                let candidate_size: CGSize = msg![env; text sizeWithFont:candidate];
                if candidate_size.width <= bounds.size.width || new_size <= floor {
                    font = candidate;
                    break;
                }
                new_size = (new_size - 0.5).max(floor);
            }
        }
        // Truncate with an ellipsis rather than spilling past the label.
        let size: CGSize = msg![env; text sizeWithFont:font];
        if size.width > bounds.size.width + 0.5
            && matches!(
                line_break_mode,
                UILineBreakModeTailTruncation
                    | UILineBreakModeHeadTruncation
                    | UILineBreakModeMiddleTruncation
            )
        {
            let chars: Vec<char> = to_rust_string(env, text).chars().collect();
            let make = |keep: usize| -> String {
                let keep = keep.min(chars.len());
                match line_break_mode {
                    UILineBreakModeHeadTruncation => format!(
                        "...{}",
                        chars[chars.len() - keep..].iter().collect::<String>().trim_start()
                    ),
                    UILineBreakModeMiddleTruncation => {
                        let head = keep.div_ceil(2);
                        let tail = keep - head;
                        format!(
                            "{}...{}",
                            chars[..head].iter().collect::<String>().trim_end(),
                            chars[chars.len() - tail..].iter().collect::<String>().trim_start()
                        )
                    }
                    _ => format!("{}...", chars[..keep].iter().collect::<String>().trim_end()),
                }
            };
            // Binary search for the longest text that fits.
            let (mut lo, mut hi) = (0usize, chars.len());
            while lo < hi {
                let mid = (lo + hi).div_ceil(2);
                let candidate = from_rust_string(env, make(mid));
                let candidate_size: CGSize = msg![env; candidate sizeWithFont:font];
                release(env, candidate);
                if candidate_size.width <= bounds.size.width {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            text = from_rust_string(env, make(lo));
            autorelease(env, text);
        }
    }

    let calculated_size: CGSize = if single_line {
        msg![env; text sizeWithFont:font]
    } else {
        let mut constraint = bounds.size;
        if number_of_lines > 1 {
            let line_height: CGFloat = msg![env; font lineHeight];
            constraint.height = constraint.height.min(line_height * number_of_lines as CGFloat);
        }
        msg![env; text sizeWithFont:font
                  constrainedToSize:constraint
                      lineBreakMode:line_break_mode]
    };

    // UILabel always vertically centers text
    let rect = CGRect {
        origin: CGPoint {
            x: bounds.origin.x,
            y: bounds.origin.y + (bounds.size.height - calculated_size.height) / 2.0,
        },
        size: CGSize {
            width: bounds.size.width,
            // This is necessary for when the calculated size is actually larger
            // than the bounds.
            height: calculated_size.height,
        },
    };

    let mut passes = Vec::new();
    if shadow_color != nil {
        passes.push((shadow_color, shadow_offset.width, shadow_offset.height));
    }
    passes.push((text_color, 0.0, 0.0));
    for (color, dx, dy) in passes {
        let (r, g, b, a) = ui_color::get_rgba(&env.objc, color);
        CGContextSetRGBFillColor(env, context, r, g, b, a);
        let _size: CGSize = if single_line {
            let x_offset = match text_alignment {
                UITextAlignmentLeft => 0.0,
                UITextAlignmentCenter => 0.5,
                UITextAlignmentRight => 1.0,
                _ => 0.0,
            };
            let point = CGPoint {
                x: rect.origin.x + x_offset * (bounds.size.width - calculated_size.width) + dx,
                y: rect.origin.y + dy,
            };
            msg![env; text drawAtPoint:point
                              withFont:font]
        } else {
            let rect = CGRect {
                origin: CGPoint { x: rect.origin.x + dx, y: rect.origin.y + dy },
                size: rect.size,
            };
            msg![env; text drawInRect:rect
                             withFont:font
                        lineBreakMode:line_break_mode
                            alignment:text_alignment]
        };
    }
}

@end

};
