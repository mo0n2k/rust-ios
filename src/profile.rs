/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Debug aid: with `TOUCHHLE_PROFILE=<file>`, write one line per frame put on
//! screen, with where the time went, to find what causes slow loading and
//! stutter. Does nothing (one relaxed atomic load) otherwise.
//!
//! All time on the emulator thread belongs to exactly one label at a time: the
//! host function the guest called, "guest" for emulated code, or a named part
//! of the emulator. Callers keep the previous label in a local variable, so it
//! survives the coroutine switches between guest threads.
//!
//! Lines are `F <ms since start> <frame ms> cpu=<ms> <label>=<ms>...` for a
//! frame (`cpu` is processor time the thread really got, so it can be compared
//! between runs on a busy computer), `P <ms>` when the app presents, and
//! `E <ms> <text>` for events.
//!
//! With `TOUCHHLE_PROFILE_MESSAGES=1` as well, Objective-C methods implemented
//! by the emulator get their own labels. That costs time itself, so don't
//! compare such runs with others.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

static ENABLED: AtomicU8 = AtomicU8::new(2);

#[inline]
pub fn enabled() -> bool {
    match ENABLED.load(Ordering::Relaxed) {
        0 => false,
        1 => true,
        _ => init(),
    }
}

#[cold]
fn init() -> bool {
    let file = std::env::var_os("TOUCHHLE_PROFILE").and_then(|p| std::fs::File::create(p).ok());
    let on = file.is_some();
    if let Some(file) = file {
        let now = Instant::now();
        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                out: std::io::BufWriter::with_capacity(1 << 20, file),
                start: now,
                last_frame: now,
                last_flush: now,
                since: now,
                last_cpu: thread_cpu_time(),
                label: "startup",
                times: HashMap::new(),
            })
        });
    }
    ENABLED.store(on as u8, Ordering::Relaxed);
    on
}

/// Whether to give Objective-C methods labels, see the module documentation.
pub fn messages() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    enabled() && *ON.get_or_init(|| std::env::var_os("TOUCHHLE_PROFILE_MESSAGES").is_some())
}

/// Processor time used by this thread.
#[cfg(windows)]
fn thread_cpu_time() -> Duration {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Threading::GetCurrentThread;
    // GetThreadTimes only counts whole 15.6 ms ticks.
    #[link(name = "kernel32")]
    extern "system" {
        fn QueryThreadCycleTime(thread: HANDLE, cycles: *mut u64) -> i32;
    }
    let cycles = || {
        let mut cycles = 0;
        // SAFETY: plain out-parameter.
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
        cycles
    };
    static PER_US: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    let per_us = *PER_US.get_or_init(|| {
        // The best of a few tries, in case one gets interrupted.
        (0..10)
            .map(|_| {
                let (t, c) = (Instant::now(), cycles());
                while t.elapsed() < Duration::from_millis(1) {}
                (cycles() - c) as f64 / t.elapsed().as_secs_f64() / 1e6
            })
            .fold(1.0, f64::max)
    });
    Duration::from_secs_f64(cycles() as f64 / per_us / 1e6)
}
#[cfg(not(windows))]
fn thread_cpu_time() -> Duration {
    // SAFETY: plain out-parameter.
    let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

struct State {
    out: std::io::BufWriter<std::fs::File>,
    start: Instant,
    last_frame: Instant,
    last_flush: Instant,
    since: Instant,
    last_cpu: Duration,
    label: &'static str,
    times: HashMap<&'static str, Duration>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Charge time from now on to `label`. Returns the previous label, to be
/// passed to this function again when the work is done.
#[inline]
pub fn switch(label: &'static str) -> &'static str {
    if !enabled() {
        return "";
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(s) = s.as_mut() else { return "" };
        let now = Instant::now();
        *s.times.entry(s.label).or_default() += now - s.since;
        s.since = now;
        std::mem::replace(&mut s.label, label)
    })
}

/// Charge the time `f` takes to `label`.
#[inline]
pub fn scope<R>(label: &'static str, f: impl FnOnce() -> R) -> R {
    let old = switch(label);
    let r = f();
    switch(old);
    r
}

/// A `'static` copy of a name that isn't, to use as a label.
pub fn intern(name: &str) -> &'static str {
    thread_local! {
        static NAMES: RefCell<std::collections::HashSet<&'static str>> = RefCell::default();
    }
    NAMES.with(|n| {
        let mut n = n.borrow_mut();
        if let Some(&known) = n.get(name) {
            return known;
        }
        let new: &'static str = Box::leak(name.to_string().into_boxed_str());
        n.insert(new);
        new
    })
}

/// Note something that happened, with the time.
pub fn event(text: impl FnOnce() -> String) {
    if !enabled() {
        return;
    }
    STATE.with(|s| {
        if let Some(s) = s.borrow_mut().as_mut() {
            let ms = s.start.elapsed().as_secs_f64() * 1000.0;
            let _ = writeln!(s.out, "E {ms:.1} {}", text());
        }
    });
}

/// The app presented a frame (it may not be on screen yet).
pub fn app_present() {
    if !enabled() {
        return;
    }
    STATE.with(|s| {
        if let Some(s) = s.borrow_mut().as_mut() {
            let ms = s.start.elapsed().as_secs_f64() * 1000.0;
            let _ = writeln!(s.out, "P {ms:.1}");
        }
    });
}

/// A frame was put on screen.
pub fn frame() {
    if !enabled() {
        return;
    }
    switch(switch("profiler")); // charge the current label up to now
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(s) = s.as_mut() else { return };
        let now = Instant::now();
        let took = now - s.last_frame;
        s.last_frame = now;
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let cpu = thread_cpu_time();
        let cpu_took = cpu.saturating_sub(s.last_cpu);
        s.last_cpu = cpu;
        let _ = write!(
            s.out,
            "F {:.1} {:.2} cpu={:.2}",
            ms(now - s.start),
            ms(took),
            ms(cpu_took)
        );
        let mut times: Vec<_> = s.times.drain().filter(|t| ms(t.1) >= 0.3).collect();
        times.sort_by_key(|t| std::cmp::Reverse(t.1));
        for (label, t) in times.iter().take(12) {
            let _ = write!(s.out, " {label}={:.2}", ms(*t));
        }
        let _ = writeln!(s.out);
        if s.last_flush.elapsed() > Duration::from_millis(500) {
            s.last_flush = now;
            let _ = s.out.flush();
        }
    });
}
