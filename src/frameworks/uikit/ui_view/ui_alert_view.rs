/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `UIAlertView`: a simple box with a title, a message and buttons, drawn
//! over the app. Pressing a button calls the delegate as UIKit does
//! (`alertView:clickedButtonAtIndex:`, `alertView:willDismissWithButtonIndex:`
//! and `alertView:didDismissWithButtonIndex:`).

use crate::abi::DotDotDot;
use crate::frameworks::core_graphics::{CGFloat, CGPoint, CGRect, CGSize};
use crate::frameworks::foundation::ns_string;
use crate::frameworks::foundation::{NSInteger, NSUInteger};
use crate::frameworks::uikit::ui_font::{UITextAlignmentCenter, UI_FONT_NAME};
use crate::frameworks::uikit::ui_view::ui_control::UIControlEventTouchUpInside;
use crate::objc::{
    id, msg, msg_class, msg_super, nil, objc_classes, release, retain, ClassExports, SEL,
};
use crate::Environment;
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Clone)]
struct Alert {
    title: id,
    message: id,
    delegate: id,
    buttons: Vec<id>, // NSString*, retained
    cancel_index: NSInteger,
    panel: id,
    visible: bool,
    /// `UIAlertViewStylePlainTextInput` (iOS 5): a text field under the
    /// message, from `-textFieldAtIndex:0`. Retained.
    field: id,
}
impl Default for Alert {
    fn default() -> Self {
        Alert {
            title: nil,
            message: nil,
            delegate: nil,
            buttons: Vec::new(),
            cancel_index: -1,
            panel: nil,
            visible: false,
            field: nil,
        }
    }
}

static ALERTS: Mutex<Option<HashMap<u32, Alert>>> = Mutex::new(None);

fn with<R>(this: id, f: impl FnOnce(&mut Alert) -> R) -> R {
    let mut map = ALERTS.lock().unwrap();
    let map = map.get_or_insert_with(HashMap::new);
    f(map.entry(this.to_bits()).or_default())
}

fn add_button(env: &mut Environment, this: id, title: id) -> NSInteger {
    if title == nil {
        return -1;
    }
    let title: id = msg![env; title copy];
    with(this, |a| {
        a.buttons.push(title);
        (a.buttons.len() - 1) as NSInteger
    })
}

/// Look of the box: a dark translucent panel (blur isn't available, so the
/// frost is faked with translucency), rounded corners, a faint light edge
/// and rounded pill buttons with one accent colour.
const DIM_ALPHA: CGFloat = 0.40;
const PANEL: [CGFloat; 4] = [0.055, 0.06, 0.075, 0.90];
const EDGE: [CGFloat; 4] = [1.0, 1.0, 1.0, 0.14];
const SEPARATOR: [CGFloat; 4] = [1.0, 1.0, 1.0, 0.08];
const TITLE: [CGFloat; 4] = [1.0, 1.0, 1.0, 1.0];
const MESSAGE: [CGFloat; 4] = [0.70, 0.73, 0.79, 1.0];
const ACCENT: [CGFloat; 4] = [0.31, 0.49, 0.95, 1.0];
const ACCENT_TEXT: [CGFloat; 4] = [1.0, 1.0, 1.0, 1.0];
const SECONDARY: [CGFloat; 4] = [1.0, 1.0, 1.0, 0.10];
const SECONDARY_TEXT: [CGFloat; 4] = [0.88, 0.90, 0.94, 1.0];
const PRESSED_TEXT: [CGFloat; 4] = [1.0, 1.0, 1.0, 0.55];
const FIELD: [CGFloat; 4] = [0.0, 0.0, 0.0, 0.35];
const FIELD_TEXT: [CGFloat; 4] = [0.95, 0.96, 0.98, 1.0];
const RADIUS: CGFloat = 14.0;

fn color(env: &mut Environment, [r, g, b, a]: [CGFloat; 4]) -> id {
    msg_class![env; UIColor colorWithRed:r green:g blue:b alpha:a]
}

fn ui_font(env: &mut Environment, size: CGFloat) -> id {
    let name = ns_string::get_static_str(env, UI_FONT_NAME);
    msg_class![env; UIFont fontWithName:name size:size]
}

fn rect(x: CGFloat, y: CGFloat, w: CGFloat, h: CGFloat) -> CGRect {
    CGRect { origin: CGPoint { x, y }, size: CGSize { width: w, height: h } }
}

/// A plain view filled with `fill`, with rounded corners when `radius` > 0.
fn make_box(env: &mut Environment, frame: CGRect, fill: [CGFloat; 4], radius: CGFloat) -> id {
    let view: id = msg_class![env; UIView new];
    () = msg![env; view setFrame:frame];
    let fill = color(env, fill);
    () = msg![env; view setBackgroundColor:fill];
    if radius > 0.0 {
        let layer: id = msg![env; view layer];
        () = msg![env; layer setCornerRadius:radius];
    }
    view
}

fn make_label(env: &mut Environment, text: id, size: CGFloat, text_color: [CGFloat; 4]) -> id {
    let label: id = msg_class![env; UILabel new];
    let clear: id = msg_class![env; UIColor clearColor];
    let text_color = color(env, text_color);
    () = msg![env; label setBackgroundColor:clear];
    () = msg![env; label setTextColor:text_color];
    () = msg![env; label setTextAlignment:UITextAlignmentCenter];
    () = msg![env; label setNumberOfLines:(0 as NSInteger)];
    let font = ui_font(env, size);
    () = msg![env; label setFont:font];
    () = msg![env; label setText:text];
    label
}

fn responds(env: &mut Environment, obj: id, name: &str) -> bool {
    if obj == nil {
        return false;
    }
    let sel: SEL = env.objc.register_host_selector(name.into(), &mut env.mem);
    msg![env; obj respondsToSelector:sel]
}

fn dismiss(env: &mut Environment, this: id, index: NSInteger) {
    let (delegate, panel, visible) = with(this, |a| (a.delegate, a.panel, a.visible));
    if !visible {
        return;
    }
    let field = with(this, |a| a.field);
    if field != nil {
        let _: bool = msg![env; field resignFirstResponder];
    }
    if responds(env, delegate, "alertView:willDismissWithButtonIndex:") {
        () = msg![env; delegate alertView:this willDismissWithButtonIndex:index];
    }
    () = msg![env; panel removeFromSuperview];
    release(env, panel);
    with(this, |a| {
        a.panel = nil;
        a.visible = false;
    });
    if responds(env, delegate, "alertView:didDismissWithButtonIndex:") {
        () = msg![env; delegate alertView:this didDismissWithButtonIndex:index];
    }
    // Balance the retain in -show.
    release(env, this);
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation UIAlertView: UIView

- (id)initWithTitle:(id)title
            message:(id)message
           delegate:(id)delegate
  cancelButtonTitle:(id)cancel_title
  otherButtonTitles:(id)first_other, ...args {
    let this: id = msg_super![env; this init];
    let t = if title == nil { String::new() } else { ns_string::to_rust_string(env, title).to_string() };
    let m = if message == nil { String::new() } else { ns_string::to_rust_string(env, message).to_string() };
    log!("UIAlertView: title: {:?}, message: {:?}", t, m);
    retain(env, title);
    retain(env, message);
    with(this, |a| {
        *a = Alert { title, message, delegate, ..Default::default() };
    });
    if cancel_title != nil {
        let i = add_button(env, this, cancel_title);
        with(this, |a| a.cancel_index = i);
    }
    if first_other != nil {
        add_button(env, this, first_other);
        let mut va = args.start();
        loop {
            let next: id = va.next(env);
            if next == nil {
                break;
            }
            add_button(env, this, next);
        }
    }
    this
}

- (())dealloc {
    let alert = ALERTS.lock().unwrap().as_mut().and_then(|m| m.remove(&this.to_bits()));
    if let Some(a) = alert {
        release(env, a.title);
        release(env, a.message);
        release(env, a.field);
        for b in a.buttons {
            release(env, b);
        }
    }
    msg_super![env; this dealloc]
}

- (id)delegate {
    with(this, |a| a.delegate)
}
- (())setDelegate:(id)d {
    with(this, |a| a.delegate = d)
}
- (id)title {
    with(this, |a| a.title)
}
- (())setTitle:(id)t {
    retain(env, t);
    let old = with(this, |a| std::mem::replace(&mut a.title, t));
    release(env, old);
}
- (id)message {
    with(this, |a| a.message)
}
- (())setMessage:(id)m {
    retain(env, m);
    let old = with(this, |a| std::mem::replace(&mut a.message, m));
    release(env, old);
}
- (NSInteger)addButtonWithTitle:(id)title {
    add_button(env, this, title)
}
- (NSInteger)numberOfButtons {
    with(this, |a| a.buttons.len() as NSInteger)
}
- (NSInteger)cancelButtonIndex {
    with(this, |a| a.cancel_index)
}
- (())setCancelButtonIndex:(NSInteger)i {
    with(this, |a| a.cancel_index = i)
}
- (NSInteger)firstOtherButtonIndex {
    with(this, |a| {
        (0..a.buttons.len() as NSInteger).find(|&i| i != a.cancel_index).unwrap_or(-1)
    })
}
- (id)buttonTitleAtIndex:(NSInteger)i {
    with(this, |a| a.buttons.get(i as usize).copied().unwrap_or(nil))
}
- (bool)isVisible {
    with(this, |a| a.visible)
}
- (())setAlertViewStyle:(NSInteger)style {
    // 2 = UIAlertViewStylePlainTextInput; the other styles aren't needed.
    if style == 2 && with(this, |a| a.field) == nil {
        let field: id = msg_class![env; UITextField alloc];
        let frame = CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width: 10.0, height: 10.0 } };
        let field: id = msg![env; field initWithFrame:frame];
        with(this, |a| a.field = field);
    }
}
- (id)textFieldAtIndex:(NSInteger)i {
    if i == 0 { with(this, |a| a.field) } else { nil }
}

- (())show {
    if with(this, |a| a.visible) {
        return;
    }
    // Put the box over whatever the app shows: the topmost view of the key
    // window (which is already rotated to the app's orientation).
    let app: id = msg_class![env; UIApplication sharedApplication];
    let window: id = msg![env; app keyWindow];
    if window == nil {
        log!("UIAlertView: no key window, can't show");
        return;
    }
    let subviews: id = msg![env; window subviews];
    let count: NSUInteger = msg![env; subviews count];
    let host: id = if count > 0 { msg![env; subviews lastObject] } else { window };
    let bounds: CGRect = msg![env; host bounds];

    // Soft dim over the whole screen, which also swallows touches.
    let panel = make_box(env, bounds, [0.0, 0.0, 0.0, DIM_ALPHA], 0.0);
    () = msg![env; panel setUserInteractionEnabled:true];

    let (title, message, buttons, cancel_index, field) =
        with(this, |a| (a.title, a.message, a.buttons.clone(), a.cancel_index, a.field));
    let n = buttons.len();
    let box_w: CGFloat = (340.0 as CGFloat).min(bounds.size.width - 32.0);
    let pad: CGFloat = 22.0;
    let inner_w = box_w - pad * 2.0;
    let mut y = pad;

    // The box is the faint light edge; the dark panel sits 1 pt inside it.
    let bx = make_box(env, rect(0.0, 0.0, box_w, 10.0), EDGE, RADIUS);
    let body = make_box(env, rect(1.0, 1.0, box_w - 2.0, 8.0), PANEL, RADIUS - 1.0);
    () = msg![env; bx addSubview:body];
    release(env, body);

    let texts = [(title, 19.0 as CGFloat, TITLE, 6.0 as CGFloat), (message, 15.0, MESSAGE, 0.0)];
    for (text, size, text_color, gap) in texts {
        if text == nil {
            continue;
        }
        let label = make_label(env, text, size, text_color);
        let font: id = msg![env; label font];
        let fit: CGSize = msg![env; text sizeWithFont:font
                                     constrainedToSize:(CGSize { width: inner_w, height: 400.0 })];
        let h = fit.height.clamp(size * 1.3, 400.0) + 2.0;
        () = msg![env; label setFrame:(rect(pad, y, inner_w, h))];
        () = msg![env; bx addSubview:label];
        release(env, label);
        if text == title {
            // Inter has one weight here: a copy half a point over makes the
            // title bold.
            let shadow = make_label(env, text, size, text_color);
            () = msg![env; shadow setFrame:(rect(pad + 0.5, y, inner_w, h))];
            () = msg![env; bx addSubview:shadow];
            release(env, shadow);
        }
        y += h + gap;
    }
    y += 16.0;
    if field != nil {
        // A rounded dark well with the text field inside it.
        let h: CGFloat = 38.0;
        let well = make_box(env, rect(pad, y, inner_w, h), FIELD, 10.0);
        () = msg![env; field setFrame:(rect(12.0, 0.0, inner_w - 24.0, h))];
        () = msg![env; field setOpaque:false];
        let clear: id = msg_class![env; UIColor clearColor];
        () = msg![env; field setBackgroundColor:clear];
        let subviews: id = msg![env; field subviews];
        let count: NSUInteger = msg![env; subviews count];
        for i in 0..count {
            let sub: id = msg![env; subviews objectAtIndex:i];
            () = msg![env; sub setBackgroundColor:clear];
        }
        let text_color = color(env, FIELD_TEXT);
        () = msg![env; field setTextColor:text_color];
        let font = ui_font(env, 17.0);
        () = msg![env; field setFont:font];
        () = msg![env; well addSubview:field];
        () = msg![env; bx addSubview:well];
        release(env, well);
        y += h + 18.0;
    }
    let separator = make_box(env, rect(1.0, y - 1.0, box_w - 2.0, 1.0), SEPARATOR, 0.0);
    () = msg![env; bx addSubview:separator];
    release(env, separator);
    y += 14.0;

    // Buttons: rounded pills, two side by side, otherwise stacked with
    // cancel last. The first non-cancel button is the main action and gets
    // the accent colour (a lone button too); the rest are quiet grey.
    let btn_h: CGFloat = 40.0;
    let gap: CGFloat = 10.0;
    let mut order: Vec<usize> = (0..n).collect();
    if n > 2 && cancel_index >= 0 {
        order.retain(|&i| i as NSInteger != cancel_index);
        order.push(cancel_index as usize);
    }
    let main = (0..n).find(|&i| i as NSInteger != cancel_index).unwrap_or(0);
    let action = env.objc.register_host_selector("_touchHLE_alertButton:".into(), &mut env.mem);
    let font = ui_font(env, 16.0);
    for (slot, &i) in order.iter().enumerate() {
        let frame = if n == 2 {
            let w = (inner_w - gap) / 2.0;
            rect(pad + slot as CGFloat * (w + gap), y, w, btn_h)
        } else {
            let r = rect(pad, y, inner_w, btn_h);
            y += btn_h + gap;
            r
        };
        let (fill, text) = if i == main { (ACCENT, ACCENT_TEXT) } else { (SECONDARY, SECONDARY_TEXT) };
        let button: id = msg_class![env; UIButton buttonWithType:(0 as NSInteger)];
        () = msg![env; button setFrame:frame];
        let fill = color(env, fill);
        () = msg![env; button setBackgroundColor:fill];
        let layer: id = msg![env; button layer];
        () = msg![env; layer setCornerRadius:(btn_h / 2.0)];
        () = msg![env; button setFont:font];
        let title = buttons[i];
        () = msg![env; button setTitle:title forState:(0 as NSUInteger)];
        let text = color(env, text);
        () = msg![env; button setTitleColor:text forState:(0 as NSUInteger)];
        let pressed = color(env, PRESSED_TEXT);
        () = msg![env; button setTitleColor:pressed forState:(1 as NSUInteger)];
        () = msg![env; button setTag:(i as NSInteger)];
        () = msg![env; button addTarget:this action:action forControlEvents:UIControlEventTouchUpInside];
        () = msg![env; bx addSubview:button];
    }
    if n == 2 {
        y += btn_h + gap;
    }
    let box_h = y - gap + pad;
    let box_frame = rect(
        bounds.origin.x + (bounds.size.width - box_w) / 2.0,
        bounds.origin.y + ((bounds.size.height - box_h) / 2.0).max(0.0),
        box_w,
        box_h,
    );
    () = msg![env; bx setFrame:box_frame];
    () = msg![env; body setFrame:(rect(1.0, 1.0, box_w - 2.0, box_h - 2.0))];
    () = msg![env; panel addSubview:bx];
    release(env, bx);
    () = msg![env; host addSubview:panel];

    retain(env, this); // kept alive while shown, as in UIKit
    with(this, |a| {
        a.panel = panel;
        a.visible = true;
    });
    if field != nil {
        let _: bool = msg![env; field becomeFirstResponder];
    }
}

- (())_touchHLE_alertButton:(id)sender {
    let index: NSInteger = msg![env; sender tag];
    let delegate = with(this, |a| a.delegate);
    retain(env, this);
    if responds(env, delegate, "alertView:clickedButtonAtIndex:") {
        () = msg![env; delegate alertView:this clickedButtonAtIndex:index];
    }
    dismiss(env, this, index);
    release(env, this);
}

- (())dismissWithClickedButtonIndex:(NSInteger)index animated:(bool)_animated {
    dismiss(env, this, index);
}

@end

};
