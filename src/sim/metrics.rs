use std::time::{Duration, Instant};

/// How the engine got the frame it presented.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameSource {
    /// A finished speculative or cached frame was ready.
    Hit,
    /// A worker was rendering this exact state. The engine waited for it.
    InFlight,
    /// No frame existed. The engine rendered it on the spot.
    Miss,
    /// The plain engine rendered the latest state.
    Plain,
}

/// What made the state change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Input,
    Tick,
}

#[derive(Clone, Copy, Debug)]
pub struct PresentRecord {
    pub at: Instant,
    pub version: u64,
    pub source: FrameSource,
    pub cause: Cause,
}

#[derive(Clone, Copy, Debug)]
pub struct InputRecord {
    pub at: Instant,
    /// The state version that holds this input, or `None` when the input changed nothing.
    pub version: Option<u64>,
}

/// Bounded log of one run. Records past the capacity are counted, not stored.
pub struct RunLog {
    pub inputs: Vec<InputRecord>,
    pub presents: Vec<PresentRecord>,
    pub dropped_records: u64,
    pub total_presents: u64,
}

impl RunLog {
    pub fn with_capacity(records: usize) -> Self {
        return Self {
            inputs: Vec::with_capacity(records),
            presents: Vec::with_capacity(records),
            dropped_records: 0,
            total_presents: 0,
        };
    }

    pub fn input(
        &mut self,
        record: InputRecord,
    ) {
        if self.inputs.len() < self.inputs.capacity() {
            self.inputs.push(record);
        } else {
            self.dropped_records += 1;
        }
    }

    /// Logs a present. Re-presents of an unchanged version count but are not stored.
    pub fn present(
        &mut self,
        record: PresentRecord,
    ) {
        self.total_presents += 1;
        let repeat = self
            .presents
            .last()
            .is_some_and(|last| last.version >= record.version);
        if repeat {
            return;
        }
        if self.presents.len() < self.presents.capacity() {
            self.presents.push(record);
        } else {
            self.dropped_records += 1;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Percentiles {
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    pub count: usize,
}

impl Percentiles {
    pub fn from_durations(values: &mut [Duration]) -> Self {
        if values.is_empty() {
            return Self::default();
        }
        values.sort();
        let at = |q: f64| -> f64 {
            let index = ((values.len() - 1) as f64 * q).round() as usize;
            return values[index].as_secs_f64() * 1e3;
        };
        return Self {
            p50_ms: at(0.50),
            p95_ms: at(0.95),
            p99_ms: at(0.99),
            max_ms: at(1.0),
            count: values.len(),
        };
    }
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Summary {
    pub input_latency: Percentiles,
    pub frame_interval: Percentiles,
    pub key_presses: usize,
    pub noop_presses: usize,
    pub hits: usize,
    pub in_flight: usize,
    pub misses: usize,
    pub tick_hits: usize,
    pub tick_frames: usize,
    pub dropped_records: u64,
}

/// Latency is from key arrival to the first present of a version that includes the key.
pub fn summarize(log: &RunLog) -> Summary {
    let mut summary = Summary {
        dropped_records: log.dropped_records,
        ..Summary::default()
    };
    let mut latencies = Vec::with_capacity(log.inputs.len());
    for input in &log.inputs {
        summary.key_presses += 1;
        let Some(version) = input.version else {
            summary.noop_presses += 1;
            continue;
        };
        let first = log.presents.partition_point(|p| p.version < version);
        let Some(present) = log.presents.get(first) else {
            continue;
        };
        latencies.push(present.at.saturating_duration_since(input.at));
        if present.version != version || present.cause != Cause::Input {
            continue;
        }
        match present.source {
            FrameSource::Hit => summary.hits += 1,
            FrameSource::InFlight => summary.in_flight += 1,
            FrameSource::Miss => summary.misses += 1,
            FrameSource::Plain => {}
        }
    }
    summary.input_latency = Percentiles::from_durations(&mut latencies);

    let mut intervals: Vec<Duration> = log
        .presents
        .windows(2)
        .map(|pair| pair[1].at.saturating_duration_since(pair[0].at))
        .collect();
    summary.frame_interval = Percentiles::from_durations(&mut intervals);
    for present in log.presents.iter().filter(|p| p.cause == Cause::Tick) {
        summary.tick_frames += 1;
        if present.source == FrameSource::Hit {
            summary.tick_hits += 1;
        }
    }
    return summary;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latency_uses_first_present_that_contains_the_input() {
        let start = Instant::now();
        let ms = |v: u64| start + Duration::from_millis(v);
        let mut log = RunLog::with_capacity(8);
        log.input(InputRecord {
            at: ms(10),
            version: Some(2),
        });
        log.input(InputRecord {
            at: ms(11),
            version: None,
        });
        for (at, version) in [(0, 1), (15, 1), (30, 3)] {
            log.present(PresentRecord {
                at: ms(at),
                version,
                source: FrameSource::Plain,
                cause: Cause::Tick,
            });
        }
        let summary = summarize(&log);
        assert_eq!(summary.key_presses, 2);
        assert_eq!(summary.noop_presses, 1);
        assert_eq!(summary.input_latency.count, 1);
        assert!((summary.input_latency.p50_ms - 20.0).abs() < 1e-6);
        // The repeat of version 1 is not a new frame.
        assert_eq!(summary.frame_interval.count, 1);
        assert_eq!(log.total_presents, 3);
    }

    #[test]
    fn log_is_bounded() {
        let mut log = RunLog::with_capacity(2);
        for version in 0..10 {
            log.present(PresentRecord {
                at: Instant::now(),
                version,
                source: FrameSource::Hit,
                cause: Cause::Tick,
            });
        }
        assert_eq!(log.presents.len(), 2);
        assert_eq!(log.dropped_records, 8);
    }
}
