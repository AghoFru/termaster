use crate::geometry::FrameBuffer;
use crate::sim::cache::FrameCache;
use crate::sim::metrics::{Cause, FrameSource, InputRecord, PresentRecord, RunLog};
use crate::sim::plan::{
    Branch, Budget, MAX_BRANCHES, MAX_WORKERS, Phase, PlanLimits, Planner, admit, force_hit_rate,
};
use crate::sim::pool::{EngineMsg, InputEvent, Job, RenderDone, WorkerPool};
use crate::sim::predictor::{InputContext, OutcomeModel, Predictor};
use crate::sim::present::{Presenter, RateCounter};
use crate::sim::render::{RenderOutcome, Renderer, SceneStatic};
use crate::sim::state::{Action, FrameKey, WorldState};
use crate::sim::trace::Oracle;
use std::collections::VecDeque;
use std::fmt::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const PENDING_INPUTS: usize = 256;

/// Where branch probabilities come from.
pub enum ModelKind {
    Predictor,
    /// The true next input, read from the bench trace.
    Oracle(Arc<Oracle>),
    /// The oracle, with each true branch kept at a fixed rate and swapped for a wrong one
    /// otherwise. Used to measure the engine at a set hit rate.
    Forced {
        oracle: Arc<Oracle>,
        keep_permille: u32,
        seed: u64,
    },
}

pub struct SpecConfig {
    pub workers: usize,
    pub cache_frames: usize,
    pub tick: Duration,
    pub limits: PlanLimits,
    pub model: ModelKind,
    pub hud: bool,
    /// Tick 0 starts here. The bench replay uses the same instant.
    pub start: Instant,
    pub log_records: usize,
    pub initial: WorldState,
}

struct InflightJob {
    key: FrameKey,
    cancel: Arc<AtomicBool>,
    job_id: u64,
    submitted: Instant,
}

#[derive(Default)]
struct HudState {
    last_source: Option<FrameSource>,
    last_latency: Duration,
    hits: u32,
    presses: u32,
}

/// Renders likely next states on a worker pool and presents a finished frame the moment
/// the matching state becomes real. Frames are always matched on the full state.
pub struct SpecEngine<P: Presenter> {
    presenter: P,
    rx: Receiver<EngineMsg>,
    pool: WorkerPool,
    renderer: Renderer,
    cache: FrameCache,
    free: Vec<FrameBuffer>,
    inflight: Vec<InflightJob>,
    pending: VecDeque<InputEvent>,
    planner: Planner,
    branches: Vec<Branch>,
    admitted: Vec<usize>,
    predictor: Predictor,
    model: ModelKind,
    context: InputContext,
    state: WorldState,
    version: u64,
    window_tick: u64,
    window_action: Option<Action>,
    next_tick: Instant,
    tick: Duration,
    limits: PlanLimits,
    render_estimate: Duration,
    next_job_id: u64,
    never_cancel: AtomicBool,
    log: RunLog,
    rates: RateCounter,
    hud: HudState,
    hud_enabled: bool,
    hud_text: String,
    viewport: (u16, u16),
}

impl<P: Presenter> SpecEngine<P> {
    pub fn new(
        scene: Arc<SceneStatic>,
        mut presenter: P,
        rx: Receiver<EngineMsg>,
        results: std::sync::mpsc::SyncSender<EngineMsg>,
        config: SpecConfig,
    ) -> Self {
        let workers = config.workers.clamp(1, MAX_WORKERS);
        let (width, height) = presenter.viewport();
        // Every buffer the engine will ever use: the cache, two jobs per worker, one spare.
        let buffers = config.cache_frames + 2 * workers + 1;
        let free = (0..buffers)
            .map(|_| {
                let mut frame = FrameBuffer::new();
                frame.resize(width, height);
                frame
            })
            .collect();
        return Self {
            presenter,
            rx,
            pool: WorkerPool::new(scene.clone(), workers, results),
            renderer: Renderer::new(scene),
            cache: FrameCache::new(config.cache_frames),
            free,
            inflight: Vec::with_capacity(2 * workers),
            pending: VecDeque::with_capacity(PENDING_INPUTS),
            planner: Planner::new(),
            branches: Vec::with_capacity(MAX_BRANCHES),
            admitted: Vec::with_capacity(MAX_BRANCHES),
            predictor: Predictor::new(),
            model: config.model,
            context: InputContext::default(),
            state: config.initial,
            version: 0,
            window_tick: 0,
            window_action: None,
            next_tick: config.start + config.tick,
            tick: config.tick,
            limits: config.limits,
            render_estimate: Duration::from_millis(5),
            next_job_id: 0,
            never_cancel: AtomicBool::new(false),
            log: RunLog::with_capacity(config.log_records),
            rates: RateCounter::new(),
            hud: HudState::default(),
            hud_enabled: config.hud,
            hud_text: String::with_capacity(256),
            viewport: (width, height),
        };
    }

    /// Runs until `stop` is set or every sender is gone. Returns the log and the presenter.
    pub fn run(
        mut self,
        stop: &AtomicBool,
    ) -> std::io::Result<(RunLog, P)> {
        self.show(Cause::Tick)?;
        while !stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            if self.pending.is_empty() && now < self.next_tick {
                match self.rx.recv_timeout(self.next_tick - now) {
                    Ok(EngineMsg::Input(input)) => self.pending.push_back(input),
                    Ok(EngineMsg::Rendered(done)) => self.on_rendered(done),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            self.step()?;
        }
        return Ok(self.shutdown());
    }

    fn shutdown(self) -> (RunLog, P) {
        for job in &self.inflight {
            job.cancel.store(true, Ordering::Relaxed);
        }
        let Self {
            presenter,
            rx,
            pool,
            log,
            ..
        } = self;
        // Close the result channel first, so no worker blocks on a send while we join it.
        drop(rx);
        drop(pool);
        return (log, presenter);
    }

    /// Applies every due tick and every queued input in time order, then presents once.
    /// After a slow miss, this skips the states that are already old instead of rendering
    /// each of them in turn, as the plain engine does.
    fn step(&mut self) -> std::io::Result<()> {
        while self.pending.len() < PENDING_INPUTS {
            match self.rx.try_recv() {
                Ok(EngineMsg::Input(input)) => self.pending.push_back(input),
                Ok(EngineMsg::Rendered(done)) => self.on_rendered(done),
                Err(_) => break,
            }
        }
        let before = self.version;
        let mut ticked = false;
        let mut last_input = None;
        let now = Instant::now();
        loop {
            let input_first = self
                .pending
                .front()
                .is_some_and(|input| input.at < self.next_tick);
            if input_first || (self.next_tick > now && !self.pending.is_empty()) {
                let Some(input) = self.pending.pop_front() else {
                    break;
                };
                if self.apply_input(input) {
                    last_input = Some(input);
                }
            } else if self.next_tick <= now {
                self.advance_tick();
                ticked = true;
            } else {
                break;
            }
        }
        if self.version == before {
            if ticked || last_input.is_some() {
                self.replan();
            }
            return Ok(());
        }
        let cause = if last_input.is_some() {
            Cause::Input
        } else {
            Cause::Tick
        };
        let source = self.show(cause)?;
        if let Some(input) = last_input {
            self.hud.presses += 1;
            self.hud.hits += (source == FrameSource::Hit) as u32;
            self.hud.last_source = Some(source);
            self.hud.last_latency = input.at.elapsed();
        }
        return Ok(());
    }

    fn advance_tick(&mut self) {
        self.predictor.learn(&self.context, self.window_action);
        self.context.observe(self.window_action);
        self.window_action = None;
        self.window_tick += 1;
        self.next_tick += self.tick.max(Duration::from_micros(100));
        let next = self.state.tick();
        if next != self.state {
            self.state = next;
            self.version += 1;
        }
        self.rates.tick();
    }

    /// Applies one input and logs it. Returns true when the state changed.
    fn apply_input(
        &mut self,
        input: InputEvent,
    ) -> bool {
        if self.window_action.is_none() {
            self.window_action = Some(input.action);
        }
        let next = self.state.apply(input.action);
        if next == self.state {
            // Merged with "no input": the frame on screen is already correct.
            self.log.input(InputRecord {
                at: input.at,
                version: None,
            });
            return false;
        }
        self.state = next;
        self.version += 1;
        self.log.input(InputRecord {
            at: input.at,
            version: Some(self.version),
        });
        return true;
    }

    fn on_rendered(
        &mut self,
        done: Box<RenderDone>,
    ) {
        self.inflight.retain(|job| job.job_id != done.job_id);
        if done.outcome == RenderOutcome::Cancelled {
            self.free.push(done.frame);
            return;
        }
        // Exponential average; one slow frame moves the estimate by a fifth.
        self.render_estimate = (self.render_estimate * 4 + done.render_time) / 5;
        let done = *done;
        if let Some(old) = self.cache.insert(done.key, done.frame) {
            self.free.push(old);
        }
        // A lane is free again: give it the next admitted branch of the current plan.
        self.dispatch();
    }

    fn key(
        &self,
        state: WorldState,
    ) -> FrameKey {
        return FrameKey {
            state,
            width: self.viewport.0,
            height: self.viewport.1,
        };
    }

    fn live_inflight(
        &self,
        key: &FrameKey,
    ) -> bool {
        return self
            .inflight
            .iter()
            .any(|job| job.key == *key && !job.cancel.load(Ordering::Relaxed));
    }

    /// Presents the new state and plans from it. On a hit the frame goes out first. On a
    /// miss the plan goes out first, so workers render the next tick while this thread
    /// renders the current frame.
    fn show(
        &mut self,
        cause: Cause,
    ) -> std::io::Result<FrameSource> {
        self.viewport = self.presenter.viewport();
        let key = self.key(self.state);
        if self.cache.contains(&key) {
            let source = self.present(cause)?;
            self.replan();
            return Ok(source);
        }
        self.replan();
        return self.present(cause);
    }

    /// Shows the frame for the current state: a ready frame, a frame a worker is finishing,
    /// or a fresh render. The frame is always looked up by the full current key.
    fn present(
        &mut self,
        cause: Cause,
    ) -> std::io::Result<FrameSource> {
        self.viewport = self.presenter.viewport();
        let key = self.key(self.state);
        let mut source = FrameSource::Hit;
        if !self.cache.contains(&key) {
            source = FrameSource::InFlight;
            if !(self.live_inflight(&key) && self.wait_for(&key)) {
                source = FrameSource::Miss;
                self.render_inline(key);
            }
        }
        self.rates.frame();
        self.write_hud();
        let Some(frame) = self.cache.get(&key) else {
            return Err(std::io::Error::other("rendered frame left the cache"));
        };
        debug_assert_eq!(frame.size(), (key.width, key.height));
        let ready_at = Instant::now();
        self.presenter
            .present(&key, frame, &self.hud_text, self.version)?;
        self.log.present(PresentRecord {
            ready_at,
            at: Instant::now(),
            version: self.version,
            anim_tick: self.state.anim_tick,
            paused: self.state.paused,
            source,
            cause,
        });
        return Ok(source);
    }

    /// Waits for a worker that renders `key`. Inputs that arrive meanwhile are kept in order.
    fn wait_for(
        &mut self,
        key: &FrameKey,
    ) -> bool {
        while self.pending.len() < PENDING_INPUTS {
            match self.rx.recv() {
                Ok(EngineMsg::Input(input)) => self.pending.push_back(input),
                Ok(EngineMsg::Rendered(done)) => self.on_rendered(done),
                Err(_) => return false,
            }
            if self.cache.contains(key) {
                return true;
            }
            if !self.live_inflight(key) {
                return false;
            }
        }
        return false;
    }

    fn render_inline(
        &mut self,
        key: FrameKey,
    ) {
        let mut frame = self.take_buffer(|_| true).unwrap_or_else(FrameBuffer::new);
        let started = Instant::now();
        self.renderer.render(&key, &mut frame, &self.never_cancel);
        self.render_estimate = (self.render_estimate * 4 + started.elapsed()) / 5;
        if let Some(old) = self.cache.insert(key, frame) {
            self.free.push(old);
        }
    }

    fn take_buffer(
        &mut self,
        evictable: impl Fn(&FrameKey) -> bool,
    ) -> Option<FrameBuffer> {
        if let Some(frame) = self.free.pop() {
            return Some(frame);
        }
        let current = self.key(self.state);
        return self
            .cache
            .evict_oldest(|key| *key != current && evictable(key));
    }

    fn model(&self) -> &dyn OutcomeModel {
        return match &self.model {
            ModelKind::Predictor => &self.predictor,
            ModelKind::Oracle(oracle) => oracle.as_ref(),
            ModelKind::Forced { oracle, .. } => oracle.as_ref(),
        };
    }

    /// Rebuilds the branch list from the confirmed state, cancels work that is no longer
    /// on it, and fills free worker lanes in deadline order.
    fn replan(&mut self) {
        let phase = match self.window_action {
            Some(action) => Phase::Seen(action),
            None => Phase::Open,
        };
        let mut planner = std::mem::replace(&mut self.planner, Planner::new_empty());
        let planned = planner.plan(
            self.state,
            phase,
            self.context,
            self.window_tick,
            self.model(),
            self.limits,
        );
        self.branches.clear();
        self.branches.extend_from_slice(planned);
        self.planner = planner;
        if let ModelKind::Forced {
            keep_permille,
            seed,
            ..
        } = self.model
        {
            force_hit_rate(&mut self.branches, keep_permille, seed);
        }
        self.cancel_stale();
        // Touch from least to most urgent, so the most urgent frame is the newest in the LRU.
        for index in (0..self.branches.len()).rev() {
            let key = self.key(self.branches[index].state);
            self.cache.touch(&key);
        }
        self.dispatch();
    }

    fn cancel_stale(&mut self) {
        let current = self.key(self.state);
        for job in &self.inflight {
            let planned = self.branches.iter().any(|b| b.state == job.key.state);
            if !planned && job.key != current {
                job.cancel.store(true, Ordering::Relaxed);
            }
        }
    }

    fn lanes(&self) -> ([Duration; MAX_WORKERS], usize) {
        let workers = self.pool.workers();
        let mut lanes = [Duration::ZERO; MAX_WORKERS];
        for job in &self.inflight {
            if job.cancel.load(Ordering::Relaxed) {
                continue;
            }
            let left = self.render_estimate.saturating_sub(job.submitted.elapsed());
            let lane = (0..workers).min_by_key(|&l| lanes[l]).unwrap_or(0);
            lanes[lane] += left;
        }
        return (lanes, workers);
    }

    fn dispatch(&mut self) {
        let workers = self.pool.workers();
        let slots = (2 * workers).saturating_sub(self.inflight.len());
        if slots == 0 {
            return;
        }
        let now = Instant::now();
        let budget = Budget {
            to_first_deadline: self.next_tick.saturating_duration_since(now),
            tick: self.tick,
            render_estimate: self.render_estimate,
            max_jobs: slots,
        };
        let (lanes, lane_count) = self.lanes();
        let mut admitted = std::mem::take(&mut self.admitted);
        admit(
            &self.branches,
            budget,
            &lanes[..lane_count],
            |state| {
                let key = self.key(*state);
                self.cache.contains(&key) || self.live_inflight(&key)
            },
            &mut admitted,
        );
        for &index in &admitted {
            let key = self.key(self.branches[index].state);
            if self.live_inflight(&key) || !self.submit(key) {
                continue;
            }
        }
        self.admitted = admitted;
    }

    fn submit(
        &mut self,
        key: FrameKey,
    ) -> bool {
        let branches = &self.branches;
        let planned = |k: &FrameKey| branches.iter().any(|b| b.state == k.state);
        let current = self.key(self.state);
        let frame = match self.free.pop() {
            Some(frame) => frame,
            None => match self.cache.evict_oldest(|k| *k != current && !planned(k)) {
                Some(frame) => frame,
                None => return false,
            },
        };
        self.next_job_id += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        let job = Job {
            key,
            frame,
            cancel: cancel.clone(),
            job_id: self.next_job_id,
        };
        if let Err(frame) = self.pool.try_submit(job) {
            self.free.push(frame);
            return false;
        }
        self.inflight.push(InflightJob {
            key,
            cancel,
            job_id: self.next_job_id,
            submitted: Instant::now(),
        });
        return true;
    }

    fn write_hud(&mut self) {
        self.rates.write_lines(&mut self.hud_text);
        if !self.hud_enabled {
            return;
        }
        let last = match self.hud.last_source {
            Some(FrameSource::Hit) => "HIT",
            Some(FrameSource::InFlight) => "IN-FLIGHT",
            Some(FrameSource::Miss) => "MISS",
            _ => "-",
        };
        let share = if self.hud.presses == 0 {
            0.0
        } else {
            100.0 * self.hud.hits as f32 / self.hud.presses as f32
        };
        let _ = write!(
            self.hud_text,
            "\nPREDICT: last key {last} {:.1} ms | hits {share:.0}% of {} | \
             render {:.1} ms | cache {}/{} | jobs {}",
            self.hud.last_latency.as_secs_f64() * 1e3,
            self.hud.presses,
            self.render_estimate.as_secs_f64() * 1e3,
            self.cache.len(),
            self.cache.capacity(),
            self.inflight.len(),
        );
    }
}

#[cfg(test)]
#[path = "spec_tests.rs"]
mod tests;
