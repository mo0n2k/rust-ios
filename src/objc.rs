/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Objective-C runtime.
//!
//! Apple's [Programming with Objective-C](https://developer.apple.com/library/archive/documentation/Cocoa/Conceptual/ProgrammingWithObjectiveC/Introduction/Introduction.html)
//! is a useful introduction to the language from a user's perspective.
//! There are further resources in the child modules of this module, but they
//! are more implementation-specific.
//!
//! The strategy for this emulator will be to provide our own implementations of
//! an Objective-C runtime and libraries for it (Foundation etc). These
//! implementations will be "host code": Rust code forming part of the emulator,
//! not emulated code. The runtime will need to be able to handle classes that
//! originate from the guest app, classes defined by the host, and sometimes
//! classes that are both (considering Objective-C's support for inheritance,
//! categories and dynamic class editing).

use crate::dyld::{export_c_func, ConstantExports, FunctionExports, HostConstant, HostDylib};
use crate::objc::messages::ThreadInitializer;
use crate::MutexId;
use std::collections::{HashMap, HashSet};

mod arc;
mod classes;
mod exceptions;
mod fast_map;
mod messages;
mod methods;
mod objects;
mod properties;
mod selectors;
mod synchronization;

pub use classes::{object_cxx_construct, objc_classes, Class, ClassExports, ClassTemplate};
pub use exceptions::HOST_FUNCTIONS_THAT_BRANCH;
pub use messages::{
    autorelease, msg, msg_class, msg_send, msg_send_no_initialize, msg_send_no_type_checking,
    msg_send_super2, msg_super, objc_super, release, retain,
};
pub use methods::{HostIMP, IMP};
pub use objects::{
    id, impl_HostObject_with_superclass, nil, AnyHostObject, HostObject, TrivialHostObject,
};
pub use properties::todo_objc_setter;
pub use selectors::{selector, SEL};

use crate::mem::ConstVoidPtr;
use crate::Environment;
use fast_map::FastMap;
use classes::{
    class_addMethod, class_getInstanceSize, class_getMethodImplementation, class_getName, class_getProperty, class_getSuperclass,
    class_replaceMethod, objc_getClass, objc_getClassList, objc_lookUpClass, ClassHostObject,
    FakeClass, UnimplementedClass,
};
pub(crate) use messages::objc_msgSend;
pub(crate) use messages::log_once;
use messages::{
    objc_enumerationMutation, objc_msgSendSuper2, objc_msgSendSuper2_stret, objc_msgSend_stret,
    MsgSendSignature, MsgSendSuperSignature,
};
use methods::method_list_t;
use objects::{objc_object, object_getClass, object_getClassName, HostObjectEntry};
use properties::{ivar_list_t, objc_copyStruct, objc_getProperty, objc_setProperty};
use selectors::{sel_getName, sel_registerName};
use synchronization::{objc_sync_enter, objc_sync_exit};

/// Typedef for `NSZone *`. This is a [fossil type] found in the signature of
/// `allocWithZone:` and similar methods. Its value is always ignored.
///
/// [fossil type]: https://en.wiktionary.org/wiki/fossil_word
pub type NSZonePtr = crate::mem::MutVoidPtr;

/// Main type holding Objective-C runtime state.
pub struct ObjC {
    /// Known selectors (interned method name strings).
    selectors: HashMap<String, SEL>,

    /// Mapping of known (guest) object pointers to their host objects.
    ///
    /// If an object isn't in this map, we will consider it not to exist.
    objects: FastMap<id, HostObjectEntry>,

    /// Known classes.
    ///
    /// Look at the `isa` to get the metaclass for a class.
    classes: HashMap<String, Class>,

    /// Mutexes used in @synchronized blocks (objc_sync_enter/exit).
    sync_mutexes: HashMap<id, MutexId>,

    /// Mutexes for running the +initialize function.
    initializer_threads: HashMap<id, ThreadInitializer>,

    /// Temporary storage for optional type information when sending a message.
    /// Type information isn't part of the `objc_msgSend` ABI, so an alternative
    /// channel is needed.
    message_type_info: Option<(std::any::TypeId, &'static str)>,

    /// State for Objective-C exception support.
    exceptions: exceptions::State,

    /// Objects registered as notification observers (see
    /// [ObjC::watch_dealloc]), and those of them deallocated since the
    /// notification centers last checked.
    watched: HashSet<id>,
    dead_watched: Vec<id>,
}

impl ObjC {
    pub fn new() -> ObjC {
        ObjC {
            selectors: HashMap::new(),
            objects: FastMap::default(),
            classes: HashMap::new(),
            sync_mutexes: HashMap::new(),
            initializer_threads: HashMap::new(),
            message_type_info: None,
            exceptions: Default::default(),
            watched: HashSet::new(),
            dead_watched: Vec::new(),
        }
    }
}

pub const DYLIB: HostDylib = HostDylib {
    path: "/usr/lib/libobjc.A.dylib",
    aliases: &["/usr/lib/libobjc.dylib"],
    class_exports: &[],
    constant_exports: &[CONSTANTS, exceptions::CONSTANTS],
    function_exports: &[FUNCTIONS, arc::FUNCTIONS, exceptions::FUNCTIONS],
};

const CONSTANTS: ConstantExports = &[
    // We don't use these in our Objective-C runtime, but exporting useless
    // symbols for these silences the warning about the unhandled relocation,
    // and avoids a linker error for the integration tests.
    ("__objc_empty_vtable", HostConstant::NullPtr),
    ("__objc_empty_cache", HostConstant::NullPtr),
    // `const CFNullRef kCFNull`: toll-free bridged with `[NSNull null]`.
    // This really belongs to CoreFoundation, but it is exported here because
    // that framework is owned by another workstream for now. Symbol lookup
    // searches every host dylib, so the guest can't tell the difference.
    // TODO: move to `frameworks::core_foundation` once convenient.
    ("_kCFNull", HostConstant::Custom(get_kCFNull)),
];

#[allow(non_snake_case)]
fn get_kCFNull(env: &mut Environment) -> ConstVoidPtr {
    let null: id = msg_class![env; NSNull null];
    env.mem.alloc_and_write(null).cast_void().cast_const()
}

const FUNCTIONS: FunctionExports = &[
    export_c_func!(class_getInstanceSize(_)),
    export_c_func!(class_getSuperclass(_)),
    export_c_func!(class_getProperty(_, _)),
    export_c_func!(class_getMethodImplementation(_, _)),
    export_c_func!(class_replaceMethod(_, _, _, _)),
    export_c_func!(objc_msgSend(_, _)),
    export_c_func!(objc_msgSend_stret(_, _, _)),
    export_c_func!(objc_msgSendSuper2(_, _)),
    export_c_func!(objc_msgSendSuper2_stret(_, _, _)),
    export_c_func!(objc_getClass(_)),
    export_c_func!(objc_lookUpClass(_)),
    export_c_func!(objc_getClassList(_, _)),
    export_c_func!(objc_enumerationMutation(_)),
    export_c_func!(objc_getProperty(_, _, _, _)),
    export_c_func!(objc_setProperty(_, _, _, _, _, _)),
    export_c_func!(objc_copyStruct(_, _, _, _, _)),
    export_c_func!(objc_sync_enter(_)),
    export_c_func!(objc_sync_exit(_)),
    export_c_func!(object_getClass(_)),
    export_c_func!(sel_registerName(_)),
    export_c_func!(sel_getName(_)),
    export_c_func!(object_getClassName(_)),
    export_c_func!(class_getName(_)),
    export_c_func!(class_addMethod(_, _, _, _)),
];

#[cfg(test)]
mod tests {
    use crate::dyld::search_host_dylibs;

    /// Runtime functions imported by iOS 4-era apps (e.g. ARC code and
    /// Objective-C exceptions) that must be resolvable.
    const REQUIRED_FUNCTIONS: &[&str] = &[
        "_objc_retain",
        "_objc_release",
        "_objc_autorelease",
        "_objc_autoreleaseReturnValue",
        "_objc_retainAutoreleasedReturnValue",
        "_objc_retainAutorelease",
        "_objc_retainAutoreleaseReturnValue",
        "_objc_storeStrong",
        "_objc_retainBlock",
        "__Block_copy",
        "_objc_autoreleasePoolPush",
        "_objc_autoreleasePoolPop",
        "_objc_msgSendSuper2_stret",
        "_objc_lookUpClass",
        "_objc_getClassList",
        "_objc_enumerationMutation",
        "_objc_exception_throw",
        "_objc_exception_rethrow",
        "_objc_begin_catch",
        "_objc_end_catch",
        "___objc_personality_v0",
    ];

    const REQUIRED_CONSTANTS: &[&str] = &[
        "_kCFNull",
        "_OBJC_EHTYPE_$_NSException",
        "_OBJC_EHTYPE_id",
        "___mb_cur_max",
    ];

    #[test]
    fn required_runtime_functions_are_exported() {
        for &symbol in REQUIRED_FUNCTIONS {
            assert!(
                search_host_dylibs(|dylib| dylib.function_exports, symbol).is_some(),
                "{symbol} is not exported"
            );
        }
    }

    #[test]
    fn required_runtime_constants_are_exported() {
        for &symbol in REQUIRED_CONSTANTS {
            assert!(
                search_host_dylibs(|dylib| dylib.constant_exports, symbol).is_some(),
                "{symbol} is not exported"
            );
        }
    }

    #[test]
    fn branching_host_functions_are_exported() {
        for &symbol in super::HOST_FUNCTIONS_THAT_BRANCH {
            assert!(
                search_host_dylibs(|dylib| dylib.function_exports, symbol).is_some(),
                "{symbol} is not exported"
            );
        }
    }
}
