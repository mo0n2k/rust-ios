/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Online and personal-data services that the emulator does not provide.
//!
//! Each function fails the way the real one does when there is no network,
//! no keychain item or no permission, so apps take their offline path instead
//! of crashing: CFNetwork streams and sockets, HTTP messages, proxies,
//! reachability scheduling, the keychain (`SecItem*`) and the address book.

use crate::abi::{CallFromHost, GuestFunction};
use crate::dyld::{export_c_func, FunctionExports};
use crate::frameworks::core_foundation::cf_type::CFTypeRef;
use crate::frameworks::core_foundation::{CFIndex, CFOptionFlags};
use crate::frameworks::foundation::ns_array;
use crate::mem::{ConstVoidPtr, MutPtr, MutVoidPtr};
use crate::objc::{msg_class, nil};
use crate::Environment;

const kCFStreamStatusError: CFIndex = 7;
const errSecItemNotFound: i32 = -25300;
const kABAuthorizationStatusDenied: CFIndex = 2;

// Read and write streams. The creation functions return NULL offline, so
// these mostly see NULL; they report an error state either way.
fn CFReadStreamCreateForStreamedHTTPRequest(_env: &mut Environment, _alloc: CFTypeRef, _request: CFTypeRef, _body: CFTypeRef) -> CFTypeRef {
    log!("CFReadStreamCreateForStreamedHTTPRequest: no network access, returning NULL");
    nil
}
fn CFReadStreamOpen(_env: &mut Environment, _stream: CFTypeRef) -> bool { false }
fn CFReadStreamClose(_env: &mut Environment, _stream: CFTypeRef) {}
fn CFReadStreamGetStatus(_env: &mut Environment, _stream: CFTypeRef) -> CFIndex { kCFStreamStatusError }
fn CFReadStreamCopyError(_env: &mut Environment, _stream: CFTypeRef) -> CFTypeRef { nil }
fn CFReadStreamCopyProperty(_env: &mut Environment, _stream: CFTypeRef, _name: CFTypeRef) -> CFTypeRef { nil }
fn CFReadStreamHasBytesAvailable(_env: &mut Environment, _stream: CFTypeRef) -> bool { false }
fn CFReadStreamRead(_env: &mut Environment, _stream: CFTypeRef, _buffer: MutVoidPtr, _len: CFIndex) -> CFIndex { -1 }
fn CFReadStreamScheduleWithRunLoop(_env: &mut Environment, _stream: CFTypeRef, _run_loop: CFTypeRef, _mode: CFTypeRef) {}
fn CFReadStreamUnscheduleFromRunLoop(_env: &mut Environment, _stream: CFTypeRef, _run_loop: CFTypeRef, _mode: CFTypeRef) {}
fn CFWriteStreamOpen(_env: &mut Environment, _stream: CFTypeRef) -> bool { false }
fn CFWriteStreamClose(_env: &mut Environment, _stream: CFTypeRef) {}
fn CFWriteStreamGetStatus(_env: &mut Environment, _stream: CFTypeRef) -> CFIndex { kCFStreamStatusError }
fn CFWriteStreamCanAcceptBytes(_env: &mut Environment, _stream: CFTypeRef) -> bool { false }
fn CFWriteStreamWrite(_env: &mut Environment, _stream: CFTypeRef, _buffer: ConstVoidPtr, _len: CFIndex) -> CFIndex { -1 }
fn CFWriteStreamSetProperty(_env: &mut Environment, _stream: CFTypeRef, _name: CFTypeRef, _value: CFTypeRef) -> bool { false }
fn CFWriteStreamSetClient(_env: &mut Environment, _stream: CFTypeRef, _events: CFOptionFlags, _callback: GuestFunction, _context: MutVoidPtr) -> bool { false }
fn CFWriteStreamScheduleWithRunLoop(_env: &mut Environment, _stream: CFTypeRef, _run_loop: CFTypeRef, _mode: CFTypeRef) {}
fn CFWriteStreamUnscheduleFromRunLoop(_env: &mut Environment, _stream: CFTypeRef, _run_loop: CFTypeRef, _mode: CFTypeRef) {}

// Sockets: none can be created.
fn CFSocketCreateWithNative(_env: &mut Environment, _alloc: CFTypeRef, _sock: i32, _types: CFOptionFlags, _callback: GuestFunction, _context: ConstVoidPtr) -> CFTypeRef { nil }
fn CFSocketConnectToAddress(_env: &mut Environment, _s: CFTypeRef, _address: CFTypeRef, _timeout: f64) -> CFIndex { -1 }
fn CFSocketSetAddress(_env: &mut Environment, _s: CFTypeRef, _address: CFTypeRef) -> CFIndex { -1 }
fn CFSocketCopyAddress(_env: &mut Environment, _s: CFTypeRef) -> CFTypeRef { nil }
fn CFSocketCopyPeerAddress(_env: &mut Environment, _s: CFTypeRef) -> CFTypeRef { nil }
fn CFSocketCreateRunLoopSource(_env: &mut Environment, _alloc: CFTypeRef, _s: CFTypeRef, _order: CFIndex) -> CFTypeRef { nil }
fn CFSocketEnableCallBacks(_env: &mut Environment, _s: CFTypeRef, _types: CFOptionFlags) {}
fn CFSocketGetNative(_env: &mut Environment, _s: CFTypeRef) -> i32 { -1 }
fn CFSocketInvalidate(_env: &mut Environment, _s: CFTypeRef) {}
fn CFSocketIsValid(_env: &mut Environment, _s: CFTypeRef) -> bool { false }
fn CFSocketSetSocketFlags(_env: &mut Environment, _s: CFTypeRef, _flags: CFOptionFlags) {}

// HTTP messages and authentication: no responses ever arrive.
fn CFHTTPMessageGetResponseStatusCode(_env: &mut Environment, _m: CFTypeRef) -> CFIndex { 0 }
fn CFHTTPMessageCopyResponseStatusLine(_env: &mut Environment, _m: CFTypeRef) -> CFTypeRef { nil }
fn CFHTTPMessageCopyAllHeaderFields(_env: &mut Environment, _m: CFTypeRef) -> CFTypeRef { nil }
fn CFHTTPMessageCopyVersion(_env: &mut Environment, _m: CFTypeRef) -> CFTypeRef { nil }
fn CFHTTPMessageIsHeaderComplete(_env: &mut Environment, _m: CFTypeRef) -> bool { false }
fn CFHTTPMessageApplyCredentialDictionary(_env: &mut Environment, _m: CFTypeRef, _auth: CFTypeRef, _dict: CFTypeRef, _error: MutVoidPtr) -> bool { false }
fn CFHTTPAuthenticationCreateFromResponse(_env: &mut Environment, _alloc: CFTypeRef, _response: CFTypeRef) -> CFTypeRef { nil }
fn CFHTTPAuthenticationIsValid(_env: &mut Environment, _auth: CFTypeRef, _error: MutVoidPtr) -> bool { false }
fn CFHTTPAuthenticationCopyMethod(_env: &mut Environment, _auth: CFTypeRef) -> CFTypeRef { nil }
fn CFHTTPAuthenticationCopyRealm(_env: &mut Environment, _auth: CFTypeRef) -> CFTypeRef { nil }
fn CFHTTPAuthenticationRequiresAccountDomain(_env: &mut Environment, _auth: CFTypeRef) -> bool { false }
fn CFHTTPAuthenticationRequiresUserNameAndPassword(_env: &mut Environment, _auth: CFTypeRef) -> bool { false }

// Proxies: no proxy configured.
fn CFNetworkCopySystemProxySettings(env: &mut Environment) -> CFTypeRef {
    msg_class![env; NSDictionary new]
}
fn CFNetworkCopyProxiesForURL(env: &mut Environment, _url: CFTypeRef, _settings: CFTypeRef) -> CFTypeRef {
    ns_array::from_vec(env, Vec::new())
}
fn CFNetworkCopyProxiesForAutoConfigurationScript(env: &mut Environment, _script: CFTypeRef, _url: CFTypeRef, _error: MutVoidPtr) -> CFTypeRef {
    ns_array::from_vec(env, Vec::new())
}

// Reachability callbacks never fire.
fn SCNetworkReachabilityScheduleWithRunLoop(_env: &mut Environment, _target: CFTypeRef, _run_loop: CFTypeRef, _mode: CFTypeRef) -> bool { false }
fn SCNetworkReachabilityUnscheduleFromRunLoop(_env: &mut Environment, _target: CFTypeRef, _run_loop: CFTypeRef, _mode: CFTypeRef) -> bool { false }

// Keychain: writes are accepted but not kept, reads find nothing.
fn SecItemAdd(env: &mut Environment, _attributes: CFTypeRef, result: MutPtr<CFTypeRef>) -> i32 {
    if !result.is_null() {
        env.mem.write(result, nil);
    }
    0
}
fn SecItemCopyMatching(env: &mut Environment, _query: CFTypeRef, result: MutPtr<CFTypeRef>) -> i32 {
    if !result.is_null() {
        env.mem.write(result, nil);
    }
    errSecItemNotFound
}
fn SecItemUpdate(_env: &mut Environment, _query: CFTypeRef, _attributes: CFTypeRef) -> i32 { errSecItemNotFound }
fn SecItemDelete(_env: &mut Environment, _query: CFTypeRef) -> i32 { errSecItemNotFound }

// Address book: access denied, no contacts.
fn ABAddressBookCreate(_env: &mut Environment) -> CFTypeRef { nil }
fn ABAddressBookCreateWithOptions(env: &mut Environment, _options: CFTypeRef, error: MutPtr<CFTypeRef>) -> CFTypeRef {
    if !error.is_null() {
        env.mem.write(error, nil);
    }
    nil
}
fn ABAddressBookGetAuthorizationStatus(_env: &mut Environment) -> CFIndex { kABAuthorizationStatusDenied }
fn ABAddressBookRequestAccessWithCompletion(env: &mut Environment, _book: CFTypeRef, completion: MutPtr<u32>) {
    if completion.is_null() {
        return;
    }
    // Block layout: the invoke function pointer is the fourth word.
    let invoke: GuestFunction = GuestFunction::from_addr_with_thumb_bit(env.mem.read(completion + 3));
    let () = invoke.call_from_host(env, (completion, false, nil));
}
fn ABAddressBookCopyArrayOfAllPeople(env: &mut Environment, _book: CFTypeRef) -> CFTypeRef {
    ns_array::from_vec(env, Vec::new())
}
fn ABAddressBookGetPersonWithRecordID(_env: &mut Environment, _book: CFTypeRef, _id: i32) -> CFTypeRef { nil }
fn ABRecordCopyValue(_env: &mut Environment, _record: CFTypeRef, _property: i32) -> CFTypeRef { nil }
fn ABRecordGetRecordID(_env: &mut Environment, _record: CFTypeRef) -> i32 { -1 }
fn ABRecordGetRecordType(_env: &mut Environment, _record: CFTypeRef) -> u32 { 0 }
fn ABMultiValueCopyArrayOfAllValues(_env: &mut Environment, _multi: CFTypeRef) -> CFTypeRef { nil }
fn ABMultiValueCopyLabelAtIndex(_env: &mut Environment, _multi: CFTypeRef, _index: CFIndex) -> CFTypeRef { nil }
fn ABPersonHasImageData(_env: &mut Environment, _person: CFTypeRef) -> bool { false }
fn ABPersonCopyImageData(_env: &mut Environment, _person: CFTypeRef) -> CFTypeRef { nil }

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(CFReadStreamCreateForStreamedHTTPRequest(_, _, _)),
    export_c_func!(CFReadStreamOpen(_)),
    export_c_func!(CFReadStreamClose(_)),
    export_c_func!(CFReadStreamGetStatus(_)),
    export_c_func!(CFReadStreamCopyError(_)),
    export_c_func!(CFReadStreamCopyProperty(_, _)),
    export_c_func!(CFReadStreamHasBytesAvailable(_)),
    export_c_func!(CFReadStreamRead(_, _, _)),
    export_c_func!(CFReadStreamScheduleWithRunLoop(_, _, _)),
    export_c_func!(CFReadStreamUnscheduleFromRunLoop(_, _, _)),
    export_c_func!(CFWriteStreamOpen(_)),
    export_c_func!(CFWriteStreamClose(_)),
    export_c_func!(CFWriteStreamGetStatus(_)),
    export_c_func!(CFWriteStreamCanAcceptBytes(_)),
    export_c_func!(CFWriteStreamWrite(_, _, _)),
    export_c_func!(CFWriteStreamSetProperty(_, _, _)),
    export_c_func!(CFWriteStreamSetClient(_, _, _, _)),
    export_c_func!(CFWriteStreamScheduleWithRunLoop(_, _, _)),
    export_c_func!(CFWriteStreamUnscheduleFromRunLoop(_, _, _)),
    export_c_func!(CFSocketCreateWithNative(_, _, _, _, _)),
    export_c_func!(CFSocketConnectToAddress(_, _, _)),
    export_c_func!(CFSocketSetAddress(_, _)),
    export_c_func!(CFSocketCopyAddress(_)),
    export_c_func!(CFSocketCopyPeerAddress(_)),
    export_c_func!(CFSocketCreateRunLoopSource(_, _, _)),
    export_c_func!(CFSocketEnableCallBacks(_, _)),
    export_c_func!(CFSocketGetNative(_)),
    export_c_func!(CFSocketInvalidate(_)),
    export_c_func!(CFSocketIsValid(_)),
    export_c_func!(CFSocketSetSocketFlags(_, _)),
    export_c_func!(CFHTTPMessageGetResponseStatusCode(_)),
    export_c_func!(CFHTTPMessageCopyResponseStatusLine(_)),
    export_c_func!(CFHTTPMessageCopyAllHeaderFields(_)),
    export_c_func!(CFHTTPMessageCopyVersion(_)),
    export_c_func!(CFHTTPMessageIsHeaderComplete(_)),
    export_c_func!(CFHTTPMessageApplyCredentialDictionary(_, _, _, _)),
    export_c_func!(CFHTTPAuthenticationCreateFromResponse(_, _)),
    export_c_func!(CFHTTPAuthenticationIsValid(_, _)),
    export_c_func!(CFHTTPAuthenticationCopyMethod(_)),
    export_c_func!(CFHTTPAuthenticationCopyRealm(_)),
    export_c_func!(CFHTTPAuthenticationRequiresAccountDomain(_)),
    export_c_func!(CFHTTPAuthenticationRequiresUserNameAndPassword(_)),
    export_c_func!(CFNetworkCopySystemProxySettings()),
    export_c_func!(CFNetworkCopyProxiesForURL(_, _)),
    export_c_func!(CFNetworkCopyProxiesForAutoConfigurationScript(_, _, _)),
    export_c_func!(SCNetworkReachabilityScheduleWithRunLoop(_, _, _)),
    export_c_func!(SCNetworkReachabilityUnscheduleFromRunLoop(_, _, _)),
    export_c_func!(SecItemAdd(_, _)),
    export_c_func!(SecItemCopyMatching(_, _)),
    export_c_func!(SecItemUpdate(_, _)),
    export_c_func!(SecItemDelete(_)),
    export_c_func!(ABAddressBookCreate()),
    export_c_func!(ABAddressBookCreateWithOptions(_, _)),
    export_c_func!(ABAddressBookGetAuthorizationStatus()),
    export_c_func!(ABAddressBookRequestAccessWithCompletion(_, _)),
    export_c_func!(ABAddressBookCopyArrayOfAllPeople(_)),
    export_c_func!(ABAddressBookGetPersonWithRecordID(_, _)),
    export_c_func!(ABRecordCopyValue(_, _)),
    export_c_func!(ABRecordGetRecordID(_)),
    export_c_func!(ABRecordGetRecordType(_)),
    export_c_func!(ABMultiValueCopyArrayOfAllValues(_)),
    export_c_func!(ABMultiValueCopyLabelAtIndex(_, _)),
    export_c_func!(ABPersonHasImageData(_)),
    export_c_func!(ABPersonCopyImageData(_)),
];