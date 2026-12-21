/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Small Core Foundation, Core Graphics and Foundation functions that apps
//! import. Each is built on the bridged Foundation class it wraps.

use super::cf_allocator::CFAllocatorRef;
use super::cf_array::{CFArrayRef, CFMutableArrayRef};
use super::cf_bundle::CFBundleRef;
use super::cf_dictionary::CFDictionaryRef;
use super::cf_string::CFStringRef;
use super::CFTypeRef;
use crate::dyld::{export_c_func, FunctionExports};
use crate::frameworks::core_graphics::cg_geometry::CGRectNull;
use crate::frameworks::core_graphics::{CGPoint, CGRect, CGSize};
use crate::frameworks::foundation::{NSRange, NSUInteger};
use crate::mem::{ConstVoidPtr, MutPtr};
use crate::objc::{id, msg, nil, retain};
use crate::Environment;

const NS_UTF8_STRING_ENCODING: NSUInteger = 4;

fn CFStringHasPrefix(env: &mut Environment, string: CFStringRef, prefix: CFStringRef) -> bool {
    msg![env; string hasPrefix:prefix]
}

fn CFArrayRemoveAllValues(env: &mut Environment, array: CFMutableArrayRef) {
    () = msg![env; array removeAllObjects];
}

fn CFBundleGetIdentifier(env: &mut Environment, bundle: CFBundleRef) -> CFStringRef {
    msg![env; bundle bundleIdentifier]
}

fn CFDictionaryGetValueIfPresent(
    env: &mut Environment,
    dict: CFDictionaryRef,
    key: ConstVoidPtr,
    value: MutPtr<ConstVoidPtr>,
) -> bool {
    let key: id = key.cast().cast_mut();
    let res: id = msg![env; dict objectForKey:key];
    if res == nil {
        return false;
    }
    if !value.is_null() {
        env.mem.write(value, res.cast().cast_const());
    }
    true
}

/// Without garbage collection this returns its argument unchanged.
fn CFMakeCollectable(_env: &mut Environment, cf: CFTypeRef) -> CFTypeRef {
    cf
}

fn CFStringCreateArrayBySeparatingStrings(
    env: &mut Environment,
    _allocator: CFAllocatorRef,
    string: CFStringRef,
    separator: CFStringRef,
) -> CFArrayRef {
    let parts: id = msg![env; string componentsSeparatedByString:separator];
    retain(env, parts)
}

/// Escapes as `-[NSString stringByAddingPercentEscapesUsingEncoding:]` does,
/// then also escapes the characters the caller lists. `charactersToLeaveUnescaped`
/// is ignored.
fn CFURLCreateStringByAddingPercentEscapes(
    env: &mut Environment,
    _allocator: CFAllocatorRef,
    string: CFStringRef,
    _leave_unescaped: CFStringRef,
    legal_to_escape: CFStringRef,
    _encoding: u32,
) -> CFStringRef {
    if string == nil {
        return nil;
    }
    let escaped: id =
        msg![env; string stringByAddingPercentEscapesUsingEncoding:NS_UTF8_STRING_ENCODING];
    let mut text = crate::frameworks::foundation::ns_string::to_rust_string(env, escaped).to_string();
    if legal_to_escape != nil {
        let extra =
            crate::frameworks::foundation::ns_string::to_rust_string(env, legal_to_escape).to_string();
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            if extra.contains(c) {
                let mut buf = [0u8; 4];
                for b in c.encode_utf8(&mut buf).bytes() {
                    out.push_str(&format!("%{:02X}", b));
                }
            } else {
                out.push(c);
            }
        }
        text = out;
    }
    crate::frameworks::foundation::ns_string::from_rust_string(env, text)
}

fn CFURLCreateStringByReplacingPercentEscapesUsingEncoding(
    env: &mut Environment,
    _allocator: CFAllocatorRef,
    string: CFStringRef,
    _leave_escaped: CFStringRef,
    _encoding: u32,
) -> CFStringRef {
    if string == nil {
        return nil;
    }
    let text = crate::frameworks::foundation::ns_string::to_rust_string(env, string).to_string();
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    match String::from_utf8(out) {
        Ok(s) => crate::frameworks::foundation::ns_string::from_rust_string(env, s),
        Err(_) => nil, // real CF returns NULL for invalid escapes
    }
}

fn CGRectUnion(_env: &mut Environment, a: CGRect, b: CGRect) -> CGRect {
    if a == CGRectNull {
        return b;
    }
    if b == CGRectNull {
        return a;
    }
    let norm = |r: CGRect| {
        let (x0, x1) = if r.size.width < 0.0 {
            (r.origin.x + r.size.width, r.origin.x)
        } else {
            (r.origin.x, r.origin.x + r.size.width)
        };
        let (y0, y1) = if r.size.height < 0.0 {
            (r.origin.y + r.size.height, r.origin.y)
        } else {
            (r.origin.y, r.origin.y + r.size.height)
        };
        (x0, y0, x1, y1)
    };
    let (ax0, ay0, ax1, ay1) = norm(a);
    let (bx0, by0, bx1, by1) = norm(b);
    let (x0, y0) = (ax0.min(bx0), ay0.min(by0));
    let (x1, y1) = (ax1.max(bx1), ay1.max(by1));
    CGRect {
        origin: CGPoint { x: x0, y: y0 },
        size: CGSize {
            width: x1 - x0,
            height: y1 - y0,
        },
    }
}

fn NSIntersectionRange(_env: &mut Environment, a: NSRange, b: NSRange) -> NSRange {
    let start = a.location.max(b.location);
    let end = (a.location + a.length).min(b.location + b.length);
    if end <= start {
        NSRange {
            location: 0,
            length: 0,
        }
    } else {
        NSRange {
            location: start,
            length: end - start,
        }
    }
}

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(CFStringHasPrefix(_, _)),
    export_c_func!(CFArrayRemoveAllValues(_)),
    export_c_func!(CFBundleGetIdentifier(_)),
    export_c_func!(CFDictionaryGetValueIfPresent(_, _, _)),
    export_c_func!(CFMakeCollectable(_)),
    export_c_func!(CFStringCreateArrayBySeparatingStrings(_, _, _)),
    export_c_func!(CFURLCreateStringByAddingPercentEscapes(_, _, _, _, _)),
    export_c_func!(CFURLCreateStringByReplacingPercentEscapesUsingEncoding(_, _, _, _)),
    export_c_func!(CGRectUnion(_, _)),
    export_c_func!(NSIntersectionRange(_, _)),
];

/// String constants from frameworks touchHLE doesn't otherwise implement (iAd,
/// Game Center, AddressBook, CFNetwork, Security, ...). Their values only need
/// to be distinct keys; Security uses Apple's real values.
pub const CONSTANTS: crate::dyld::ConstantExports = &[
    ("_ADBannerContentSizeIdentifier320x50", crate::dyld::HostConstant::NSString("ADBannerContentSizeIdentifier320x50")),
    ("_ADBannerContentSizeIdentifier480x32", crate::dyld::HostConstant::NSString("ADBannerContentSizeIdentifier480x32")),
    ("_ADBannerContentSizeIdentifierLandscape", crate::dyld::HostConstant::NSString("ADBannerContentSizeIdentifierLandscape")),
    ("_ADBannerContentSizeIdentifierPortrait", crate::dyld::HostConstant::NSString("ADBannerContentSizeIdentifierPortrait")),
    ("_GKPlayerDidChangeNotificationName", crate::dyld::HostConstant::NSString("GKPlayerDidChangeNotificationName")),
    ("_kABPersonEmailProperty", crate::dyld::HostConstant::NSString("kABPersonEmailProperty")),
    ("_kABPersonFirstNameProperty", crate::dyld::HostConstant::NSString("kABPersonFirstNameProperty")),
    ("_kABPersonLastNameProperty", crate::dyld::HostConstant::NSString("kABPersonLastNameProperty")),
    ("_kABPersonPhoneProperty", crate::dyld::HostConstant::NSString("kABPersonPhoneProperty")),
    ("_kCFErrorDomainCFNetwork", crate::dyld::HostConstant::NSString("kCFErrorDomainCFNetwork")),
    ("_kCFErrorDomainOSStatus", crate::dyld::HostConstant::NSString("kCFErrorDomainOSStatus")),
    ("_kCFHTTPAuthenticationAccountDomain", crate::dyld::HostConstant::NSString("kCFHTTPAuthenticationAccountDomain")),
    ("_kCFHTTPAuthenticationPassword", crate::dyld::HostConstant::NSString("kCFHTTPAuthenticationPassword")),
    ("_kCFHTTPAuthenticationSchemeBasic", crate::dyld::HostConstant::NSString("kCFHTTPAuthenticationSchemeBasic")),
    ("_kCFHTTPAuthenticationSchemeNTLM", crate::dyld::HostConstant::NSString("kCFHTTPAuthenticationSchemeNTLM")),
    ("_kCFHTTPAuthenticationUsername", crate::dyld::HostConstant::NSString("kCFHTTPAuthenticationUsername")),
    ("_kCFProxyAutoConfigurationURLKey", crate::dyld::HostConstant::NSString("kCFProxyAutoConfigurationURLKey")),
    ("_kCFProxyHostNameKey", crate::dyld::HostConstant::NSString("kCFProxyHostNameKey")),
    ("_kCFProxyPortNumberKey", crate::dyld::HostConstant::NSString("kCFProxyPortNumberKey")),
    ("_kCFProxyTypeHTTP", crate::dyld::HostConstant::NSString("kCFProxyTypeHTTP")),
    ("_kCFProxyTypeKey", crate::dyld::HostConstant::NSString("kCFProxyTypeKey")),
    ("_kCFProxyTypeSOCKS", crate::dyld::HostConstant::NSString("kCFProxyTypeSOCKS")),
    ("_kCFStreamErrorDomainHTTP", crate::dyld::HostConstant::NSString("kCFStreamErrorDomainHTTP")),
    ("_kCFStreamErrorDomainMach", crate::dyld::HostConstant::NSString("kCFStreamErrorDomainMach")),
    ("_kCFStreamErrorDomainNetDB", crate::dyld::HostConstant::NSString("kCFStreamErrorDomainNetDB")),
    ("_kCFStreamErrorDomainNetServices", crate::dyld::HostConstant::NSString("kCFStreamErrorDomainNetServices")),
    ("_kCFStreamErrorDomainSOCKS", crate::dyld::HostConstant::NSString("kCFStreamErrorDomainSOCKS")),
    ("_kCFStreamErrorDomainSSL", crate::dyld::HostConstant::NSString("kCFStreamErrorDomainSSL")),
    ("_kCFStreamErrorDomainSystemConfiguration", crate::dyld::HostConstant::NSString("kCFStreamErrorDomainSystemConfiguration")),
    ("_kCFStreamPropertyHTTPAttemptPersistentConnection", crate::dyld::HostConstant::NSString("kCFStreamPropertyHTTPAttemptPersistentConnection")),
    ("_kCFStreamPropertyHTTPProxy", crate::dyld::HostConstant::NSString("kCFStreamPropertyHTTPProxy")),
    ("_kCFStreamPropertyHTTPProxyHost", crate::dyld::HostConstant::NSString("kCFStreamPropertyHTTPProxyHost")),
    ("_kCFStreamPropertyHTTPProxyPort", crate::dyld::HostConstant::NSString("kCFStreamPropertyHTTPProxyPort")),
    ("_kCFStreamPropertyHTTPRequestBytesWrittenCount", crate::dyld::HostConstant::NSString("kCFStreamPropertyHTTPRequestBytesWrittenCount")),
    ("_kCFStreamPropertyHTTPSProxyHost", crate::dyld::HostConstant::NSString("kCFStreamPropertyHTTPSProxyHost")),
    ("_kCFStreamPropertyHTTPSProxyPort", crate::dyld::HostConstant::NSString("kCFStreamPropertyHTTPSProxyPort")),
    ("_kCFStreamPropertyShouldCloseNativeSocket", crate::dyld::HostConstant::NSString("kCFStreamPropertyShouldCloseNativeSocket")),
    ("_kCFStreamPropertySocketNativeHandle", crate::dyld::HostConstant::NSString("kCFStreamPropertySocketNativeHandle")),
    ("_kCFStreamPropertySOCKSProxy", crate::dyld::HostConstant::NSString("kCFStreamPropertySOCKSProxy")),
    ("_kCFStreamPropertySOCKSProxyHost", crate::dyld::HostConstant::NSString("kCFStreamPropertySOCKSProxyHost")),
    ("_kCFStreamPropertySOCKSProxyPort", crate::dyld::HostConstant::NSString("kCFStreamPropertySOCKSProxyPort")),
    ("_kCFStreamSSLCertificates", crate::dyld::HostConstant::NSString("kCFStreamSSLCertificates")),
    ("_kUTTagClassFilenameExtension", crate::dyld::HostConstant::NSString("kUTTagClassFilenameExtension")),
    ("_kUTTagClassMIMEType", crate::dyld::HostConstant::NSString("kUTTagClassMIMEType")),
    ("_MPMoviePlayerLoadStateDidChangeNotification", crate::dyld::HostConstant::NSString("MPMoviePlayerLoadStateDidChangeNotification")),
    ("_MPMoviePlayerWillEnterFullscreenNotification", crate::dyld::HostConstant::NSString("MPMoviePlayerWillEnterFullscreenNotification")),
    ("_NSFileSystemSize", crate::dyld::HostConstant::NSString("NSFileSystemSize")),
    ("_NSURLAuthenticationMethodDefault", crate::dyld::HostConstant::NSString("NSURLAuthenticationMethodDefault")),
    ("_NSURLAuthenticationMethodServerTrust", crate::dyld::HostConstant::NSString("NSURLAuthenticationMethodServerTrust")),
    ("_NSURLProtectionSpaceHTTPProxy", crate::dyld::HostConstant::NSString("NSURLProtectionSpaceHTTPProxy")),
    ("_UIApplicationDidChangeStatusBarFrameNotification", crate::dyld::HostConstant::NSString("UIApplicationDidChangeStatusBarFrameNotification")),
    ("_UIDocumentStateChangedNotification", crate::dyld::HostConstant::NSString("UIDocumentStateChangedNotification")),
    ("_UIImagePickerControllerEditedImage", crate::dyld::HostConstant::NSString("UIImagePickerControllerEditedImage")),
    ("_UIImagePickerControllerOriginalImage", crate::dyld::HostConstant::NSString("UIImagePickerControllerOriginalImage")),
    ("_UIPasteboardChangedNotification", crate::dyld::HostConstant::NSString("UIPasteboardChangedNotification")),
    ("_UIPasteboardChangedTypesAddedKey", crate::dyld::HostConstant::NSString("UIPasteboardChangedTypesAddedKey")),
    ("_kSecAttrAccessGroup", crate::dyld::HostConstant::NSString("agrp")),
    ("_kSecAttrAccount", crate::dyld::HostConstant::NSString("acct")),
    ("_kSecAttrService", crate::dyld::HostConstant::NSString("svce")),
    ("_kSecClass", crate::dyld::HostConstant::NSString("class")),
    ("_kSecClassGenericPassword", crate::dyld::HostConstant::NSString("genp")),
    ("_kSecMatchLimit", crate::dyld::HostConstant::NSString("m_Limit")),
    ("_kSecMatchLimitOne", crate::dyld::HostConstant::NSString("m_LimitOne")),
    ("_kSecReturnData", crate::dyld::HostConstant::NSString("r_Data")),
    ("_kSecValueData", crate::dyld::HostConstant::NSString("v_Data")),
    (
        "_kCLLocationAccuracyThreeKilometers",
        crate::dyld::HostConstant::Custom(|env| env.mem.alloc_and_write(3000.0f64).cast().cast_const()),
    ),
];
