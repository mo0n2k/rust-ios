/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `NSFileManager` etc.

use super::ns_error::{
    NSCocoaErrorDomain, NSFileNoSuchFileError, NSFilePathErrorKey, NSFileReadNoSuchFileError,
    NSPOSIXErrorDomain,
};
use super::{ns_array, ns_string, NSUInteger};
use crate::dyld::{export_c_func, ConstantExports, FunctionExports, HostConstant};
use crate::frameworks::foundation::ns_string::get_static_str;
use crate::fs::{resolve_path, Fs, FsError, GuestFile, GuestOpenOptions, GuestPath, GuestPathBuf};
use crate::libc::errno::{EACCES, EEXIST, EINVAL, EIO, EISDIR, ENOENT, ENOTDIR, ENOTSUP, EROFS};
use crate::mem::{ConstPtr, MutPtr, Ptr};
use crate::objc::{
    autorelease, id, msg, msg_class, nil, objc_classes, release, ClassExports, HostObject,
};
use crate::Environment;

type NSSearchPathDirectory = NSUInteger;
const NSApplicationDirectory: NSSearchPathDirectory = 1;
const NSLibraryDirectory: NSSearchPathDirectory = 5;
const NSDocumentDirectory: NSSearchPathDirectory = 9;
const NSCachesDirectory: NSSearchPathDirectory = 13;

type NSSearchPathDomainMask = NSUInteger;
const NSUserDomainMask: NSSearchPathDomainMask = 1;

pub const NSFileModificationDate: &str = "NSFileModificationDate";
pub const NSFileSize: &str = "NSFileSize";
const NSFileSystemFreeSize: &str = "NSFileSystemFreeSize";
pub const NSFileType: &str = "NSFileType";
pub const NSFileTypeDirectory: &str = "NSFileTypeDirectory";
pub const NSFileTypeRegular: &str = "NSFileTypeRegular";

pub const CONSTANTS: ConstantExports = &[
    (
        "_NSFileModificationDate",
        HostConstant::NSString(NSFileModificationDate),
    ),
    ("_NSFileSize", HostConstant::NSString(NSFileSize)),
    (
        "_NSFileSystemFreeSize",
        HostConstant::NSString(NSFileSystemFreeSize),
    ),
    ("_NSFileType", HostConstant::NSString(NSFileType)),
    (
        "_NSFileTypeDirectory",
        HostConstant::NSString(NSFileTypeDirectory),
    ),
    (
        "_NSFileTypeRegular",
        HostConstant::NSString(NSFileTypeRegular),
    ),
];

fn NSSearchPathForDirectoriesInDomains(
    env: &mut Environment,
    directory: NSSearchPathDirectory,
    domain_mask: NSSearchPathDomainMask,
    expand_tilde: bool,
) -> id {
    // TODO: other cases not implemented
    assert!(domain_mask == NSUserDomainMask);
    assert!(expand_tilde);

    let dir = match directory {
        NSApplicationDirectory => {
            // This might not actually be correct. I haven't bothered to
            // test it because I can't think of a good reason an iPhone OS app
            // would have to request this;
            // Wolfenstein 3D requests it but never uses it.
            GuestPath::new(crate::fs::APPLICATIONS).to_owned()
        }
        NSDocumentDirectory => env.fs.home_directory().join("Documents"),
        NSLibraryDirectory => env.fs.home_directory().join("Library"),
        NSCachesDirectory => env.fs.home_directory().join("Library").join("Caches"),
        _ => todo!("NSSearchPathDirectory {}", directory),
    };
    let dir = ns_string::from_rust_string(env, String::from(dir));
    let dir_list = ns_array::from_vec(env, vec![dir]);
    autorelease(env, dir_list)
}

fn NSHomeDirectory(env: &mut Environment) -> id {
    let dir = env.fs.home_directory();
    let dir = ns_string::from_rust_string(env, String::from(dir.as_str()));
    autorelease(env, dir)
}

/// Check [crate::fs::Fs::new] for more info for
/// how temporary folder is setup on startup
fn NSTemporaryDirectory(env: &mut Environment) -> id {
    let dir = env.fs.home_directory().join("tmp");
    let dir = ns_string::from_rust_string(env, String::from(dir.as_str()));
    autorelease(env, dir)
}

pub const FUNCTIONS: FunctionExports = &[
    export_c_func!(NSHomeDirectory()),
    export_c_func!(NSTemporaryDirectory()),
    export_c_func!(NSSearchPathForDirectoriesInDomains(_, _, _)),
];

#[derive(Default)]
pub struct State {
    default_manager: Option<id>,
}

struct NSDirectoryEnumeratorHostObject {
    iterator: std::vec::IntoIter<GuestPathBuf>,
}
impl HostObject for NSDirectoryEnumeratorHostObject {}

// Darwin errno values, independent of the host operating system.
const ENOTEMPTY: i32 = 66;
fn file_errno(error: FsError) -> i32 {
    use std::io::ErrorKind;
    match error {
        FsError::AccessDenied => EACCES,
        FsError::AlreadyExist => EEXIST,
        FsError::DirectoryNotEmpty => ENOTEMPTY,
        FsError::DoesNotExist | FsError::NonexistentParentDir => ENOENT,
        FsError::InvalidParentDir => ENOTDIR,
        FsError::IsDirectory => EISDIR,
        FsError::ReadonlyParentDir => EROFS,
        FsError::IoError(err) => match err.kind() {
            ErrorKind::NotFound => ENOENT,
            ErrorKind::PermissionDenied => EACCES,
            ErrorKind::AlreadyExists => EEXIST,
            ErrorKind::InvalidInput => EINVAL,
            ErrorKind::DirectoryNotEmpty => ENOTEMPTY,
            ErrorKind::NotADirectory => ENOTDIR,
            ErrorKind::IsADirectory => EISDIR,
            ErrorKind::ReadOnlyFilesystem => EROFS,
            _ => EIO,
        },
    }
}

fn error_code(errno: i32, reading: bool) -> (&'static str, i32) {
    match errno {
        ENOENT if reading => (NSCocoaErrorDomain, NSFileReadNoSuchFileError),
        ENOENT => (NSCocoaErrorDomain, NSFileNoSuchFileError),
        _ => (NSPOSIXErrorDomain, errno),
    }
}

fn file_error(env: &mut Environment, out: MutPtr<id>, path: id, errno: i32, reading: bool) {
    if out.is_null() {
        return;
    }
    let (domain, code) = error_code(errno, reading);
    let domain = get_static_str(env, domain);
    let info: id = if path == nil {
        nil
    } else {
        let key = get_static_str(env, NSFilePathErrorKey);
        msg_class![env; NSDictionary dictionaryWithObject:path forKey:key]
    };
    let error: id = msg_class![env; NSError errorWithDomain:domain code:code userInfo:info];
    env.mem.write(out, error);
}

fn checked_path(env: &mut Environment, path: id, out: MutPtr<id>) -> Option<GuestPathBuf> {
    if path != nil {
        let name = ns_string::to_rust_string(env, path);
        if !name.is_empty()
            && !name.contains('\0')
            && !(cfg!(windows) && name.contains(['\\', ':', '*', '?', '"', '<', '>', '|']))
        {
            let parts = resolve_path(GuestPath::new(&name), Some(env.fs.working_directory()));
            return Some(format!("/{}", parts.join("/")).into());
        }
    }
    file_error(env, out, path, EINVAL, false);
    None
}

fn remove_item(fs: &mut Fs, path: &GuestPath) -> Result<(), FsError> {
    if !fs.exists(path) {
        return Err(FsError::DoesNotExist);
    }
    match fs.remove(path) {
        // Fs::remove only removes empty directories. Enumerate before
        // mutating the tree, and visit children before their parents.
        Err(FsError::DirectoryNotEmpty) if fs.access(path).2 => {
            let entries = fs
                .enumerate_recursive(path)
                .map_err(|_| FsError::AccessDenied)?;
            for child in entries.into_iter().rev() {
                fs.remove(path.join(child.as_str()))?;
            }
            fs.remove(path)
        }
        result => result,
    }
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation NSFileManager: NSObject

+ (id)defaultManager {
    if let Some(existing) = env.framework_state.foundation.ns_file_manager.default_manager {
        existing
    } else {
        let new: id = msg![env; this new];
        env.framework_state.foundation.ns_file_manager.default_manager = Some(new);
        new
    }
}

- (id)currentDirectoryPath {
    ns_string::from_rust_string(env, env.fs.working_directory().as_str().to_string())
}

- (bool)changeCurrentDirectoryPath:(id)path {
    let Some(guest) = checked_path(env, path, Ptr::null()) else { return false };
    env.fs.change_working_directory(&guest).is_ok()
}

- (bool)fileExistsAtPath:(id)path { // NSString*
    let out: MutPtr<bool> = Ptr::null();
    msg![env; this fileExistsAtPath:path isDirectory:out]
}

- (bool)fileExistsAtPath:(id)path // NSString*
             isDirectory:(MutPtr<bool>)is_dir {
    let guest = checked_path(env, path, Ptr::null());
    let res_exists = guest.as_ref().is_some_and(|p| env.fs.exists(p));
    let res_is_dir = guest.as_ref().is_some_and(|p| env.fs.is_dir(p));

    if !is_dir.is_null() {
        env.mem.write(is_dir, res_is_dir);
    }

    log_dbg!("[(NSFileManager*) {:?} fileExistsAtPath:{:?} isDirectory:{:?}] => {}", this, path, res_is_dir, res_exists);
    res_exists
}

- (bool)createFileAtPath:(id)path // NSString*
                contents:(id)data // NSData*
              attributes:(id)attributes { // NSDictionary*
    if checked_path(env, path, Ptr::null()).is_none() { return false; }
    if attributes != nil { log_once!("Ignoring file creation attributes"); }
    if data == nil {
        let empty: id = msg_class![env; NSData new];
        let res: bool = msg![env; empty writeToFile:path atomically:false];
        release(env, empty);
        res
    } else {
        msg![env; data writeToFile:path atomically:false]
    }
}

- (bool)removeItemAtPath:(id)path // NSString*
                   error:(MutPtr<id>)out_error { // NSError**
    let Some(guest) = checked_path(env, path, out_error) else { return false };
    match remove_item(&mut env.fs, &guest) {
        Ok(()) => true,
        Err(err) => {
            log_dbg!("removeItemAtPath {guest:?} failed: {err:?}");
            file_error(env, out_error, path, file_errno(err), false);
            false
        }
    }
}

- (bool)removeItemAtURL:(id)url error:(MutPtr<id>)error {
    if !msg![env; url isFileURL] {
        file_error(env, error, nil, EINVAL, false);
        return false;
    }
    let path: id = msg![env; url path];
    msg![env; this removeItemAtPath:path error:error]
}

- (bool)moveItemAtPath:(id)path // NSString*
                toPath:(id)toPath // NSString*
                 error:(MutPtr<id>)error { // NSError**
    transfer(env, path, toPath, error, true)
}

- (bool)createDirectoryAtPath:(id)path // NSString *
                   attributes:(id)attributes { // NSDictionary*
    let error: MutPtr<id> = Ptr::null();
    msg![env; this createDirectoryAtPath:path
             withIntermediateDirectories:false
                              attributes:attributes
                                   error:error]
}

- (bool)createDirectoryAtPath:(id)path // NSString *
  withIntermediateDirectories:(bool)with_intermediates
                   attributes:(id)attributes // NSDictionary*
                        error:(MutPtr<id>)error { // NSError**
    let Some(guest) = checked_path(env, path, error) else { return false };
    if attributes != nil { log_once!("Ignoring directory creation attributes"); }
    if env.fs.is_file(&guest) {
        file_error(env, error, path, EEXIST, false);
        return false;
    }
    let res = if with_intermediates {
        env.fs.create_dir_all(&guest)
    } else {
        env.fs.create_dir(&guest)
    };
    match res {
        Ok(()) => true,
        Err(err) => {
            file_error(env, error, path, file_errno(err), false);
            false
        }
    }
}

- (id)enumeratorAtPath:(id)path { // NSString*
    let Some(guest) = checked_path(env, path, Ptr::null()) else { return nil };
    let Ok(paths) = env.fs.enumerate_recursive(&guest) else {
        return nil;
    };
    let host_object = Box::new(NSDirectoryEnumeratorHostObject {
        iterator: paths.into_iter(),
    });
    let class = env.objc.get_known_class("NSDirectoryEnumerator", &mut env.mem);
    let enumerator = env.objc.alloc_object(class, host_object, &mut env.mem);
    autorelease(env, enumerator)
}

- (id)directoryContentsAtPath:(id)path /* NSString* */ { // NSArray*
    let error: MutPtr<id> = Ptr::null();
    msg![env; this contentsOfDirectoryAtPath:path error:error]
}

- (id)contentsOfDirectoryAtPath:(id)path /* NSString* */
                          error:(MutPtr<id>)error { // NSError**
    let Some(guest) = checked_path(env, path, error) else { return nil };
    let Ok(paths) = env.fs.enumerate(&guest) else {
        let code = if env.fs.exists(&guest) { ENOTDIR } else { ENOENT };
        file_error(env, error, path, code, true);
        return nil;
    };
    let paths: Vec<GuestPathBuf> = paths
        .map(|path| GuestPathBuf::from(GuestPath::new(path)))
        .collect();
    log_dbg!("directoryContentsAtPath {guest:?}: {paths:?}");
    let path_strings = paths
        .iter()
        .map(|name| ns_string::from_rust_string(env, name.as_str().to_string()))
        .collect();
    let res = ns_array::from_vec(env, path_strings);
    autorelease(env, res)
}

- (bool)isReadableFileAtPath:(id)path { // NSString*
    checked_path(env, path, Ptr::null()).is_some_and(|p| env.fs.access(&p).1)
}

- (bool)isWritableFileAtPath:(id)path { // NSString*
    checked_path(env, path, Ptr::null()).is_some_and(|p| env.fs.access(&p).2)
}

- (bool)isDeletableFileAtPath:(id)path { // NSString*
    let Some(guest) = checked_path(env, path, Ptr::null()) else { return false };
    env.fs.access(&guest).2 && guest.parent().is_some_and(|p| env.fs.access(p).2)
}

- (id)contentsAtPath:(id)path { // NSString *
    let Some(guest) = checked_path(env, path, Ptr::null()) else { return nil };
    if !env.fs.is_file(&guest) { return nil; }
    msg_class![env; NSData dataWithContentsOfFile:path]
}

- (bool)copyItemAtPath:(id)src // NSString*
                toPath:(id)dst // NSString*
                 error:(MutPtr<id>)error { // NSError**
    transfer(env, src, dst, error, false)
}

- (ConstPtr<u8>)fileSystemRepresentationWithPath:(id)path { // NSString*
    let length: NSUInteger = msg![env; path length];
    if length == 0 { return Ptr::null(); }
    // TODO: throw an exception if conversion fails
    msg![env; path UTF8String]
}

- (id)fileAttributesAtPath:(id)path // NSString *
              traverseLink:(bool)traverse {
    // TODO: other attributes
    log_once!("Warning: NSFileManager fileAttributesAtPath:traverseLink: returns only NSFileType, NSFileModificationDate and NSFileSize attributes!");

    let _ = traverse;
    let error: MutPtr<id> = Ptr::null();
    msg![env; this attributesOfItemAtPath:path error:error]
}

- (id)attributesOfItemAtPath:(id)path // NSString *
                       error:(MutPtr<id>)error { // NSError **
    // TODO: other attributes
    log_once!("Warning: NSFileManager attributesOfItemAtPath:error: returns only NSFileType, NSFileModificationDate and NSFileSize attributes!");

    let Some(guest) = checked_path(env, path, error) else { return nil };
    match file_attributes_common(env, &guest) {
        Ok(attrs) => attrs,
        Err(code) => {
            file_error(env, error, path, code, true);
            nil
        }
    }
}

- (bool)setAttributes:(id)attributes ofItemAtPath:(id)path error:(MutPtr<id>)error {
    let Some(guest) = checked_path(env, path, error) else { return false };
    let count: NSUInteger = msg![env; attributes count];
    let key = get_static_str(env, NSFileModificationDate);
    let date: id = msg![env; attributes objectForKey:key];
    let code = if !env.fs.exists(&guest) {
        ENOENT
    } else if count == 0 {
        return true;
    } else if count != 1 || date == nil || env.fs.is_dir(&guest) {
        ENOTSUP
    } else {
        let date_class = env.objc.get_known_class("NSDate", &mut env.mem);
        if msg![env; date isKindOfClass:date_class] {
            let timestamp: f64 = msg![env; date timeIntervalSince1970];
            match set_modified(&mut env.fs, &guest, timestamp) {
                Ok(()) => return true,
                Err(code) => code,
            }
        } else {
            EINVAL
        }
    };
    file_error(env, error, path, code, false);
    false
}

- (id)attributesOfFileSystemForPath:(id)path
                              error:(MutPtr<id>)error {
    // TODO: other attributes
    log_once!("Warning: NSFileManager attributesOfFileSystemForPath:error: returns only NSFileSystemFreeSize attribute!");

    let Some(guest) = checked_path(env, path, error) else { return nil };
    if !env.fs.exists(&guest) {
        file_error(env, error, path, ENOENT, true);
        return nil;
    }

    let dict = msg_class![env; NSMutableDictionary new];

    // Reporting 1 Gb of free space should be enough
    // TODO: unify with `statfs`
    // TODO: account for path
    let size: u64 = 1024 * 1024 * 1024;
    let size_num: id = msg_class![env; NSNumber numberWithUnsignedLongLong:size];

    let fs_free_size_key = get_static_str(env, NSFileSystemFreeSize);
    () = msg![env; dict setObject:size_num forKey:fs_free_size_key];

    let dict_imm = msg![env; dict copy];
    release(env, dict);
    autorelease(env, dict_imm)
}

@end

@implementation NSDirectoryEnumerator: NSEnumerator

- (id)nextObject {
    let host_obj = env.objc.borrow_mut::<NSDirectoryEnumeratorHostObject>(this);
    host_obj.iterator.next().map_or(nil, |s| ns_string::from_rust_string(env, String::from(s)))
}

@end

};

fn set_modified(fs: &mut Fs, path: &GuestPath, timestamp: f64) -> Result<(), i32> {
    // Fs::modified currently expects dates at or after the Unix epoch.
    let duration = std::time::Duration::try_from_secs_f64(timestamp).map_err(|_| EINVAL)?;
    let modified = std::time::UNIX_EPOCH.checked_add(duration).ok_or(EINVAL)?;
    let mut options = GuestOpenOptions::new();
    options.write();
    match fs.open_with_options(path, options).map_err(file_errno)? {
        GuestFile::File(file) => file
            .set_modified(modified)
            .map_err(|e| file_errno(FsError::IoError(e))),
        _ => Err(ENOTSUP),
    }
}

fn transfer(env: &mut Environment, src: id, dst: id, out: MutPtr<id>, moving: bool) -> bool {
    let Some(from) = checked_path(env, src, out) else {
        return false;
    };
    let Some(to) = checked_path(env, dst, out) else {
        return false;
    };
    // Fs::rename supports writable files only, and allows overwrites.
    // Foundation must reject an existing destination for both operations.
    let (path, code) = if !env.fs.exists(&from) {
        (src, ENOENT)
    } else if env.fs.exists(&to) {
        (dst, EEXIST)
    } else if env.fs.is_dir(&from) {
        (src, ENOTSUP)
    } else if moving && !env.fs.access(&from).2 {
        (src, EACCES)
    } else {
        let result = if moving {
            env.fs.rename(&from, &to)
        } else {
            let Ok(data) = env.fs.read(&from) else {
                file_error(env, out, src, EIO, true);
                return false;
            };
            env.fs.write(&to, &data)
        };
        match result {
            Ok(()) => return true,
            Err(err) => (dst, file_errno(err)),
        }
    };
    file_error(env, out, path, code, path == src && !moving);
    false
}

fn file_attributes_common(env: &mut Environment, guest_path: &GuestPath) -> Result<id, i32> {
    if !env.fs.exists(guest_path) {
        return Err(ENOENT);
    }

    // VFS directory and synthetic library nodes have no file metadata.
    let metadata = if env.fs.is_file(guest_path) && !guest_path.as_str().starts_with("/usr/lib/") {
        Some((
            env.fs.modified(guest_path).map_err(|_| EIO)? as f64,
            env.fs.size(guest_path).map_err(|_| EIO)?,
        ))
    } else {
        None
    };
    let dict = msg_class![env; NSMutableDictionary new];

    if let Some((timestamp, size)) = metadata {
        let date: id = msg_class![env; NSDate dateWithTimeIntervalSince1970:timestamp];
        let size_num: id = msg_class![env; NSNumber numberWithUnsignedLongLong:size];
        let modif_date_key = get_static_str(env, NSFileModificationDate);
        () = msg![env; dict setObject:date forKey:modif_date_key];
        let size_key = get_static_str(env, NSFileSize);
        () = msg![env; dict setObject:size_num forKey:size_key];
    }

    let file_type_key = get_static_str(env, NSFileType);
    // TODO: other types
    if env.fs.is_file(guest_path) {
        let file_type_regular = get_static_str(env, NSFileTypeRegular);
        () = msg![env; dict setObject:file_type_regular forKey:file_type_key];
    } else if env.fs.is_dir(guest_path) {
        let file_type_directory = get_static_str(env, NSFileTypeDirectory);
        () = msg![env; dict setObject:file_type_directory forKey:file_type_key];
    }

    let dict_imm = msg![env; dict copy];
    release(env, dict);
    Ok(autorelease(env, dict_imm))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_errors() {
        let mut fs = Fs::new_fake_fs();
        assert!(matches!(
            remove_item(&mut fs, GuestPath::new("/missing/file")),
            Err(FsError::DoesNotExist)
        ));
        for err in [FsError::DoesNotExist, FsError::NonexistentParentDir] {
            let errno = file_errno(err);
            assert_eq!(error_code(errno, false), (NSCocoaErrorDomain, 4));
            assert_eq!(error_code(errno, true), (NSCocoaErrorDomain, 260));
        }
    }

    #[test]
    fn guest_errno_mapping() {
        for (err, expected) in [
            (FsError::AlreadyExist, EEXIST),
            (FsError::DirectoryNotEmpty, 66),
            (FsError::ReadonlyParentDir, EROFS),
            (
                FsError::IoError(std::io::ErrorKind::PermissionDenied.into()),
                EACCES,
            ),
        ] {
            assert_eq!(
                error_code(file_errno(err), false),
                (NSPOSIXErrorDomain, expected)
            );
        }
    }
}
