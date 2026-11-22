//! Offline model of the remote loop: which key states would the client find in time?
//!
//! It replays a trace against `HostTimeline` and `OutcomeTree` with a one-way delay, a render
//! time, and a render budget per tick. It ignores bandwidth and CPU noise. Use it to tune the
//! planner and as a regression test. The live numbers come from `bench-remote`.

use crate::remote::timeline::HostTimeline;
use crate::remote::tree::{OutcomeTree, TreeLimits};
use crate::sim::state::WorldState;
use crate::sim::trace::TraceEvent;
use std::collections::HashMap;
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub struct CoverageConfig {
    pub tick: Duration,
    pub rtt: Duration,
    pub render: Duration,
    pub workers: usize,
    /// Frames the host can render per tick for speculation.
    pub frames_per_tick: usize,
    pub limits: TreeLimits,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Coverage {
    /// Keys that changed the state.
    pub keys: usize,
    pub hits: usize,
    /// Keys less than one round trip after the previous key.
    pub nested: usize,
    pub nested_hits: usize,
    /// Missed keys whose state was rendered, but too late.
    pub late: usize,
    pub frames: usize,
}

impl Coverage {
    pub fn hit_share(&self) -> f64 {
        return self.hits as f64 / self.keys.max(1) as f64;
    }
}

enum HostEvent {
    Input { window: u64, action_index: usize },
    Close { window: u64 },
}

/// Windows between what the host knows and where the client is when a frame arrives.
pub fn lead_windows(
    rtt: Duration,
    render: Duration,
    tick: Duration,
) -> u16 {
    let ahead = (rtt + render + tick).as_secs_f64() / tick.as_secs_f64();
    return ahead.ceil() as u16;
}

pub fn simulate(
    initial: WorldState,
    trace: &[TraceEvent],
    length: Duration,
    config: &CoverageConfig,
) -> Coverage {
    let tick_s = config.tick.as_secs_f64();
    let one_way = config.rtt.as_secs_f64() / 2.0;
    let windows = (length.as_secs_f64() / tick_s) as u64;
    let mut events: Vec<(f64, HostEvent)> = Vec::with_capacity(trace.len() + windows as usize);
    for (index, key) in trace.iter().enumerate() {
        let t = key.offset.as_secs_f64();
        let window = (t / tick_s) as u64;
        events.push((
            t + one_way,
            HostEvent::Input {
                window,
                action_index: index,
            },
        ));
    }
    for window in 0..windows {
        let t = (window + 1) as f64 * tick_s;
        events.push((t + one_way, HostEvent::Close { window }));
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut timeline = HostTimeline::new(initial);
    let mut tree = OutcomeTree::new();
    let mut available: HashMap<WorldState, f64> = HashMap::new();
    let lead = lead_windows(config.rtt, config.render, config.tick);
    let earliest = lead.saturating_sub(1);
    let limits = TreeLimits {
        min_window: earliest,
        ..config.limits
    };
    let render_s = config.render.as_secs_f64();
    let mut slots = 0usize;
    // Each worker's free time. The host refills a lane whenever a render ends, so a lane
    // takes up to one tick of work per event.
    let mut lanes = vec![0.0f64; config.workers.max(1)];
    for (at, event) in &events {
        match *event {
            HostEvent::Input {
                window,
                action_index,
            } => {
                timeline.on_input(window, trace[action_index].action);
                // A new real root: the frames it needs first may preempt speculation.
                slots = slots.max(config.workers);
            }
            HostEvent::Close { window } => {
                timeline.on_close(window);
                slots = (slots + config.frames_per_tick).min(2 * config.frames_per_tick);
            }
        }
        let (root, phase) = timeline.root();
        let candidates = tree.plan(
            root,
            phase,
            timeline.context,
            timeline.closed(),
            &timeline.predictor,
            limits,
            |state| available.contains_key(state),
        );
        for candidate in candidates.iter().filter(|c| c.window >= earliest) {
            if slots == 0 {
                break;
            }
            let lane = (0..lanes.len())
                .min_by(|&a, &b| lanes[a].total_cmp(&lanes[b]))
                .unwrap_or(0);
            let start = lanes[lane].max(*at);
            if start > at + tick_s {
                break;
            }
            slots -= 1;
            lanes[lane] = start + render_s;
            available.insert(candidate.state, lanes[lane] + one_way);
        }
    }
    return score(initial, trace, config, &available);
}

fn score(
    initial: WorldState,
    trace: &[TraceEvent],
    config: &CoverageConfig,
    available: &HashMap<WorldState, f64>,
) -> Coverage {
    let tick_s = config.tick.as_secs_f64();
    let mut out = Coverage {
        frames: available.len(),
        ..Coverage::default()
    };
    let mut state = initial;
    let mut window = 0u64;
    let mut last_key: Option<f64> = None;
    for key in trace {
        let t = key.offset.as_secs_f64();
        while ((window + 1) as f64 * tick_s) <= t {
            state = state.tick();
            window += 1;
        }
        let next = state.apply(key.action);
        if next == state {
            continue;
        }
        state = next;
        out.keys += 1;
        let nested = last_key.is_some_and(|prev| t - prev < config.rtt.as_secs_f64());
        let ready = available.get(&state).copied();
        let hit = ready.is_some_and(|ready| ready <= t);
        out.hits += hit as usize;
        out.late += (ready.is_some() && !hit) as usize;
        out.nested += nested as usize;
        out.nested_hits += (nested && hit) as usize;
        last_key = Some(t);
    }
    return out;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::player::{snake_player_trace, snake_start_state};

    fn config(
        rtt_ms: u64,
        frames_per_tick: usize,
    ) -> CoverageConfig {
        return CoverageConfig {
            tick: Duration::from_millis(32),
            rtt: Duration::from_millis(rtt_ms),
            render: Duration::from_micros(200),
            workers: 6,
            frames_per_tick,
            limits: TreeLimits {
                min_window: 0,
                depth_windows: lead_windows(
                    Duration::from_millis(rtt_ms),
                    Duration::from_micros(200),
                    Duration::from_millis(32),
                ) + 3,
                max_visit: 8192,
                max_candidates: 512,
                min_prob: 1e-6,
                key_floor: 0.05,
                second_key: 0.05,
            },
        };
    }

    #[test]
    fn nested_tree_covers_the_snake_at_high_rtt() {
        let tick = Duration::from_millis(32);
        let length = Duration::from_secs(20);
        let trace = snake_player_trace(1, length, tick);
        let coverage = simulate(snake_start_state(), &trace, length, &config(250, 48));
        assert!(coverage.keys > 40);
        assert!(
            coverage.hit_share() > 0.8,
            "hit share {:.2}, nested {}/{}",
            coverage.hit_share(),
            coverage.nested_hits,
            coverage.nested
        );
    }

    #[test]
    #[ignore = "tuning grid, run with --ignored --nocapture"]
    fn tuning_grid_camera() {
        use crate::sim::state::WorldState;
        use crate::sim::trace::human_like_trace;
        let length = Duration::from_secs(60);
        let trace = human_like_trace(1, length);
        for rtt in [50, 100, 250] {
            for budget in [4, 8, 16, 48, 128] {
                let mut cfg = config(rtt, budget);
                cfg.render = Duration::from_millis(20);
                cfg.limits.depth_windows = lead_windows(cfg.rtt, cfg.render, cfg.tick) + 1;
                let c = simulate(WorldState::default(), &trace, length, &cfg);
                eprintln!(
                    "camera rtt {rtt} budget {budget}: hits {:.2} late {} of {} nested {}/{} frames {}",
                    c.hit_share(),
                    c.late,
                    c.keys,
                    c.nested_hits,
                    c.nested,
                    c.frames
                );
            }
        }
    }

    #[test]
    #[ignore = "tuning grid, run with --ignored --nocapture"]
    fn tuning_grid() {
        let tick = Duration::from_millis(32);
        let length = Duration::from_secs(60);
        let trace = snake_player_trace(1, length, tick);
        for rtt in [50, 100, 250, 500] {
            for budget in [2, 6, 12, 24, 48, 96] {
                let c = simulate(snake_start_state(), &trace, length, &config(rtt, budget));
                eprintln!(
                    "rtt {rtt} budget {budget}: hits {:.2} nested {}/{} frames {}",
                    c.hit_share(),
                    c.nested_hits,
                    c.nested,
                    c.frames
                );
            }
        }
    }
}

#[cfg(test)]
mod diff_size {
    use crate::game::player::snake_start_state;
    use crate::geometry::FrameBuffer;
    use crate::remote::proto::encode_diff;
    use crate::sim::render::{Renderer, SceneStatic};
    use crate::sim::state::{Action, FrameKey, WorldState};
    use crate::sim::workload::workload;
    use std::sync::atomic::AtomicBool;

    fn cells(
        renderer: &mut Renderer,
        state: WorldState,
    ) -> Vec<u8> {
        let mut frame = FrameBuffer::new();
        let key = FrameKey {
            state,
            width: 200,
            height: 56,
        };
        renderer.render(&key, &mut frame, &AtomicBool::new(false));
        let mut out = Vec::new();
        frame.write_cells(&mut out);
        return out;
    }

    #[test]
    #[ignore = "measurement, run with --ignored --nocapture"]
    fn parent_diff_sizes() {
        for name in ["snake", "torus-field-large"] {
            let loaded = workload(name, "assets/magnolia.obj").unwrap();
            let scene = SceneStatic::from_scene_file(&loaded.scene).unwrap();
            let mut renderer = Renderer::new(scene);
            let start = if name == "snake" {
                snake_start_state()
            } else {
                loaded.initial
            };
            let (mut tick_diff, mut key_diff, mut full) = (0usize, 0usize, 0usize);
            let mut far = 0usize;
            let base_state = start;
            let base_cells = cells(&mut renderer, base_state);
            let mut state = start;
            let mut buf = Vec::new();
            for _ in 0..30 {
                let now = cells(&mut renderer, state);
                let next_state = state.tick();
                let next = cells(&mut renderer, next_state);
                encode_diff(Some(&now), &next, &mut buf);
                tick_diff += buf.len();
                let action = if name == "snake" {
                    Action::TurnLeft
                } else {
                    Action::YawLeft
                };
                let keyed = cells(&mut renderer, state.apply(action));
                encode_diff(Some(&now), &keyed, &mut buf);
                key_diff += buf.len();
                encode_diff(None, &next, &mut buf);
                full += buf.len();
                encode_diff(Some(&base_cells), &next, &mut buf);
                far += buf.len();
                state = next_state;
            }
            eprintln!(
                "{name}: tick diff {} B, key diff {} B, full {} B, vs tick 0 {} B, raw {} B",
                tick_diff / 30,
                key_diff / 30,
                full / 30,
                far / 30,
                200 * 56 * 2
            );
        }
    }
}
