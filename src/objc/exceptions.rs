/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Objective-C exceptions (`@throw`, `@try`/`@catch`/`@finally`).
//!
//! On iPhone OS (armv7, Objective-C 2.0 "zero-cost" exceptions, which on ARM
//! are really setjmp/longjmp-based), Objective-C exceptions are C++ exceptions
//! in disguise, just like in Apple's objc4 runtime:
//!
//! - `objc_exception_throw` allocates an exception with
//!   `__cxa_allocate_exception`, puts the object and a special type_info
//!   ("ehtype") in it, and calls `__cxa_throw`.
//! - `__objc_personality_v0` simply forwards to the C++ personality routine,
//!   `__gxx_personality_sj0`.
//! - `@catch (Foo *e)` clauses reference an `OBJC_EHTYPE_$_Foo` type_info,
//!   whose `__do_catch` virtual method checks the thrown object's class
//!   hierarchy.
//! - `objc_begin_catch`/`objc_end_catch` wrap `__cxa_begin_catch` and
//!   `__cxa_end_catch`.
//!
//! All the actual unwinding is done by the guest copies of libgcc and
//! libstdc++ that we load (see `touchHLE_dylibs/`), so this module only
//! provides the glue. Because `__cxa_throw` never returns (it longjmps to a
//! landing pad), the throw and personality functions must not call into the
//! guest in a nested way: instead they set up the registers and redirect the
//! guest PC, i.e. they do a tail call. See [crate::dyld::Dyld::do_lazy_link]
//! for how such functions are linked.
//!
//! Limitations:
//! - The thrown object is not retained/released by the runtime (objc4 doesn't
//!   either on iOS, outside of GC).
//! - `objc_exception_throw` may only be called by guest code, not from host
//!   code, since it doesn't return.
//! - Exceptions from host code (e.g. `NSException raise`) are not supported:
//!   host code still panics in those situations.
//!
//! Resources:
//! - Apple's objc4 `objc-exception.mm`
//! - GCC 4.2 libstdc++ `eh_personality.cc` and `tinfo.cc`

use super::{id, nil, Class, ClassHostObject, ObjC};
use crate::abi::{CallFromHost, GuestFunction};
use crate::dyld::{export_c_func, ConstantExports, FunctionExports, HostConstant};
use crate::mem::{guest_size_of, ConstPtr, ConstVoidPtr, GuestUSize, MutPtr, MutVoidPtr, SafeRead};
use crate::Environment;
use std::collections::HashMap;

/// Layout of `struct objc_typeinfo` (objc4), which is a C++ `std::type_info`
/// subclass with an extra class pointer.
///
/// The extra `self_` field is not in objc4. It is there so that if a C++
/// `catch (T *)` clause is checked against an Objective-C exception, the
/// fields libstdc++'s `__pbase_type_info::__do_catch` reads (`__flags` and
/// `__pointee`) are harmless: `__pointee` then points back to this ehtype,
/// whose `__do_upcast` always returns false.
#[derive(Copy, Clone, Debug)]
#[repr(C, packed)]
pub(super) struct objc_typeinfo {
    /// Points to [State::vtable] + 2 words (C++ ABI vtable address point).
    vtable: ConstPtr<GuestFunction>,
    name: ConstPtr<u8>,
    /// `nil` means "matches any object" (`@catch (id e)`).
    cls: Class,
    self_: ConstPtr<objc_typeinfo>,
}
unsafe impl SafeRead for objc_typeinfo {}

/// Layout of the thrown object as seen by libstdc++ (objc4's
/// `struct objc_exception`).
#[derive(Copy, Clone, Debug)]
#[repr(C, packed)]
struct objc_exception {
    obj: id,
    tinfo: objc_typeinfo,
}
unsafe impl SafeRead for objc_exception {}

#[derive(Default)]
pub(super) struct State {
    /// The shared fake C++ vtable for all Objective-C ehtypes.
    vtable: Option<ConstPtr<GuestFunction>>,
    /// Cached C strings used as type_info names.
    class_names: HashMap<Class, ConstPtr<u8>>,
}

/// Symbols of host functions in this module that redirect the guest PC rather
/// than returning normally. They must always be called via a trampoline that
/// is `svc; bx lr`, so the linker treats them specially.
pub const HOST_FUNCTIONS_THAT_BRANCH: &[&str] = &[
    "_objc_exception_throw",
    "_objc_exception_rethrow",
    "___objc_personality_v0",
];

/// Number of entries in the fake vtable, including the two header words.
const VTABLE_LEN: GuestUSize = 8;

/// Find a function exported by a guest dylib (libstdc++/libgcc).
fn guest_function(env: &Environment, symbol: &str) -> GuestFunction {
    let addr = env
        .bins
        .iter()
        .find_map(|bin| bin.exported_symbols.get(symbol))
        .unwrap_or_else(|| {
            panic!(
                "Objective-C exceptions need {symbol} from libstdc++, but it isn't loaded. Is the \
                 app linked against libstdc++?"
            )
        });
    GuestFunction::from_addr_with_thumb_bit(*addr)
}

/// Redirect execution of the guest to `target`, keeping the argument registers,
/// stack and LR as they are. Only valid in a host function called from guest
/// code via a normal `svc; bx lr` trampoline.
fn tail_call(env: &mut Environment, target: GuestFunction) {
    env.cpu.branch(target);
}

fn get_vtable(env: &mut Environment) -> ConstPtr<GuestFunction> {
    if let Some(vtable) = env.objc.exceptions.vtable {
        return vtable;
    }
    let mut proc = |name| {
        env.dyld
            .create_proc_address(&mut env.mem, &mut env.cpu, name)
            .unwrap()
    };
    let noop = proc("___touchHLE_objc_ehtype_noop");
    let is_pointer = proc("___touchHLE_objc_ehtype_true");
    let false_ = proc("___touchHLE_objc_ehtype_false");
    let do_catch = proc("___touchHLE_objc_ehtype_do_catch");
    let entries: [GuestFunction; VTABLE_LEN as usize] = [
        GuestFunction::null_ptr(), // offset to top
        GuestFunction::null_ptr(), // typeinfo of the typeinfo
        noop,                      // complete object destructor
        noop,                      // deleting destructor
        is_pointer,                // __is_pointer_p
        false_,                    // __is_function_p
        do_catch,                  // __do_catch
        false_,                    // __do_upcast
    ];
    let vtable: MutPtr<GuestFunction> = env
        .mem
        .alloc(VTABLE_LEN * guest_size_of::<GuestFunction>())
        .cast();
    for (i, entry) in entries.into_iter().enumerate() {
        env.mem.write(vtable + i as GuestUSize, entry);
    }
    let vtable = vtable.cast_const();
    env.objc.exceptions.vtable = Some(vtable);
    vtable
}

/// The value of the `vtable` field of an Objective-C ehtype.
fn vtable_address_point(env: &mut Environment) -> ConstPtr<GuestFunction> {
    get_vtable(env) + 2
}

fn class_name_cstr(env: &mut Environment, class: Class) -> ConstPtr<u8> {
    if let Some(&name) = env.objc.exceptions.class_names.get(&class) {
        return name;
    }
    let name = if class == nil {
        "id".to_string()
    } else {
        env.objc
            .try_get_class_name(class)
            .unwrap_or("(unknown class)")
            .to_string()
    };
    let name = env.mem.alloc_and_write_cstr(name.as_bytes()).cast_const();
    env.objc.exceptions.class_names.insert(class, name);
    name
}

fn new_ehtype(env: &mut Environment, cls: Class) -> objc_typeinfo {
    objc_typeinfo {
        vtable: vtable_address_point(env),
        name: class_name_cstr(env, cls),
        cls,
        self_: ConstPtr::null(),
    }
}

/// Allocate a standalone ehtype, as used by `@catch` clauses.
fn alloc_ehtype(env: &mut Environment, cls: Class) -> ConstVoidPtr {
    let tinfo = new_ehtype(env, cls);
    let ptr: MutPtr<objc_typeinfo> = env.mem.alloc_and_write(tinfo);
    let mut tinfo = tinfo;
    tinfo.self_ = ptr.cast_const();
    env.mem.write(ptr, tinfo);
    ptr.cast_void().cast_const()
}

/// Is `class` or one of its superclasses `handler_class`?
pub(super) fn class_matches(objc: &ObjC, class: Class, handler_class: Class) -> bool {
    let mut class = class;
    while class != nil {
        if class == handler_class {
            return true;
        }
        // Placeholder classes (unimplemented/fake) have no known superclass.
        let Some(&ClassHostObject { superclass, .. }) = objc
            .get_host_object(class)
            .and_then(|o| o.as_any().downcast_ref())
        else {
            break;
        };
        class = superclass;
    }
    false
}

/// `void objc_exception_throw(id exception)`
fn objc_exception_throw(env: &mut Environment, exception: id) {
    let class = if exception == nil {
        nil
    } else {
        ObjC::read_isa(exception, &env.mem)
    };
    log!(
        "objc_exception_throw: {:?} (class {:?})",
        exception,
        env.objc.try_get_class_name(class)
    );

    let allocate = guest_function(env, "___cxa_allocate_exception");
    let throw = guest_function(env, "___cxa_throw");

    let size = guest_size_of::<objc_exception>();
    let exc: MutVoidPtr = allocate.call_from_host(env, (size,));
    let exc: MutPtr<objc_exception> = exc.cast();
    let mut tinfo = new_ehtype(env, class);
    tinfo.self_ = (exc.cast::<u8>() + guest_size_of::<id>())
        .cast::<objc_typeinfo>()
        .cast_const();
    env.mem.write(
        exc,
        objc_exception {
            obj: exception,
            tinfo,
        },
    );

    // __cxa_throw(void *thrown_object, std::type_info *tinfo, void (*dest)(void *))
    let regs = env.cpu.regs_mut();
    regs[0] = exc.to_bits();
    regs[1] = tinfo.self_.to_bits();
    regs[2] = 0; // no destructor needed
    tail_call(env, throw);
}

/// `void objc_exception_rethrow(void)`
fn objc_exception_rethrow(env: &mut Environment) {
    let rethrow = guest_function(env, "___cxa_rethrow");
    tail_call(env, rethrow);
}

/// `id objc_begin_catch(void *exc_buf)`
fn objc_begin_catch(env: &mut Environment, exc_buf: MutVoidPtr) -> id {
    let begin_catch = guest_function(env, "___cxa_begin_catch");
    let adjusted: MutVoidPtr = begin_catch.call_from_host(env, (exc_buf,));
    adjusted.cast()
}

/// `void objc_end_catch(void)`
fn objc_end_catch(env: &mut Environment) {
    let end_catch = guest_function(env, "___cxa_end_catch");
    () = end_catch.call_from_host(env, ());
}

/// `__objc_personality_v0`: the arguments (including a 64-bit exception class
/// in r2/r3) are passed through untouched to `__gxx_personality_sj0`.
fn __objc_personality_v0(env: &mut Environment) {
    let gxx_personality = guest_function(env, "___gxx_personality_sj0");
    tail_call(env, gxx_personality);
}

fn __touchHLE_objc_ehtype_noop(_env: &mut Environment, _this: ConstVoidPtr) {}

fn __touchHLE_objc_ehtype_true(_env: &mut Environment, _this: ConstVoidPtr) -> bool {
    true
}

fn __touchHLE_objc_ehtype_false(_env: &mut Environment, _this: ConstVoidPtr) -> bool {
    false
}

/// `bool __do_catch(const type_info *thrown_type, void **thrown_obj_p,
/// unsigned outer) const`, called with `this` being the `@catch` clause's
/// ehtype. Since our `__is_pointer_p` returns true, `*thrown_obj_p` is the
/// thrown object itself.
fn __touchHLE_objc_ehtype_do_catch(
    env: &mut Environment,
    this: ConstPtr<objc_typeinfo>,
    thrown_type: ConstPtr<objc_typeinfo>,
    thrown_obj_p: MutPtr<id>,
    _outer: u32,
) -> bool {
    let our_vtable = vtable_address_point(env);
    // Only the first field is read until we know it's one of ours.
    let thrown_vtable: ConstPtr<GuestFunction> = env.mem.read(thrown_type.cast());
    if thrown_vtable != our_vtable {
        // A C++ exception can't be caught by an Objective-C @catch.
        return false;
    }
    let handler_class = env.mem.read(this).cls;
    let exception: id = env.mem.read(thrown_obj_p);
    let matched = if handler_class == nil {
        true // @catch (id e)
    } else if exception == nil {
        false
    } else {
        let class = ObjC::read_isa(exception, &env.mem);
        class_matches(&env.objc, class, handler_class)
    };
    log_dbg!(
        "objc ehtype __do_catch: {:?} vs handler {:?} => {}",
        exception,
        env.objc.try_get_class_name(handler_class),
        matched
    );
    if matched {
        env.mem.write(thrown_obj_p, exception);
    }
    matched
}

pub const CONSTANTS: ConstantExports = &[
    (
        "_OBJC_EHTYPE_$_NSException",
        HostConstant::Custom(|env| {
            let cls =
                env.objc
                    .link_class("NSException", /* is_metaclass: */ false, &mut env.mem);
            alloc_ehtype(env, cls)
        }),
    ),
    (
        "_OBJC_EHTYPE_id",
        HostConstant::Custom(|env| alloc_ehtype(env, nil)),
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn struct_layouts_match_objc4() {
        // vtable, name, cls (+ our self pointer)
        assert_eq!(guest_size_of::<objc_typeinfo>(), 16);
        // obj, then the embedded typeinfo
        assert_eq!(guest_size_of::<objc_exception>(), 20);
    }

    #[test]
    fn vtable_has_type_info_layout() {
        // 2 header words + 2 destructors + __is_pointer_p, __is_function_p,
        // __do_catch, __do_upcast
        assert_eq!(VTABLE_LEN, 8);
    }
}

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(objc_exception_throw(_)),
    export_c_func!(objc_exception_rethrow()),
    export_c_func!(objc_begin_catch(_)),
    export_c_func!(objc_end_catch()),
    export_c_func!(__objc_personality_v0()),
    export_c_func!(__touchHLE_objc_ehtype_noop(_)),
    export_c_func!(__touchHLE_objc_ehtype_true(_)),
    export_c_func!(__touchHLE_objc_ehtype_false(_)),
    export_c_func!(__touchHLE_objc_ehtype_do_catch(_, _, _, _)),
];
