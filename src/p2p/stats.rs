//! Connection statistics for the in-game panel: latency from ping/pong,
//! lost pings, traffic rates, sync age. Updated from the socket threads and
//! the main thread; read with [super::net_stats].

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

static BYTES_IN: AtomicU64 = AtomicU64::new(0);
static BYTES_OUT: AtomicU64 = AtomicU64::new(0);
static MSGS_IN: AtomicU64 = AtomicU64::new(0);
static MSGS_OUT: AtomicU64 = AtomicU64::new(0);

/// Round-trip samples kept per connection (one ping a second).
const HISTORY: usize = 60;
/// A ping with no pong after this long counts as lost.
const LOST_AFTER_MS: f64 = 3000.0;

#[derive(Default)]
pub struct Link {
    pub rtts: VecDeque<f32>,
    /// Pings sent and not answered yet: number -> time sent.
    pending: HashMap<u64, f64>,
    pub sent: u64,
    pub lost: u64,
}

impl Link {
    pub fn last(&self) -> Option<f32> {
        self.rtts.back().copied()
    }
    pub fn avg(&self) -> Option<f32> {
        (!self.rtts.is_empty()).then(|| self.rtts.iter().sum::<f32>() / self.rtts.len() as f32)
    }
    /// Mean difference between consecutive samples.
    pub fn jitter(&self) -> Option<f32> {
        if self.rtts.len() < 2 {
            return None;
        }
        let d: f32 = self
            .rtts
            .iter()
            .zip(self.rtts.iter().skip(1))
            .map(|(a, b)| (a - b).abs())
            .sum();
        Some(d / (self.rtts.len() - 1) as f32)
    }
    pub fn loss_pct(&self) -> f32 {
        if self.sent == 0 {
            0.0
        } else {
            self.lost as f32 * 100.0 / self.sent as f32
        }
    }
}

pub static LINKS: Mutex<Option<HashMap<u32, Link>>> = Mutex::new(None);

pub fn sent(bytes: usize) {
    BYTES_OUT.fetch_add(bytes as u64, Ordering::Relaxed);
}
pub fn count_out() {
    MSGS_OUT.fetch_add(1, Ordering::Relaxed);
}
pub fn received(bytes: usize) {
    BYTES_IN.fetch_add(bytes as u64, Ordering::Relaxed);
    MSGS_IN.fetch_add(1, Ordering::Relaxed);
}

pub fn ping_sent(id: u32, n: u64, at: f64) {
    let mut links = LINKS.lock().unwrap();
    let link = links.get_or_insert_with(HashMap::new).entry(id).or_default();
    link.sent += 1;
    link.pending.insert(n, at);
    // Old unanswered pings are lost.
    let lost: Vec<u64> = link
        .pending
        .iter()
        .filter(|(_, &t)| at - t > LOST_AFTER_MS)
        .map(|(&k, _)| k)
        .collect();
    for k in lost {
        link.pending.remove(&k);
        link.lost += 1;
    }
}

pub fn pong(id: u32, n: u64, rtt_ms: f64) {
    let mut links = LINKS.lock().unwrap();
    let link = links.get_or_insert_with(HashMap::new).entry(id).or_default();
    if link.pending.remove(&n).is_none() {
        return; // already counted as lost
    }
    if link.rtts.len() == HISTORY {
        link.rtts.pop_front();
    }
    link.rtts.push_back(rtt_ms as f32);
    LAST_PING.store(rtt_ms.round().clamp(0.0, 1e6) as u32, Ordering::Relaxed);
}

/// Newest round trip on any link in ms (`u32::MAX` before the first one).
pub static LAST_PING: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);

pub fn forget(id: u32) {
    if let Some(l) = LINKS.lock().unwrap().as_mut() {
        l.remove(&id);
    }
}

/// Traffic totals: (bytes in, bytes out, messages in, messages out).
pub fn totals() -> (u64, u64, u64, u64) {
    (
        BYTES_IN.load(Ordering::Relaxed),
        BYTES_OUT.load(Ordering::Relaxed),
        MSGS_IN.load(Ordering::Relaxed),
        MSGS_OUT.load(Ordering::Relaxed),
    )
}

/// Per-second rates from totals sampled about once a second.
pub struct Rates {
    last: Option<(f64, (u64, u64, u64, u64))>,
    pub now: [f32; 4],
}

impl Rates {
    pub const fn new() -> Rates {
        Rates { last: None, now: [0.0; 4] }
    }
    pub fn sample(&mut self, at_ms: f64) {
        let t = totals();
        if let Some((then, old)) = self.last {
            let dt = ((at_ms - then) / 1000.0) as f32;
            if dt < 0.5 {
                return;
            }
            self.now = [
                (t.0 - old.0) as f32 / dt,
                (t.1 - old.1) as f32 / dt,
                (t.2 - old.2) as f32 / dt,
                (t.3 - old.3) as f32 / dt,
            ];
        }
        self.last = Some((at_ms, t));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_figures() {
        let mut l = Link::default();
        for (i, r) in [10.0f32, 20.0, 10.0].iter().enumerate() {
            l.sent += 1;
            l.pending.insert(i as u64, 0.0);
            l.pending.remove(&(i as u64));
            l.rtts.push_back(*r);
        }
        assert_eq!(l.avg(), Some(40.0 / 3.0));
        assert_eq!(l.jitter(), Some(10.0));
        l.sent += 1;
        l.lost += 1;
        assert_eq!(l.loss_pct(), 25.0);
    }
}
