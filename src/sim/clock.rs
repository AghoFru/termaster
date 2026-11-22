//! A monotonic clock shared between processes, for end-to-end timing across the harness,
//! the app, and the remote client.

use std::time::Instant;

// The clock `Instant` uses on each platform, so conversions are exact to the nanosecond.
// CLOCK_MONOTONIC on macOS only has microsecond resolution.
#[cfg(target_os = "macos")]
const CLOCK: libc::clockid_t = libc::CLOCK_UPTIME_RAW;
#[cfg(not(target_os = "macos"))]
const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC;

/// A monotonic clock in nanoseconds. All processes on one machine read the same clock.
pub fn mono_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes into the timespec we pass and reads nothing else.
    unsafe {
        libc::clock_gettime(CLOCK, &mut ts);
    }
    return ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64;
}

/// Maps `Instant`s of this process onto `mono_ns`, from one paired reading.
#[derive(Clone, Copy)]
pub struct ClockMap {
    instant: Instant,
    ns: u64,
}

impl ClockMap {
    pub fn now() -> Self {
        return Self {
            instant: Instant::now(),
            ns: mono_ns(),
        };
    }

    pub fn to_ns(
        &self,
        at: Instant,
    ) -> u64 {
        if at >= self.instant {
            return self.ns + (at - self.instant).as_nanos() as u64;
        }
        return self
            .ns
            .saturating_sub((self.instant - at).as_nanos() as u64);
    }

    /// The `Instant` of a `mono_ns` reading, clamped to now for readings in the future.
    pub fn to_instant(
        &self,
        ns: u64,
    ) -> Instant {
        if ns >= self.ns {
            return self.instant + std::time::Duration::from_nanos(ns - self.ns);
        }
        return self
            .instant
            .checked_sub(std::time::Duration::from_nanos(self.ns - ns))
            .unwrap_or(self.instant);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_round_trips_and_follows_the_clock() {
        let map = ClockMap::now();
        let later = Instant::now();
        let ns = map.to_ns(later);
        let back = map.to_instant(ns);
        let diff = if back > later {
            back - later
        } else {
            later - back
        };
        assert!(diff.as_micros() < 2);
        assert!(mono_ns() >= ns);
    }
}
