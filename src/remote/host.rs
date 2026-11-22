//! `termaster serve`: the remote half. It follows the client's inputs window by window,
//! searches an outcome graph of the likely next states one round trip ahead, and streams
//! their frames. The frames the client needs after a miss have strict priority.

use crate::geometry::FrameBuffer;
use crate::remote::coverage::lead_windows;
use crate::remote::proto::{
    ClientMsg, HostMsg, SYNC_MARKER, encode_diff, frame_hash, read_msg, write_msg,
};
use crate::remote::store::FrameStore;
use crate::remote::timeline::HostTimeline;
use crate::remote::tree::{Candidate, MAX_CANDIDATES, OutcomeTree, TreeLimits};
use crate::sim::pool::{ENGINE_CHANNEL_CAPACITY, EngineMsg, Job, RenderDone, WorkerPool};
use crate::sim::predictor::OutcomeModel;
use crate::sim::render::{RenderOutcome, Renderer, SceneStatic};
use crate::sim::state::{FrameKey, WorldState};
use crate::sim::trace::{Oracle, load_trace};
use crate::sim::workload::workload;
use color_eyre::eyre::eyre;
use std::collections::HashSet;
use std::io::{BufWriter, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(32);
const OUTGOING_QUEUE: usize = 1024;
const STORE_FRAMES: usize = 8192;
const VERIFY_QUEUE: usize = 4;
/// Speculative frames the host may send per second, in KiB, unless `--link-kbps` says else.
const DEFAULT_LINK_KIB_PER_S: u64 = 6144;
/// Frames of the no-key continuation that a new real root puts on the critical lane.
const CRITICAL_FRAMES: u16 = 3;

enum HostEvent {
    Client(ClientMsg),
    Rendered(Box<RenderDone>),
    Closed,
}

struct Outgoing {
    msg: HostMsg,
    blob: Vec<u8>,
}

struct Inflight {
    key: FrameKey,
    cancel: Arc<AtomicBool>,
    job_id: u64,
    critical: bool,
    window: u16,
}

/// Runs the host on stdin and stdout until the client says goodbye or disconnects.
pub fn serve_main(args: &[String]) -> color_eyre::Result<()> {
    let number = |flag: &str, default: u64| {
        arg(args, flag)
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let workers = number("--workers", 6) as usize;
    let link_kib = number("--link-kbps", DEFAULT_LINK_KIB_PER_S).max(16);
    let (events_tx, events) = sync_channel::<HostEvent>(ENGINE_CHANNEL_CAPACITY);
    let reader_tx = events_tx.clone();
    std::thread::spawn(move || read_client(&reader_tx));
    let (out_tx, out_rx) = sync_channel::<Outgoing>(OUTGOING_QUEUE);
    let writer = std::thread::spawn(move || write_host(out_rx));

    let hello = wait_for_hello(&events, &out_tx)?;
    let mut host = Host::start(hello, workers, link_kib, events_tx, out_tx)?;
    host.run(&events)?;
    // Drop the event queue first: a worker blocked on a full result queue then fails its
    // send and ends, so dropping the pool can join it.
    drop(events);
    drop(host);
    let _ = writer.join();
    return Ok(());
}

fn arg(
    args: &[String],
    flag: &str,
) -> Option<String> {
    let index = args.iter().position(|a| a == flag)?;
    return args.get(index + 1).cloned();
}

fn read_client(events: &SyncSender<HostEvent>) {
    let mut stdin = std::io::stdin().lock();
    let mut buf = Vec::new();
    loop {
        match read_msg::<ClientMsg>(&mut stdin, &mut buf) {
            Ok(Some((msg, _, _))) => {
                if events.send(HostEvent::Client(msg)).is_err() {
                    return;
                }
            }
            _ => {
                let _ = events.send(HostEvent::Closed);
                return;
            }
        }
    }
}

fn write_host(out: Receiver<Outgoing>) {
    let mut stdout = BufWriter::new(std::io::stdout().lock());
    if stdout
        .write_all(SYNC_MARKER)
        .and_then(|()| stdout.flush())
        .is_err()
    {
        return;
    }
    for item in out {
        if write_msg(&mut stdout, &item.msg, &item.blob).is_err() {
            return;
        }
    }
    let _ = stdout.flush();
}

struct Hello {
    scene: String,
    width: u16,
    height: u16,
    rtt: Duration,
    model: String,
}

fn wait_for_hello(
    events: &Receiver<HostEvent>,
    out: &SyncSender<Outgoing>,
) -> color_eyre::Result<Hello> {
    // Bounded: a client sends a few pings and then its hello.
    for _ in 0..64 {
        match events.recv_timeout(Duration::from_secs(30)) {
            Ok(HostEvent::Client(ClientMsg::Ping { t_ns })) => {
                let msg = HostMsg::Pong { t_ns };
                out.send(Outgoing {
                    msg,
                    blob: Vec::new(),
                })?;
            }
            Ok(HostEvent::Client(ClientMsg::Hello {
                scene,
                width,
                height,
                rtt_us,
                model,
                ..
            })) => {
                return Ok(Hello {
                    scene,
                    width,
                    height,
                    rtt: Duration::from_micros(rtt_us),
                    model,
                });
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    return Err(eyre!("client did not say hello"));
}

fn forward_results(
    results: &Receiver<EngineMsg>,
    events: &SyncSender<HostEvent>,
) {
    for msg in results {
        if let EngineMsg::Rendered(done) = msg
            && events.send(HostEvent::Rendered(done)).is_err()
        {
            return;
        }
    }
}

/// Renders confirmed states on its own thread for the client's wrong-frame check, off the
/// critical path. When it falls behind, checks are skipped.
fn verify_loop(
    scene: Arc<SceneStatic>,
    jobs: Receiver<(u64, FrameKey)>,
    out: SyncSender<Outgoing>,
) {
    let mut renderer = Renderer::new(scene);
    let mut frame = FrameBuffer::new();
    let mut cells = Vec::new();
    let never = AtomicBool::new(false);
    for (window, key) in jobs {
        renderer.render(&key, &mut frame, &never);
        frame.write_cells(&mut cells);
        let msg = HostMsg::Truth {
            window,
            state: key.state,
            frame_hash: frame_hash(&cells),
        };
        let item = Outgoing {
            msg,
            blob: Vec::new(),
        };
        if out.send(item).is_err() {
            return;
        }
    }
}

/// Bytes per second as a token bucket. It holds at most two ticks of bytes, so a burst of
/// messages cannot open a larger budget, as a per-message reset did.
struct LinkBudget {
    bytes_per_second: u64,
    tokens: f64,
    refilled: Instant,
}

impl LinkBudget {
    fn new(bytes_per_second: u64) -> Self {
        return Self {
            bytes_per_second,
            tokens: 0.0,
            refilled: Instant::now(),
        };
    }

    fn cap(&self) -> f64 {
        return self.bytes_per_second as f64 * 2.0 * TICK.as_secs_f64();
    }

    fn available(
        &mut self,
        now: Instant,
    ) -> usize {
        let elapsed = now.saturating_duration_since(self.refilled).as_secs_f64();
        self.tokens = (self.tokens + elapsed * self.bytes_per_second as f64).min(self.cap());
        self.refilled = now;
        return self.tokens.max(0.0) as usize;
    }

    fn spend(
        &mut self,
        bytes: usize,
    ) {
        self.tokens -= bytes as f64;
    }
}

enum HostModel {
    Predictor,
    Oracle(Oracle),
}

struct Host {
    pool: WorkerPool,
    model: HostModel,
    timeline: HostTimeline,
    tree: OutcomeTree,
    candidates: Vec<Candidate>,
    next_candidate: usize,
    inflight: Vec<Inflight>,
    free: Vec<FrameBuffer>,
    sent: FrameStore,
    next_job: u64,
    next_frame: u32,
    width: u16,
    height: u16,
    rtt: Duration,
    render_estimate: Duration,
    frame_bytes_estimate: usize,
    /// Token bucket for speculative frame bytes, refilled by wall-clock time.
    link: LinkBudget,
    out: SyncSender<Outgoing>,
    verify: SyncSender<(u64, FrameKey)>,
    cells: Vec<u8>,
    blob: Vec<u8>,
}

impl Host {
    fn start(
        hello: Hello,
        workers: usize,
        link_kib: u64,
        events: SyncSender<HostEvent>,
        out: SyncSender<Outgoing>,
    ) -> color_eyre::Result<Host> {
        let loaded = workload(&hello.scene, "assets/magnolia.obj")?;
        let scene = SceneStatic::from_scene_file(&loaded.scene)?;
        let (results_tx, results) = sync_channel::<EngineMsg>(ENGINE_CHANNEL_CAPACITY);
        std::thread::spawn(move || forward_results(&results, &events));
        let (verify, verify_jobs) = sync_channel(VERIFY_QUEUE);
        let verify_out = out.clone();
        let verify_scene = scene.clone();
        std::thread::spawn(move || verify_loop(verify_scene, verify_jobs, verify_out));
        let pool = WorkerPool::new(scene, workers, results_tx);
        let model = match hello.model.strip_prefix("perfect:") {
            Some(path) => HostModel::Oracle(Oracle::from_trace(&load_trace(path.as_ref())?, TICK)),
            None => HostModel::Predictor,
        };
        // Two speculative jobs per worker, plus room for critical jobs at any time.
        let buffers = 4 * pool.workers() + 4;
        let cell_len = hello.width as usize * hello.height as usize * 2;
        let link = LinkBudget::new(link_kib * 1024);
        return Ok(Host {
            pool,
            model,
            timeline: HostTimeline::new(loaded.initial),
            tree: OutcomeTree::new(),
            candidates: Vec::with_capacity(MAX_CANDIDATES),
            next_candidate: 0,
            inflight: Vec::with_capacity(buffers),
            free: (0..buffers).map(|_| FrameBuffer::new()).collect(),
            sent: FrameStore::new(STORE_FRAMES, cell_len),
            next_job: 0,
            next_frame: 1,
            width: hello.width,
            height: hello.height,
            rtt: hello.rtt,
            render_estimate: Duration::from_millis(1),
            frame_bytes_estimate: 2048,
            link,
            out,
            verify,
            cells: Vec::new(),
            blob: Vec::new(),
        });
    }

    fn run(
        &mut self,
        events: &Receiver<HostEvent>,
    ) -> color_eyre::Result<()> {
        self.on_root_change();
        while let Ok(event) = events.recv() {
            match event {
                HostEvent::Client(ClientMsg::Ping { t_ns }) => {
                    self.send(HostMsg::Pong { t_ns }, Vec::new(), false);
                }
                HostEvent::Client(ClientMsg::Input { window, action }) => {
                    if self.timeline.on_input(window, action) {
                        self.on_root_change();
                    }
                }
                HostEvent::Client(ClientMsg::Close { window, .. }) => self.on_close(window),
                HostEvent::Client(ClientMsg::Bye) | HostEvent::Closed => break,
                HostEvent::Client(ClientMsg::Hello { .. }) => {}
                HostEvent::Rendered(done) => self.on_rendered(*done),
            }
        }
        for job in &self.inflight {
            job.cancel.store(true, Ordering::Relaxed);
        }
        return Ok(());
    }

    fn on_close(
        &mut self,
        window: u64,
    ) {
        self.timeline.on_close(window);
        let confirmed = self.timeline.confirmed();
        let key = self.key(confirmed);
        // Skipped when the checker is behind: a check must never delay a frame.
        let _ = self.verify.try_send((self.timeline.closed(), key));
        self.sent
            .prune_before(confirmed.anim_tick.saturating_sub(4), &[]);
        self.on_root_change();
    }

    fn key(
        &self,
        state: WorldState,
    ) -> FrameKey {
        return FrameKey {
            state,
            width: self.width,
            height: self.height,
        };
    }

    /// Windows between what the host knows and where the client is when a frame arrives.
    fn lead(&self) -> u16 {
        return lead_windows(self.rtt, self.render_estimate, TICK);
    }

    /// One frame costs a large share of the tick: search less deep.
    fn heavy(&self) -> bool {
        return self.render_estimate * 4 > TICK;
    }
}

impl Host {
    /// A new real root: replan, put the next no-key frames on the critical lane, and cancel
    /// speculative work that left the plan.
    fn on_root_change(&mut self) {
        let lead = self.lead();
        let earliest = lead.saturating_sub(1);
        let limits = TreeLimits {
            depth_windows: lead + if self.heavy() { 1 } else { 3 },
            min_window: earliest,
            max_visit: 8192,
            max_candidates: MAX_CANDIDATES,
            min_prob: 1e-6,
            key_floor: 0.05,
            second_key: 0.05,
        };
        let (root, phase) = self.timeline.root();
        let model: &dyn OutcomeModel = match &self.model {
            HostModel::Predictor => &self.timeline.predictor,
            HostModel::Oracle(oracle) => oracle,
        };
        let sent = &self.sent;
        let planned = self.tree.plan(
            root,
            phase,
            self.timeline.context,
            self.timeline.closed(),
            model,
            limits,
            |state| sent.contains_state(state),
        );
        self.candidates.clear();
        self.candidates
            .extend(planned.iter().filter(|c| c.window >= earliest).copied());
        self.next_candidate = 0;
        let wanted: HashSet<WorldState> = self.candidates.iter().map(|c| c.state).collect();
        for job in &self.inflight {
            if !job.critical && !wanted.contains(&job.key.state) {
                job.cancel.store(true, Ordering::Relaxed);
            }
        }
        self.submit_critical(root, earliest);
        self.dispatch();
    }

    /// The frames the client needs first: the most likely state of each of the first
    /// windows where a frame can still arrive in time (the no-key continuation when idle,
    /// the next repeat during a held key). They go to the critical lane.
    fn submit_critical(
        &mut self,
        root: WorldState,
        earliest: u16,
    ) {
        let mut state = root;
        for window in 1..earliest + CRITICAL_FRAMES {
            state = state.tick();
            if window < earliest {
                continue;
            }
            // Candidates are in probability order, so the first one of a window is the top.
            let top = self
                .candidates
                .iter()
                .find(|c| c.window == window)
                .map_or(state, |c| c.state);
            if self.known(&top) {
                continue;
            }
            self.preempt_one();
            let key = self.key(top);
            self.submit(key, true, window);
        }
    }

    fn known(
        &self,
        state: &WorldState,
    ) -> bool {
        return self.sent.contains_state(state)
            || self
                .inflight
                .iter()
                .any(|job| job.key.state == *state && !job.cancel.load(Ordering::Relaxed));
    }

    /// Frees a worker for a critical job: cancels the live speculative job with the latest
    /// deadline when every worker is busy. A worker sees the flag within 4096 triangles.
    fn preempt_one(&mut self) {
        let live: Vec<usize> = (0..self.inflight.len())
            .filter(|&i| {
                !self.inflight[i].critical && !self.inflight[i].cancel.load(Ordering::Relaxed)
            })
            .collect();
        if live.len() < self.pool.workers() {
            return;
        }
        if let Some(&latest) = live.iter().max_by_key(|&&i| self.inflight[i].window) {
            self.inflight[latest].cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Fills free lanes with the most likely unknown states, within the CPU and link budget,
    /// and submits each batch in deadline order.
    fn dispatch(&mut self) {
        let live = self
            .inflight
            .iter()
            .filter(|j| !j.critical && !j.cancel.load(Ordering::Relaxed))
            .count();
        let mut slots = (2 * self.pool.workers()).saturating_sub(live);
        let projected = live * self.frame_bytes_estimate;
        let link_room = self
            .link
            .available(Instant::now())
            .saturating_sub(projected);
        slots = slots.min(link_room / self.frame_bytes_estimate.max(1));
        let mut batch: Vec<Candidate> = Vec::with_capacity(slots);
        while batch.len() < slots && self.next_candidate < self.candidates.len() {
            let candidate = self.candidates[self.next_candidate];
            self.next_candidate += 1;
            if !self.known(&candidate.state) {
                batch.push(candidate);
            }
        }
        batch.sort_by_key(|c| c.window);
        for candidate in batch {
            let key = self.key(candidate.state);
            if !self.submit(key, false, candidate.window) {
                return;
            }
        }
    }

    fn submit(
        &mut self,
        key: FrameKey,
        critical: bool,
        window: u16,
    ) -> bool {
        let frame = self.free.pop().unwrap_or_else(FrameBuffer::new);
        self.next_job += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        let job = Job {
            key,
            frame,
            cancel: cancel.clone(),
            job_id: self.next_job,
        };
        let queued = if critical {
            self.pool.try_submit_critical(job)
        } else {
            self.pool.try_submit(job)
        };
        if let Err(frame) = queued {
            self.free.push(frame);
            return false;
        }
        self.inflight.push(Inflight {
            key,
            cancel,
            job_id: self.next_job,
            critical,
            window,
        });
        return true;
    }

    fn on_rendered(
        &mut self,
        done: RenderDone,
    ) {
        let Some(index) = self.inflight.iter().position(|j| j.job_id == done.job_id) else {
            self.free.push(done.frame);
            return;
        };
        self.inflight.swap_remove(index);
        if done.outcome == RenderOutcome::Done {
            self.render_estimate = (self.render_estimate * 7 + done.render_time) / 8;
            done.frame.write_cells(&mut self.cells);
            self.send_frame(done.key.state);
        }
        self.free.push(done.frame);
        self.dispatch();
    }

    /// Sends a self-contained frame: deflated cells, no base. A diff against the parent
    /// frame was no smaller after deflate, and a lost base cannot break it.
    fn send_frame(
        &mut self,
        state: WorldState,
    ) {
        if self.sent.contains_state(&state) {
            return;
        }
        encode_diff(None, &self.cells, &mut self.blob);
        let id = self.next_frame;
        let msg = HostMsg::Frame {
            id,
            state,
            base: None,
        };
        let bytes = self.blob.len();
        if self.send(msg, self.blob.clone(), true) {
            self.next_frame = self.next_frame.wrapping_add(1).max(1);
            self.link.spend(bytes);
            self.frame_bytes_estimate = (self.frame_bytes_estimate * 7 + bytes) / 8;
            let packed = Some(self.blob.clone());
            self.sent.insert_cells(id, state, &self.cells, packed, &[]);
        }
    }

    /// Queues a message. Frames are dropped when the link is backed up, other messages wait.
    fn send(
        &self,
        msg: HostMsg,
        blob: Vec<u8>,
        droppable: bool,
    ) -> bool {
        let item = Outgoing { msg, blob };
        if !droppable {
            return self.out.send(item).is_ok();
        }
        return match self.out.try_send(item) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => false,
        };
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;

    #[test]
    fn budget_refills_by_time_and_caps_at_two_ticks() {
        let mut link = LinkBudget::new(1000 * 1024);
        let start = link.refilled;
        assert_eq!(link.available(start), 0);
        let later = start + Duration::from_secs(10);
        let cap = link.available(later);
        assert_eq!(cap, (1000.0 * 1024.0 * 0.064) as usize);
        link.spend(cap);
        assert_eq!(link.available(later), 0);
        let tick_later = later + TICK;
        assert!(link.available(tick_later) <= cap / 2 + 1);
    }
}
