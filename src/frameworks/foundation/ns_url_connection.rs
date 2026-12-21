/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `NSURLConnection`.
//!
//! Apps never get network access through this class: connections behave like
//! on a device that is offline. Synchronous requests return `nil` with an
//! `NSURLErrorNotConnectedToInternet` error; asynchronous connections are
//! created normally and, once started, report the same error to their
//! delegate via `connection:didFailWithError:` from the run loop. Some apps
//! (e.g. ones using Chillingo's Crystal SDK) assert that a connection object
//! exists, so returning `nil` from the initializers isn't an option.
//!
//! One exception: a few game asset servers that are gone are served from a
//! local copy (see [local_asset]), so their downloads succeed offline.

use super::ns_run_loop::add_perform_request;
use super::{ns_string, NSInteger};
use crate::environment::Environment;
use crate::mem::{MutPtr, MutVoidPtr};
use crate::objc::{
    autorelease, id, msg, msg_class, nil, objc_classes, release, retain, ClassExports, HostObject,
    NSZonePtr, SEL,
};
use std::borrow::Cow;

const NSURLErrorDomain: &str = "NSURLErrorDomain";
const NSLocalizedDescriptionKey: &str = "NSLocalizedDescriptionKey";

/// Our helper type, Foundation just uses ints.
type NSURLErrorCode = NSInteger;
const NSURLErrorNotConnectedToInternet: NSURLErrorCode = -1009;

#[derive(Default)]
struct NSURLConnectionHostObject {
    /// `NSURLRequest*`, retained.
    request: id,
    /// Retained until the connection finishes or is cancelled, like Apple's.
    delegate: id,
    started: bool,
    finished: bool,
    /// The body, when the request is served from local assets.
    local: Option<Vec<u8>>,
}
impl HostObject for NSURLConnectionHostObject {}

#[derive(Default)]
struct NSURLResponseHostObject {
    /// `NSURL*`, retained.
    url: id,
    length: i64,
}
impl HostObject for NSURLResponseHostObject {}

/// Hosts whose files are kept locally, mapped to their folder in the assets
/// directory. Spice Bandits' items and levels servers became these S3
/// buckets, which use the same paths.
const LOCAL_HOSTS: &[(&str, &str)] = &[
    ("items.tower.on-5.com", "tditems"),
    ("levels.tower.on-5.com", "tdlevels"),
];

/// The folder with the local server assets.
fn assets_root() -> String {
    std::env::var("TOUCHHLE_SERVER_ASSETS").unwrap_or_else(|_| "touchHLE_server_assets".to_string())
}

/// Whether `SCNetworkReachability` should report `host` as reachable even
/// though the app has no network access: true for [LOCAL_HOSTS] and for the
/// host Spice Bandits checks before it downloads a level
/// (`engine.tower.on-5.com`), as long as the local assets exist. Requests to
/// other hosts still fail, like on a device whose servers are gone.
pub fn host_reachable_offline(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let known = host == "engine.tower.on-5.com" || LOCAL_HOSTS.iter().any(|(h, _)| *h == host);
    known && std::path::Path::new(&assets_root()).is_dir()
}

/// The local copy of a file from one of [LOCAL_HOSTS] (or its S3 bucket),
/// read from `touchHLE_server_assets/` (or `TOUCHHLE_SERVER_ASSETS`).
fn local_asset(url: &str) -> Option<Vec<u8>> {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))?;
    let rest = rest.split(['?', '#']).next()?;
    let (host, path) = rest.split_once('/')?;
    let host = host.to_ascii_lowercase();
    let rel = if let Some(&(_, dir)) = LOCAL_HOSTS.iter().find(|(h, _)| *h == host) {
        format!("{dir}/{path}")
    } else if host == "s3.amazonaws.com"
        && LOCAL_HOSTS.iter().any(|(_, d)| path.starts_with(&format!("{d}/")))
    {
        path.to_string()
    } else {
        return None;
    };
    if rel.split('/').any(|c| c.is_empty() || c == "." || c == "..") {
        return None;
    }
    let root = assets_root();
    let bytes = std::fs::read(std::path::Path::new(&root).join(&rel)).ok()?;
    log!("Serving {} from the local server assets ({} bytes)", url, bytes.len());
    Some(bytes)
}

/// Autoreleased `NSData` with a copy of `bytes`.
fn data_from(env: &mut Environment, bytes: &[u8]) -> id {
    let len = bytes.len() as u32;
    let ptr: MutVoidPtr = env.mem.alloc(len.max(1));
    env.mem
        .bytes_at_mut(ptr.cast(), len)
        .copy_from_slice(bytes);
    let data: id = msg_class![env; NSData alloc];
    let data: id = msg![env; data initWithBytesNoCopy:ptr length:len];
    autorelease(env, data)
}

/// Autoreleased `NSHTTPURLResponse` (status 200) for a local file.
fn local_response(env: &mut Environment, request: id, length: usize) -> id {
    let response: id = msg_class![env; NSHTTPURLResponse alloc];
    let url: id = msg![env; request URL];
    retain(env, url);
    let host = env.objc.borrow_mut::<NSURLResponseHostObject>(response);
    host.url = url;
    host.length = length as i64;
    autorelease(env, response)
}

/// Autoreleased `NSError` for "The Internet connection appears to be offline."
fn offline_error(env: &mut Environment) -> id {
    let domain = ns_string::get_static_str(env, NSURLErrorDomain);
    let key = ns_string::get_static_str(env, NSLocalizedDescriptionKey);
    let description =
        ns_string::get_static_str(env, "The Internet connection appears to be offline.");
    let user_info: id = msg_class![env; NSDictionary dictionaryWithObject:description forKey:key];
    let error: id = msg_class![env; NSError alloc];
    let error: id = msg![env; error initWithDomain:domain
                                              code:NSURLErrorNotConnectedToInternet
                                          userInfo:user_info];
    autorelease(env, error)
}

/// Mark the connection as done and drop its references to the delegate and
/// request. Returns the delegate (still retained; the caller must release it).
fn finish(env: &mut Environment, connection: id) -> Option<id> {
    let host = env.objc.borrow_mut::<NSURLConnectionHostObject>(connection);
    if host.finished {
        return None;
    }
    host.finished = true;
    Some(std::mem::replace(&mut host.delegate, nil))
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSURLConnection: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<NSURLConnectionHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

+ (id)sendSynchronousRequest:(id)request // NSURLRequest *
           returningResponse:(MutPtr<id>)response // NSURLResponse **
                       error:(MutPtr<id>)out_error { // NSError **
    let url = url_string_from_request(env, request).into_owned();
    if let Some(bytes) = local_asset(&url) {
        if !response.is_null() {
            let r = local_response(env, request, bytes.len());
            env.mem.write(response, r);
        }
        if !out_error.is_null() {
            env.mem.write(out_error, nil);
        }
        return data_from(env, &bytes);
    }
    log!(
        "[NSURLConnection sendSynchronousRequest:{:?} ('{}')]: no network access, failing",
        request,
        url_string_from_request(env, request),
    );
    if !response.is_null() {
        env.mem.write(response, nil);
    }
    if !out_error.is_null() {
        let error = offline_error(env);
        env.mem.write(out_error, error);
    }
    nil
}

+ (bool)canHandleRequest:(id)request { // NSURLRequest *
    request != nil
}

+ (id)connectionWithRequest:(id)request // NSURLRequest *
                   delegate:(id)delegate {
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initWithRequest:request delegate:delegate];
    autorelease(env, new)
}

- (id)initWithRequest:(id)request // NSURLRequest *
             delegate:(id)delegate {
    msg![env; this initWithRequest:request delegate:delegate startImmediately:true]
}

- (id)initWithRequest:(id)request // NSURLRequest *
             delegate:(id)delegate
     startImmediately:(bool)start_immediately {
    log!(
        "[(NSURLConnection *){:?} initWithRequest:{:?} ('{}') delegate:{:?} startImmediately:{}]: no network access, will fail",
        this,
        request,
        url_string_from_request(env, request),
        delegate,
        start_immediately,
    );
    if request == nil {
        release(env, this);
        return nil;
    }
    // TODO: Apple's implementation keeps a copy of the request.
    retain(env, request);
    retain(env, delegate);
    let host = env.objc.borrow_mut::<NSURLConnectionHostObject>(this);
    host.request = request;
    host.delegate = delegate;
    if start_immediately {
        () = msg![env; this start];
    }
    this
}

- (id)originalRequest {
    env.objc.borrow::<NSURLConnectionHostObject>(this).request
}
- (id)currentRequest {
    env.objc.borrow::<NSURLConnectionHostObject>(this).request
}

- (())scheduleInRunLoop:(id)_run_loop forMode:(id)_mode {
    // The failure is always delivered on the current run loop.
}
- (())unscheduleFromRunLoop:(id)_run_loop forMode:(id)_mode {
}

- (())start {
    let host = env.objc.borrow_mut::<NSURLConnectionHostObject>(this);
    if host.started || host.finished {
        return;
    }
    host.started = true;
    let request = host.request;
    let url = url_string_from_request(env, request).into_owned();
    let local = local_asset(&url);
    let name = if local.is_some() {
        "_touchHLE_deliverLocal:"
    } else {
        "_touchHLE_deliverOfflineFailure:"
    };
    env.objc.borrow_mut::<NSURLConnectionHostObject>(this).local = local;
    // Deliver asynchronously, like a real connection.
    let run_loop: id = msg_class![env; NSRunLoop currentRunLoop];
    let sel: SEL = env.objc.lookup_selector(name).unwrap();
    add_perform_request(env, run_loop, this, sel, nil, Some(0.0), false);
}

- (())cancel {
    if let Some(delegate) = finish(env, this) {
        release(env, delegate);
    }
}

- (())_touchHLE_deliverOfflineFailure:(id)_unused {
    let Some(delegate) = finish(env, this) else {
        return; // cancelled
    };
    if delegate != nil {
        let sel: SEL = env
            .objc
            .register_host_selector("connection:didFailWithError:".into(), &mut env.mem);
        if msg![env; delegate respondsToSelector:sel] {
            let error = offline_error(env);
            () = msg![env; delegate connection:this didFailWithError:error];
        }
    }
    release(env, delegate);
}

- (())_touchHLE_deliverLocal:(id)_unused {
    let request = env.objc.borrow::<NSURLConnectionHostObject>(this).request;
    let bytes = env.objc.borrow_mut::<NSURLConnectionHostObject>(this).local.take().unwrap_or_default();
    let Some(delegate) = finish(env, this) else {
        return; // cancelled
    };
    if delegate != nil {
        let response = local_response(env, request, bytes.len());
        let sel: SEL = env
            .objc
            .register_host_selector("connection:didReceiveResponse:".into(), &mut env.mem);
        if msg![env; delegate respondsToSelector:sel] {
            () = msg![env; delegate connection:this didReceiveResponse:response];
        }
        let sel: SEL = env
            .objc
            .register_host_selector("connection:didReceiveData:".into(), &mut env.mem);
        if msg![env; delegate respondsToSelector:sel] {
            let data = data_from(env, &bytes);
            () = msg![env; delegate connection:this didReceiveData:data];
        }
        let sel: SEL = env
            .objc
            .register_host_selector("connectionDidFinishLoading:".into(), &mut env.mem);
        if msg![env; delegate respondsToSelector:sel] {
            () = msg![env; delegate connectionDidFinishLoading:this];
        }
    }
    release(env, delegate);
}

- (())dealloc {
    let &NSURLConnectionHostObject { request, delegate, .. } = env.objc.borrow(this);
    release(env, request);
    release(env, delegate);
    env.objc.dealloc_object(this, &mut env.mem)
}

@end

@implementation NSURLResponse: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<NSURLResponseHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

- (id)URL {
    env.objc.borrow::<NSURLResponseHostObject>(this).url
}

- (i64)expectedContentLength {
    env.objc.borrow::<NSURLResponseHostObject>(this).length
}

- (id)MIMEType {
    nil
}

- (id)textEncodingName {
    nil
}

- (id)suggestedFilename {
    let url: id = msg![env; this URL];
    if url == nil {
        return nil;
    }
    msg![env; url lastPathComponent]
}

- (())dealloc {
    let url = env.objc.borrow::<NSURLResponseHostObject>(this).url;
    release(env, url);
    env.objc.dealloc_object(this, &mut env.mem)
}

@end

@implementation NSHTTPURLResponse: NSURLResponse

- (NSInteger)statusCode {
    200
}

- (id)allHeaderFields {
    msg_class![env; NSDictionary dictionary]
}

@end

};

fn url_string_from_request(env: &mut Environment, request: id) -> Cow<'static, str> {
    if request == nil {
        return Cow::from("(null)");
    }
    let url: id = msg![env; request URL];
    if url == nil {
        return Cow::from("(null)");
    }
    let ns_string = msg![env; url absoluteString];
    ns_string::to_rust_string(env, ns_string)
}
