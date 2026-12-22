/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Leaves a note when the launcher itself crashes, for its next start. Only a
//! real crash writes one: ending the launcher or losing power doesn't.

use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

static CRASH_FILE: OnceLock<PathBuf> = OnceLock::new();

/// Creates the file, once: the first error is the one that matters.
fn note(text: &str) {
    if let Some(p) = CRASH_FILE.get() {
        let file = fs::OpenOptions::new().write(true).create_new(true).open(p);
        if let Ok(mut f) = file {
            let _ = std::io::Write::write_all(&mut f, text.as_bytes());
        }
    }
}

/// From now on a crash of the launcher writes `file`.
pub fn start(file: PathBuf) {
    let _ = CRASH_FILE.set(file);
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Background threads can fail without taking the launcher down.
        if std::thread::current().name() == Some("main") {
            let trace = std::backtrace::Backtrace::force_capture();
            note(&format!(
                "Code address: {}\nthread 'main' {info}\nstack backtrace:\n{trace:#}\n",
                touchHLE::code_address()
            ));
        }
        default(info);
    }));
    native::watch();
}

/// Crashes outside Rust, such as in a graphics driver.
#[cfg(windows)]
mod native {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetUnhandledExceptionFilter(
            f: Option<unsafe extern "system" fn(*const *const u32) -> i32>,
        ) -> *const std::ffi::c_void;
    }

    unsafe extern "system" fn filter(info: *const *const u32) -> i32 {
        // SAFETY: Windows passes a pointer to EXCEPTION_POINTERS, which
        // starts with the record, which starts with the exception's code.
        let code = unsafe { **info };
        super::note(&format!("Error: system error {code:#010x}\n"));
        0 // Let Windows end the program as usual.
    }

    pub fn watch() {
        // SAFETY: the filter stays valid for the program's whole life.
        unsafe { SetUnhandledExceptionFilter(Some(filter)) };
    }
}

#[cfg(unix)]
mod native {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::sync::OnceLock;

    static PATH: OnceLock<CString> = OnceLock::new();

    /// Only makes calls that are allowed in a signal handler.
    extern "C" fn handler(sig: libc::c_int) {
        let mut text = *b"Error: system signal 00\n";
        text[21] += (sig / 10 % 10) as u8;
        text[22] += (sig % 10) as u8;
        // SAFETY: the path and the text outlive the calls.
        unsafe {
            if let Some(p) = PATH.get() {
                let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL;
                let fd = libc::open(p.as_ptr(), flags, 0o600);
                if fd >= 0 {
                    libc::write(fd, text.as_ptr().cast(), text.len());
                    libc::close(fd);
                }
            }
            libc::signal(sig, libc::SIG_DFL);
            libc::raise(sig);
        }
    }

    pub fn watch() {
        let path = super::CRASH_FILE.get().map(|p| p.as_os_str().as_bytes());
        if let Some(p) = path.and_then(|p| CString::new(p).ok()) {
            let _ = PATH.set(p);
        }
        let f = handler as extern "C" fn(libc::c_int);
        for sig in [
            libc::SIGSEGV,
            libc::SIGBUS,
            libc::SIGILL,
            libc::SIGFPE,
            libc::SIGABRT,
        ] {
            // SAFETY: installs the handler above.
            unsafe { libc::signal(sig, f as usize as libc::sighandler_t) };
        }
    }
}

/// Called each frame. Test hook: TOUCHHLE_TEST_CRASH set to launcher-panic or
/// launcher-segv crashes the launcher after a few seconds.
pub fn test_hook() {
    static HOOK: OnceLock<(String, Instant)> = OnceLock::new();
    let (mode, start) = HOOK.get_or_init(|| {
        let mode = std::env::var("TOUCHHLE_TEST_CRASH").unwrap_or_default();
        (mode, Instant::now())
    });
    if !mode.starts_with("launcher-") || start.elapsed().as_secs() < 3 {
        return;
    }
    match mode.as_str() {
        "launcher-panic" => panic!("Test crash (TOUCHHLE_TEST_CRASH=launcher-panic)"),
        // SAFETY: not safe, on purpose: a real memory access error.
        "launcher-segv" => unsafe { std::ptr::without_provenance_mut::<u8>(8).write_volatile(1) },
        _ => (),
    }
}
