//! Joins the keys the harness typed with the app's run log and the frames seen on screen.

use crate::e2e::term::TermObservation;
use crate::sim::metrics::{Cause, FrameSource, Percentiles, RunLogJson};
use color_eyre::eyre::eyre;
use std::time::Duration;

/// Latency of the keys that changed the state, from the moment the harness wrote the key.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct EndToEnd {
    /// The app read the key from its terminal.
    pub arrived: Percentiles,
    /// The frame that holds the key is ready to present.
    pub ready: Percentiles,
    /// The app wrote and flushed that frame to its terminal.
    pub flushed: Percentiles,
    /// The terminal emulator parsed the frame onto its screen.
    pub drawn: Percentiles,
    pub keys: usize,
    pub noop_keys: usize,
    pub hits: usize,
    /// Changed-state keys whose frame never appeared on screen.
    pub never_drawn: usize,
    pub bytes_per_second: f64,
}

pub fn join(
    observation: &TermObservation,
    log: &RunLogJson,
    seconds: f64,
) -> color_eyre::Result<EndToEnd> {
    if log.inputs.len() != observation.key_ns.len() {
        return Err(eyre!(
            "the app logged {} keys, the harness typed {}",
            log.inputs.len(),
            observation.key_ns.len()
        ));
    }
    let mut presents = log.presents.clone();
    presents.sort_by_key(|p| p.version);
    let mut lists: [Vec<Duration>; 4] = Default::default();
    let mut out = EndToEnd {
        keys: log.inputs.len(),
        bytes_per_second: observation.bytes_read as f64 / seconds.max(1e-9),
        ..EndToEnd::default()
    };
    for (input, &key_ns) in log.inputs.iter().zip(&observation.key_ns) {
        let Some(version) = input.version else {
            out.noop_keys += 1;
            continue;
        };
        let since = |ns: u64| Duration::from_nanos(ns.saturating_sub(key_ns));
        lists[0].push(since(input.at_ns));
        let index = presents.partition_point(|p| p.version < version);
        if let Some(present) = presents.get(index) {
            lists[1].push(since(present.ready_ns));
            lists[2].push(since(present.flushed_ns));
            let own = present.version == version && present.cause == Cause::Input;
            if own && present.source == FrameSource::Hit {
                out.hits += 1;
            }
        }
        let frames = &observation.frames;
        match frames.get(frames.partition_point(|&(_, id)| id < version)) {
            Some(&(drawn_ns, _)) => lists[3].push(since(drawn_ns)),
            None => out.never_drawn += 1,
        }
    }
    let [arrived, ready, flushed, drawn] = lists;
    out.arrived = Percentiles::from_durations(&mut arrived.clone());
    out.ready = Percentiles::from_durations(&mut ready.clone());
    out.flushed = Percentiles::from_durations(&mut flushed.clone());
    out.drawn = Percentiles::from_durations(&mut drawn.clone());
    return Ok(out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::metrics::{InputJson, PresentJson};

    #[test]
    fn joins_keys_to_the_first_frame_that_holds_them() {
        let ms = |v: u64| v * 1_000_000;
        let observation = TermObservation {
            key_ns: vec![ms(10), ms(20)],
            frames: vec![(ms(5), 1), (ms(16), 2), (ms(40), 4)],
            bytes_read: 1000,
            exited: true,
        };
        let present = |version, ready, flushed| PresentJson {
            ready_ns: ms(ready),
            flushed_ns: ms(flushed),
            version,
            source: FrameSource::Hit,
            cause: Cause::Input,
        };
        let log = RunLogJson {
            inputs: vec![
                InputJson {
                    at_ns: ms(11),
                    version: Some(2),
                },
                InputJson {
                    at_ns: ms(21),
                    version: Some(3),
                },
            ],
            presents: vec![present(1, 4, 5), present(2, 12, 14), present(4, 30, 35)],
            dropped_records: 0,
        };
        let out = join(&observation, &log, 1.0).unwrap();
        // Key 1 (t=10): ready 12, flushed 14, drawn 16. Key 2 (t=20): version 3 was
        // skipped, so version 4 holds it: ready 30, flushed 35, drawn 40.
        assert_eq!(out.drawn.count, 2);
        assert!((out.drawn.max_ms - 20.0).abs() < 1e-6);
        assert!((out.ready.p50_ms - 2.0).abs() < 1e-6 || (out.ready.p50_ms - 10.0).abs() < 1e-6);
        assert_eq!(out.hits, 1);
        assert!((out.bytes_per_second - 1000.0).abs() < 1e-6);
    }

    #[test]
    fn mismatched_key_counts_fail() {
        let observation = TermObservation {
            key_ns: vec![1],
            ..TermObservation::default()
        };
        assert!(join(&observation, &RunLogJson::default(), 1.0).is_err());
    }
}
