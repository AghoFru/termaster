use crate::geometry::FrameBuffer;
use crate::sim::metrics::{Cause, FrameSource, InputRecord, PresentRecord, RunLog};
use crate::sim::pool::EngineMsg;
use crate::sim::present::{Presenter, RateCounter};
use crate::sim::render::{Renderer, SceneStatic};
use crate::sim::state::{FrameKey, WorldState};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// How the plain render thread picks its next frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlainLoop {
    /// Renders again at once, also when the state did not change. This is the original loop.
    Spin,
    /// Sleeps until the state changes, then renders the newest state.
    OnChange,
}

pub struct PlainConfig {
    pub tick: Duration,
    pub render_loop: PlainLoop,
    pub start: Instant,
    pub log_records: usize,
    pub initial: WorldState,
}

#[derive(Clone, Copy)]
struct Published {
    state: WorldState,
    version: u64,
    cause: Cause,
}

struct Shared {
    latest: Mutex<Published>,
    changed: Condvar,
    ticks_per_second: AtomicU32,
}

/// The engine without prediction: one thread applies inputs and ticks, one thread renders
/// the newest state. Inputs change the state the moment they arrive, as in `SpecEngine`.
pub fn run_plain<P: Presenter + Send>(
    scene: Arc<SceneStatic>,
    presenter: P,
    rx: Receiver<EngineMsg>,
    config: PlainConfig,
    stop: &AtomicBool,
) -> std::io::Result<(RunLog, P)> {
    let shared = Shared {
        latest: Mutex::new(Published {
            state: config.initial,
            version: 0,
            cause: Cause::Tick,
        }),
        changed: Condvar::new(),
        ticks_per_second: AtomicU32::new(0),
    };
    let records = config.log_records;
    let render_loop = config.render_loop;
    return std::thread::scope(|scope| {
        let render =
            scope.spawn(|| render_thread(scene, presenter, &shared, render_loop, records, stop));
        let mut log = state_thread(&rx, &shared, &config, stop);
        stop.store(true, Ordering::Relaxed);
        shared.changed.notify_all();
        let (render_log, presenter) = render
            .join()
            .map_err(|_| std::io::Error::other("plain render thread panicked"))??;
        log.presents = render_log.presents;
        log.total_presents = render_log.total_presents;
        log.dropped_records += render_log.dropped_records;
        return Ok((log, presenter));
    });
}

fn state_thread(
    rx: &Receiver<EngineMsg>,
    shared: &Shared,
    config: &PlainConfig,
    stop: &AtomicBool,
) -> RunLog {
    let mut log = RunLog::with_capacity(config.log_records);
    let mut state = config.initial;
    let mut version = 0;
    let mut next_tick = config.start + config.tick;
    let mut rates = RateCounter::new();
    while !stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        let mut changed = None;
        if now >= next_tick {
            let before = state;
            while next_tick <= now {
                state = state.tick();
                next_tick += config.tick.max(Duration::from_micros(100));
                rates.tick();
            }
            shared.ticks_per_second.store(rates.tps, Ordering::Relaxed);
            if state != before {
                changed = Some(Cause::Tick);
            }
        } else {
            match rx.recv_timeout(next_tick - now) {
                Ok(EngineMsg::Input(input)) => {
                    let next = state.apply(input.action);
                    let input_version = (next != state).then_some(version + 1);
                    log.input(InputRecord {
                        at: input.at,
                        version: input_version,
                    });
                    if next != state {
                        state = next;
                        changed = Some(Cause::Input);
                    }
                }
                Ok(EngineMsg::Rendered(_)) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        if let Some(cause) = changed {
            version += 1;
            publish(shared, state, version, cause);
        }
    }
    return log;
}

fn publish(
    shared: &Shared,
    state: WorldState,
    version: u64,
    cause: Cause,
) {
    if let Ok(mut latest) = shared.latest.lock() {
        *latest = Published {
            state,
            version,
            cause,
        };
    }
    shared.changed.notify_one();
}

fn render_thread<P: Presenter>(
    scene: Arc<SceneStatic>,
    mut presenter: P,
    shared: &Shared,
    render_loop: PlainLoop,
    records: usize,
    stop: &AtomicBool,
) -> std::io::Result<(RunLog, P)> {
    let mut renderer = Renderer::new(scene);
    let mut frame = FrameBuffer::new();
    let mut log = RunLog::with_capacity(records);
    let mut rates = RateCounter::new();
    let mut hud = String::with_capacity(64);
    let never_cancel = AtomicBool::new(false);
    let mut shown: Option<u64> = None;
    while !stop.load(Ordering::Relaxed) {
        let Some(published) = next_state(shared, render_loop, shown, stop) else {
            break;
        };
        let (width, height) = presenter.viewport();
        let key = FrameKey {
            state: published.state,
            width,
            height,
        };
        renderer.render(&key, &mut frame, &never_cancel);
        rates.frame();
        rates.tps = shared.ticks_per_second.load(Ordering::Relaxed);
        rates.write_lines(&mut hud);
        let ready_at = Instant::now();
        presenter.present(&key, &frame, &hud, published.version)?;
        log.present(PresentRecord {
            ready_at,
            at: Instant::now(),
            version: published.version,
            anim_tick: published.state.anim_tick,
            paused: published.state.paused,
            source: FrameSource::Plain,
            cause: published.cause,
        });
        shown = Some(published.version);
    }
    return Ok((log, presenter));
}

fn next_state(
    shared: &Shared,
    render_loop: PlainLoop,
    shown: Option<u64>,
    stop: &AtomicBool,
) -> Option<Published> {
    let mut latest = shared.latest.lock().ok()?;
    if render_loop == PlainLoop::Spin {
        return Some(*latest);
    }
    while Some(latest.version) == shown {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        // The timeout only bounds how long a stop request can go unseen.
        latest = shared
            .changed
            .wait_timeout(latest, Duration::from_millis(50))
            .ok()?
            .0;
    }
    return Some(*latest);
}
