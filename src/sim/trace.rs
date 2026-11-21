use crate::sim::pool::{EngineMsg, InputEvent};
use crate::sim::predictor::{InputContext, OUTCOMES, OutcomeModel, OutcomeProbs, outcome_index};
use crate::sim::rng::SplitMix;
use crate::sim::state::Action;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

/// Upper bound on trace length, so a long `--seconds` value cannot grow memory without limit.
pub const MAX_TRACE_EVENTS: usize = 200_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraceEvent {
    pub offset: Duration,
    pub action: Action,
}

/// A seeded trace that looks like a person at a terminal: idle gaps, short taps, and held
/// keys with a key-repeat delay of about 250 ms and a repeat rate of about 30 per second.
pub fn human_like_trace(
    seed: u64,
    length: Duration,
) -> Vec<TraceEvent> {
    let mut rng = SplitMix::new(seed);
    let mut events = Vec::new();
    let end = length.as_secs_f64();
    let mut t = 0.5;
    while t < end && events.len() < MAX_TRACE_EVENTS {
        let roll = rng.unit();
        if roll < 0.35 {
            t += rng.range(0.3, 2.0);
        } else if roll < 0.6 {
            let key = pick_key(&mut rng, true);
            let taps = 1 + (rng.next_u64() % 3) as usize;
            for _ in 0..taps {
                push(&mut events, t, key);
                t += rng.range(0.12, 0.35);
            }
        } else {
            let key = pick_key(&mut rng, false);
            t = hold(&mut events, &mut rng, t, key);
            if rng.unit() < 0.3 {
                t = hold(&mut events, &mut rng, t, opposite(key));
            }
        }
    }
    events.retain(|event| event.offset.as_secs_f64() < end);
    events.truncate(MAX_TRACE_EVENTS);
    return events;
}

fn push(
    events: &mut Vec<TraceEvent>,
    seconds: f64,
    action: Action,
) {
    if events.len() < MAX_TRACE_EVENTS {
        events.push(TraceEvent {
            offset: Duration::from_secs_f64(seconds),
            action,
        });
    }
}

fn hold(
    events: &mut Vec<TraceEvent>,
    rng: &mut SplitMix,
    start: f64,
    key: Action,
) -> f64 {
    let held = rng.range(0.3, 1.8);
    push(events, start, key);
    let mut repeat = start + rng.range(0.22, 0.30);
    while repeat < start + held {
        push(events, repeat, key);
        repeat += rng.range(0.030, 0.036);
    }
    return start + held + rng.range(0.05, 0.3);
}

fn pick_key(
    rng: &mut SplitMix,
    allow_pause: bool,
) -> Action {
    let roll = rng.unit();
    let flip = rng.unit() < 0.5;
    let pair = |a: Action, b: Action| if flip { a } else { b };
    return match roll {
        r if r < 0.40 => pair(Action::YawLeft, Action::YawRight),
        r if r < 0.60 => pair(Action::PitchUp, Action::PitchDown),
        r if r < 0.80 => pair(Action::DollyIn, Action::DollyOut),
        r if r < 0.95 || !allow_pause => pair(Action::PanLeft, Action::PanRight),
        _ => Action::TogglePause,
    };
}

fn opposite(action: Action) -> Action {
    return match action {
        Action::YawLeft => Action::YawRight,
        Action::YawRight => Action::YawLeft,
        Action::PitchUp => Action::PitchDown,
        Action::PitchDown => Action::PitchUp,
        Action::DollyIn => Action::DollyOut,
        Action::DollyOut => Action::DollyIn,
        Action::PanLeft => Action::PanRight,
        Action::PanRight => Action::PanLeft,
        Action::TogglePause => Action::TogglePause,
    };
}

/// Sends the trace in real time. Each event carries the instant it was actually sent.
pub fn replay(
    trace: &[TraceEvent],
    start: Instant,
    sender: &SyncSender<EngineMsg>,
    stop: &AtomicBool,
) {
    for event in trace {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let due = start + event.offset;
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
        }
        let input = InputEvent {
            action: event.action,
            at: Instant::now(),
        };
        if sender.send(EngineMsg::Input(input)).is_err() {
            return;
        }
    }
}

/// The perfect predictor: it reads the first key of each future tick window from the trace.
pub struct Oracle {
    window_outcomes: Vec<Option<Action>>,
}

impl Oracle {
    pub fn from_trace(
        trace: &[TraceEvent],
        tick: Duration,
    ) -> Self {
        let tick_ns = tick.as_nanos().max(1);
        let windows = trace
            .last()
            .map(|event| (event.offset.as_nanos() / tick_ns) as usize + 1)
            .unwrap_or(0);
        let mut window_outcomes = vec![None; windows];
        for event in trace {
            let window = (event.offset.as_nanos() / tick_ns) as usize;
            if window_outcomes[window].is_none() {
                window_outcomes[window] = Some(event.action);
            }
        }
        return Self { window_outcomes };
    }
}

impl OutcomeModel for Oracle {
    fn outcome_probs(
        &self,
        _context: &InputContext,
        window_tick: u64,
    ) -> OutcomeProbs {
        let outcome = self
            .window_outcomes
            .get(window_tick as usize)
            .copied()
            .flatten();
        let mut probs = [0.0; OUTCOMES];
        probs[outcome_index(outcome)] = 1.0;
        return probs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_is_sorted_bounded_and_reproducible() {
        let length = Duration::from_secs(30);
        let trace = human_like_trace(11, length);
        assert!(!trace.is_empty());
        assert!(
            trace
                .windows(2)
                .all(|pair| pair[0].offset <= pair[1].offset)
        );
        assert!(trace.iter().all(|event| event.offset < length));
        assert_eq!(trace, human_like_trace(11, length));
        assert_ne!(trace, human_like_trace(12, length));
    }

    #[test]
    fn oracle_reports_the_first_key_of_each_window() {
        let tick = Duration::from_millis(32);
        let trace = [
            TraceEvent {
                offset: Duration::from_millis(40),
                action: Action::YawLeft,
            },
            TraceEvent {
                offset: Duration::from_millis(50),
                action: Action::PanLeft,
            },
        ];
        let oracle = Oracle::from_trace(&trace, tick);
        let context = InputContext::default();
        assert_eq!(oracle.outcome_probs(&context, 0)[0], 1.0);
        assert_eq!(
            oracle.outcome_probs(&context, 1)[outcome_index(Some(Action::YawLeft))],
            1.0
        );
        assert_eq!(oracle.outcome_probs(&context, 9)[0], 1.0);
    }
}
