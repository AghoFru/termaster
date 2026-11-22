use super::*;
use crate::scene::spinning_donut_scene;
use crate::sim::metrics::summarize;
use crate::sim::pool::ENGINE_CHANNEL_CAPACITY;
use crate::sim::trace::{TraceEvent, replay};
use std::sync::mpsc::sync_channel;

/// Renders its own reference for every presented key and counts frames that differ.
struct CheckingPresenter {
    reference: Renderer,
    scratch: FrameBuffer,
    presented: u32,
    wrong: u32,
    last_key: Option<FrameKey>,
}

impl Presenter for CheckingPresenter {
    fn viewport(&mut self) -> (u16, u16) {
        return (48, 16);
    }

    fn present(
        &mut self,
        key: &FrameKey,
        frame: &FrameBuffer,
        _hud: &str,
        _version: u64,
    ) -> std::io::Result<()> {
        let never = AtomicBool::new(false);
        self.reference.render(key, &mut self.scratch, &never);
        self.presented += 1;
        self.wrong += (!frame.same_image(&self.scratch)) as u32;
        self.last_key = Some(*key);
        return Ok(());
    }
}

fn trace() -> Vec<TraceEvent> {
    let ms = Duration::from_millis;
    let mut events = Vec::new();
    for (i, action) in [
        Action::YawLeft,
        Action::YawLeft,
        Action::PitchUp,
        Action::PanRight,
    ]
    .into_iter()
    .enumerate()
    {
        events.push(TraceEvent {
            offset: ms(60 + 70 * i as u64),
            action,
        });
    }
    for i in 0..8 {
        events.push(TraceEvent {
            offset: ms(400 + 33 * i),
            action: Action::DollyIn,
        });
    }
    return events;
}

fn run_engine(model: impl FnOnce(&[TraceEvent]) -> ModelKind) -> (CheckingPresenter, RunLog) {
    let scene = SceneStatic::from_scene_file(&spinning_donut_scene()).unwrap();
    let trace = trace();
    let (tx, rx) = sync_channel(ENGINE_CHANNEL_CAPACITY);
    let start = Instant::now();
    let tick = Duration::from_millis(32);
    let presenter = CheckingPresenter {
        reference: Renderer::new(scene.clone()),
        scratch: FrameBuffer::new(),
        presented: 0,
        wrong: 0,
        last_key: None,
    };
    let config = SpecConfig {
        workers: 2,
        cache_frames: 6,
        tick,
        limits: PlanLimits {
            windows: 3,
            beam: 8,
            min_prob: 0.01,
        },
        model: model(&trace),
        hud: true,
        start,
        log_records: 4096,
        initial: WorldState::default(),
    };
    let engine = SpecEngine::new(scene, presenter, rx, tx.clone(), config);
    let stop = AtomicBool::new(false);
    let (log, presenter) = std::thread::scope(|scope| {
        let runner = scope.spawn(|| engine.run(&stop).unwrap());
        replay(&trace, start, &tx, &stop);
        std::thread::sleep(Duration::from_millis(200));
        stop.store(true, Ordering::Relaxed);
        return runner.join().unwrap();
    });
    return (presenter, log);
}

fn expected_camera() -> WorldState {
    let mut state = WorldState::default();
    for event in trace() {
        state = state.apply(event.action);
    }
    return state;
}

fn assert_never_wrong(
    presenter: &CheckingPresenter,
    log: &RunLog,
) {
    assert!(
        presenter.presented > 10,
        "too few frames: {}",
        presenter.presented
    );
    assert_eq!(
        presenter.wrong, 0,
        "a presented frame did not match its state"
    );
    let last = presenter.last_key.unwrap().state;
    let expected = expected_camera();
    assert_eq!(
        (
            last.yaw_steps,
            last.pitch_steps,
            last.dolly_steps,
            last.pan_steps
        ),
        (
            expected.yaw_steps,
            expected.pitch_steps,
            expected.dolly_steps,
            expected.pan_steps
        )
    );
    assert_eq!(summarize(log).key_presses, trace().len());
}

#[test]
fn never_shows_a_wrong_frame_with_the_predictor() {
    let (presenter, log) = run_engine(|_| ModelKind::Predictor);
    assert_never_wrong(&presenter, &log);
}

#[test]
fn never_shows_a_wrong_frame_when_every_guess_is_wrong() {
    let (presenter, log) = run_engine(|trace| ModelKind::Forced {
        oracle: Arc::new(Oracle::from_trace(trace, Duration::from_millis(32))),
        keep_permille: 0,
        seed: 3,
    });
    assert_never_wrong(&presenter, &log);
}

#[test]
fn perfect_predictor_hits_and_never_shows_a_wrong_frame() {
    let (presenter, log) = run_engine(|trace| {
        ModelKind::Oracle(Arc::new(Oracle::from_trace(
            trace,
            Duration::from_millis(32),
        )))
    });
    assert_never_wrong(&presenter, &log);
    let summary = summarize(&log);
    assert!(summary.tick_hits > 0, "{summary:?}");
    assert!(summary.hits > 0, "{summary:?}");
}

#[test]
fn queued_inputs_coalesce_into_one_present() {
    let scene = SceneStatic::from_scene_file(&spinning_donut_scene()).unwrap();
    let (tx, rx) = sync_channel(ENGINE_CHANNEL_CAPACITY);
    let presenter = CheckingPresenter {
        reference: Renderer::new(scene.clone()),
        scratch: FrameBuffer::new(),
        presented: 0,
        wrong: 0,
        last_key: None,
    };
    let start = Instant::now();
    let config = SpecConfig {
        workers: 1,
        cache_frames: 4,
        tick: Duration::from_millis(300),
        limits: PlanLimits {
            windows: 1,
            beam: 1,
            min_prob: 0.5,
        },
        model: ModelKind::Predictor,
        hud: false,
        start,
        log_records: 64,
        initial: WorldState::default(),
    };
    let engine = SpecEngine::new(scene, presenter, rx, tx.clone(), config);
    for _ in 0..6 {
        let input = InputEvent {
            action: Action::YawLeft,
            at: Instant::now(),
        };
        tx.send(EngineMsg::Input(input)).unwrap();
    }
    let stop = AtomicBool::new(false);
    let (log, presenter) = std::thread::scope(|scope| {
        let runner = scope.spawn(|| engine.run(&stop).unwrap());
        std::thread::sleep(Duration::from_millis(150));
        stop.store(true, Ordering::Relaxed);
        return runner.join().unwrap();
    });
    let input_presents = log
        .presents
        .iter()
        .filter(|p| p.cause == Cause::Input)
        .count();
    assert_eq!(input_presents, 1);
    assert_eq!(presenter.wrong, 0);
    assert_eq!(presenter.last_key.unwrap().state.yaw_steps, 72 - 6);
    let summary = summarize(&log);
    assert_eq!(summary.input_latency.count, 6);
}
