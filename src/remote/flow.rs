//! Pacing between the host and the link.
//!
//! `FlowControl` keeps the bytes in flight near what the path delivers. The client acks the
//! bytes it has read with every tick. A growing send-to-ack delay means the
//! bytes queue somewhere on the path (in ssh, in a socket buffer), and a queued speculative
//! frame arrives after the client has passed its state. So the limit shrinks when the delay
//! grows past the base round trip and grows slowly while it stays near it.
//!
//! `OutQueue` sends urgent messages (critical frames, checks, pongs) before speculative ones.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

const MIN_CAP_BYTES: f64 = 32.0 * 1024.0;
/// Ack delay over the base by more than this many ticks means a queue on the path.
const QUEUE_TICKS: u32 = 3;
const CUT: f64 = 0.5;
const GROW_SHARE: f64 = 0.25;
/// Start small and grow, so the first round trips do not fill a queue.
const START_CAP_BYTES: f64 = 256.0 * 1024.0;
const MAX_LOG: usize = 1 << 16;

/// What the writer has put on the link: cumulative bytes with the time of each write, and
/// the frame bytes still queued on the host. Acks count bytes, not frame ids, because the
/// writer sends urgent frames first and ids reach the client out of order.
pub struct LinkLog {
    inner: Mutex<LinkLogInner>,
}

struct LinkLogInner {
    written: u64,
    queued: u64,
    log: VecDeque<(u64, Instant)>,
    stale: Vec<crate::sim::state::WorldState>,
}

const MAX_STALE: usize = 4096;

impl LinkLog {
    pub fn new() -> Self {
        return Self {
            inner: Mutex::new(LinkLogInner {
                written: 0,
                queued: 0,
                log: VecDeque::new(),
                stale: Vec::new(),
            }),
        };
    }

    pub fn queued(
        &self,
        bytes: usize,
    ) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.queued += bytes as u64;
        }
    }

    pub fn dequeued(
        &self,
        bytes: usize,
    ) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.queued = inner.queued.saturating_sub(bytes as u64);
        }
    }

    /// The writer dropped a stale speculative frame for `state`.
    pub fn stale(
        &self,
        state: crate::sim::state::WorldState,
    ) {
        if let Ok(mut inner) = self.inner.lock()
            && inner.stale.len() < MAX_STALE
        {
            inner.stale.push(state);
        }
    }

    pub fn take_stale(&self) -> Vec<crate::sim::state::WorldState> {
        return self
            .inner
            .lock()
            .map(|mut inner| std::mem::take(&mut inner.stale))
            .unwrap_or_default();
    }

    /// Called by the writer after each message, with the bytes it wrote and the time the
    /// message entered the host's queue.
    pub fn written(
        &self,
        bytes: usize,
        now: Instant,
    ) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.written += bytes as u64;
            let total = inner.written;
            if inner.log.len() >= MAX_LOG {
                inner.log.pop_front();
            }
            inner.log.push_back((total, now));
        }
    }

    /// Drops the log up to `received` and returns the time the newest acked byte left, and
    /// the bytes not yet acked (queued on the host or on the path).
    fn ack(
        &self,
        received: u64,
    ) -> (Option<Instant>, u64) {
        let Ok(mut inner) = self.inner.lock() else {
            return (None, 0);
        };
        let mut newest = None;
        while let Some(&(total, at)) = inner.log.front() {
            if total > received {
                break;
            }
            inner.log.pop_front();
            newest = Some(at);
        }
        let in_flight = inner.queued + inner.written.saturating_sub(received);
        return (newest, in_flight);
    }
}

pub struct FlowControl {
    log: std::sync::Arc<LinkLog>,
    in_flight: u64,
    cap: f64,
    max_cap: f64,
    tick: Duration,
    base_delay: Option<Duration>,
    /// The limit changes at most once per base round trip, up or down. Acks come every
    /// tick, so a per-ack change would let growth outrun the cuts.
    last_change: Option<Instant>,
}

impl FlowControl {
    /// The base delay starts at the measured round trip plus one tick of ack cadence, not
    /// at the first ack: a queue built by the first burst would hide in that ack.
    pub fn new(
        log: std::sync::Arc<LinkLog>,
        rtt: Duration,
        tick: Duration,
        link_bytes_per_second: u64,
    ) -> Self {
        let window = (rtt + 4 * tick).as_secs_f64();
        let max_cap = (link_bytes_per_second as f64 * window).max(MIN_CAP_BYTES);
        return Self {
            log,
            in_flight: 0,
            cap: START_CAP_BYTES.min(max_cap).max(MIN_CAP_BYTES),
            max_cap,
            tick,
            base_delay: Some(rtt + tick),
            last_change: None,
        };
    }

    /// The client has read `received` bytes in total. Adjusts the limit from the delay of
    /// the newest byte this ack covers.
    pub fn on_ack(
        &mut self,
        received: u64,
        now: Instant,
    ) {
        let (written_at, in_flight) = self.log.ack(received);
        self.in_flight = in_flight;
        let Some(sent) = written_at else {
            return;
        };
        let delay = now.saturating_duration_since(sent);
        let base = self.base_delay.map_or(delay, |base| base.min(delay));
        self.base_delay = Some(base);
        let may_change = self.last_change.is_none_or(|at| now - at >= base);
        if !may_change {
            return;
        }
        if delay > base + self.tick * QUEUE_TICKS {
            self.cap = (self.cap * CUT).max(MIN_CAP_BYTES);
            self.last_change = Some(now);
        } else if delay <= base + self.tick {
            self.cap = (self.cap + self.cap * GROW_SHARE).min(self.max_cap);
            self.last_change = Some(now);
        }
    }

    /// Frame bytes queued since the last ack count as in flight at once.
    pub fn on_queued(
        &mut self,
        bytes: usize,
    ) {
        self.in_flight += bytes as u64;
    }

    /// Bytes that may still be sent now.
    pub fn room(&self) -> usize {
        return (self.cap as u64).saturating_sub(self.in_flight) as usize;
    }

    pub fn in_flight(&self) -> u64 {
        return self.in_flight;
    }

    pub fn cap(&self) -> f64 {
        return self.cap;
    }
}

/// Two bounded lanes for the writer thread. Urgent items always go first.
pub struct OutQueue<T> {
    lanes: Mutex<(VecDeque<T>, VecDeque<T>, bool)>,
    ready: Condvar,
    capacity: usize,
}

impl<T> OutQueue<T> {
    pub fn new(capacity: usize) -> Self {
        return Self {
            lanes: Mutex::new((VecDeque::new(), VecDeque::new(), false)),
            ready: Condvar::new(),
            capacity: capacity.max(1),
        };
    }

    /// Queues an item. A full lane refuses it (the caller drops a speculative frame), and
    /// an urgent item waits for room instead.
    pub fn push(
        &self,
        item: T,
        urgent: bool,
    ) -> bool {
        let Ok(mut lanes) = self.lanes.lock() else {
            return false;
        };
        loop {
            if lanes.2 {
                return false;
            }
            let lane = if urgent { &lanes.0 } else { &lanes.1 };
            if lane.len() < self.capacity {
                break;
            }
            if !urgent {
                return false;
            }
            let Ok(next) = self.ready.wait(lanes) else {
                return false;
            };
            lanes = next;
        }
        if urgent {
            lanes.0.push_back(item);
        } else {
            lanes.1.push_back(item);
        }
        drop(lanes);
        self.ready.notify_all();
        return true;
    }

    /// Blocks for the next item, urgent first. `None` once closed and empty.
    pub fn pop(&self) -> Option<T> {
        let mut lanes = self.lanes.lock().ok()?;
        loop {
            if let Some(item) = lanes.0.pop_front() {
                drop(lanes);
                self.ready.notify_all();
                return Some(item);
            }
            if let Some(item) = lanes.1.pop_front() {
                drop(lanes);
                self.ready.notify_all();
                return Some(item);
            }
            if lanes.2 {
                return None;
            }
            lanes = self.ready.wait(lanes).ok()?;
        }
    }

    pub fn close(&self) {
        if let Ok(mut lanes) = self.lanes.lock() {
            lanes.2 = true;
        }
        self.ready.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: Duration = Duration::from_millis(32);

    fn sent(
        log: &LinkLog,
        flow: &mut FlowControl,
        bytes: usize,
        at: Instant,
    ) -> u64 {
        log.queued(bytes);
        flow.on_queued(bytes);
        log.dequeued(bytes);
        log.written(bytes, at);
        return log.inner.lock().unwrap().written;
    }

    #[test]
    fn a_growing_ack_delay_cuts_the_limit_and_a_clear_path_grows_it() {
        let rtt = Duration::from_millis(100);
        let log = std::sync::Arc::new(LinkLog::new());
        let mut flow = FlowControl::new(log.clone(), rtt, TICK, 8 << 20);
        let start = Instant::now();
        let total = sent(&log, &mut flow, 10_000, start);
        assert_eq!(flow.in_flight(), 10_000);
        flow.on_ack(total, start + rtt);
        assert_eq!(flow.in_flight(), 0);
        let room = flow.room();
        let total = sent(&log, &mut flow, 10_000, start + rtt);
        flow.on_ack(total, start + rtt * 2);
        assert!(flow.room() > room, "a clear path grows the limit");
        let grown = flow.room();
        // Another clear ack within the same round trip changes nothing.
        let soon = start + rtt * 2 + Duration::from_millis(50);
        let total = sent(&log, &mut flow, 10_000, soon - rtt);
        flow.on_ack(total, soon);
        assert_eq!(flow.room(), grown);
        // Queued on the path: the ack comes 400 ms after the write.
        let total = sent(&log, &mut flow, 10_000, start + rtt * 3);
        flow.on_ack(total, start + rtt * 3 + Duration::from_millis(400));
        assert!(flow.room() < grown, "a queue cuts the limit");
        assert!(flow.room() as f64 >= MIN_CAP_BYTES);
    }

    #[test]
    fn a_queue_from_the_first_burst_is_seen() {
        // Every ack is 600 ms late on a 100 ms path: the base comes from the measured RTT.
        let rtt = Duration::from_millis(100);
        let log = std::sync::Arc::new(LinkLog::new());
        let mut flow = FlowControl::new(log.clone(), rtt, TICK, 8 << 20);
        let start = Instant::now();
        let before = flow.room();
        let total = sent(&log, &mut flow, 1000, start);
        flow.on_ack(total, start + Duration::from_millis(600));
        assert!(flow.room() < before);
    }

    #[test]
    fn queued_bytes_count_until_acked() {
        let log = std::sync::Arc::new(LinkLog::new());
        let mut flow = FlowControl::new(log.clone(), Duration::from_millis(50), TICK, 8 << 20);
        log.queued(5000);
        flow.on_queued(5000);
        flow.on_ack(0, Instant::now());
        assert_eq!(flow.in_flight(), 5000);
    }

    #[test]
    fn urgent_items_go_first_and_a_full_normal_lane_refuses() {
        let queue = OutQueue::new(2);
        assert!(queue.push(1, false));
        assert!(queue.push(2, false));
        assert!(!queue.push(3, false));
        assert!(queue.push(9, true));
        assert_eq!(queue.pop(), Some(9));
        assert_eq!(queue.pop(), Some(1));
        queue.close();
        assert_eq!(queue.pop(), Some(2));
        assert_eq!(queue.pop(), None);
        assert!(!queue.push(4, true));
    }
}
