//! `termaster serve`: the remote half. It follows the client's inputs window by window,
//! renders the likely next states one round trip ahead, and streams them as cell diffs.

use crate::geometry::FrameBuffer;
use crate::remote::proto::{
    ClientMsg, HostMsg, SYNC_MARKER, encode_diff, frame_hash, read_msg, write_msg,
};
use crate::remote::store::FrameStore;
use crate::sim::plan::{Branch, MAX_BRANCHES, MAX_WINDOWS, Phase, PlanLimits, Planner};
use crate::sim::pool::{ENGINE_CHANNEL_CAPACITY, EngineMsg, Job, RenderDone, WorkerPool};
use crate::sim::predictor::{InputContext, OutcomeModel, Predictor};
use crate::sim::render::{RenderOutcome, SceneStatic};
use crate::sim::state::{Action, FrameKey, WorldState};
use crate::sim::trace::{Oracle, load_trace};
use crate::sim::workload::workload;
use color_eyre::eyre::eyre;
use std::collections::BTreeMap;
use std::io::{BufWriter, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::time::Duration;

const TICK: Duration = Duration::from_millis(32);
const OUTGOING_QUEUE: usize = 256;
const MAX_OPEN_INPUTS: usize = 4096;
const STORE_FRAMES: usize = 96;

enum HostEvent {
    Client(ClientMsg),
    Rendered(Box<RenderDone>),
    Closed,
}

struct Outgoing {
    msg: HostMsg,
    blob: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Speculative,
    Truth { window: u64 },
}

struct Inflight {
    key: FrameKey,
    cancel: Arc<AtomicBool>,
    job_id: u64,
    purpose: Purpose,
}

/// Runs the host on stdin and stdout until the client says goodbye or disconnects.
pub fn serve_main(args: &[String]) -> color_eyre::Result<()> {
    let workers = arg(args, "--workers")
        .and_then(|v| v.parse().ok())
        .unwrap_or(6usize);
    let (events_tx, events) = sync_channel::<HostEvent>(ENGINE_CHANNEL_CAPACITY);
    let reader_tx = events_tx.clone();
    std::thread::spawn(move || read_client(&reader_tx));
    let (out_tx, out_rx) = sync_channel::<Outgoing>(OUTGOING_QUEUE);
    let writer = std::thread::spawn(move || write_host(out_rx));

    let hello = wait_for_hello(&events, &out_tx)?;
    let mut host = Host::start(hello, workers, events_tx, out_tx)?;
    host.run(&events)?;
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

enum HostModel {
    Predictor,
    Oracle(Oracle),
}

struct Host {
    pool: WorkerPool,
    model: HostModel,
    predictor: Predictor,
    context: InputContext,
    planner: Planner,
    branches: Vec<Branch>,
    confirmed: WorldState,
    closed: u64,
    open_inputs: BTreeMap<u64, Vec<Action>>,
    inflight: Vec<Inflight>,
    free: Vec<FrameBuffer>,
    store: FrameStore,
    client_shown: Option<u32>,
    next_job: u64,
    next_frame: u32,
    width: u16,
    height: u16,
    lead_windows: u8,
    out: SyncSender<Outgoing>,
    cells: Vec<u8>,
    diff: Vec<u8>,
}

impl Host {
    fn start(
        hello: Hello,
        workers: usize,
        events: SyncSender<HostEvent>,
        out: SyncSender<Outgoing>,
    ) -> color_eyre::Result<Host> {
        let loaded = workload(&hello.scene, "assets/magnolia.obj")?;
        let scene = SceneStatic::from_scene_file(&loaded.scene)?;
        let (results_tx, results) = sync_channel::<EngineMsg>(ENGINE_CHANNEL_CAPACITY);
        std::thread::spawn(move || forward_results(&results, &events));
        let pool = WorkerPool::new(scene, workers, results_tx);
        let model = match hello.model.strip_prefix("perfect:") {
            Some(path) => HostModel::Oracle(Oracle::from_trace(&load_trace(path.as_ref())?, TICK)),
            None => HostModel::Predictor,
        };
        // Frames must cover the round trip plus a render: the client is that far ahead of
        // the inputs the host knows when the frame arrives.
        let ahead = (hello.rtt + TICK).as_secs_f64() / TICK.as_secs_f64();
        let lead_windows = (ahead.ceil() as u8).min(MAX_WINDOWS - 3);
        let buffers = 2 * pool.workers() + 2;
        return Ok(Host {
            pool,
            model,
            predictor: Predictor::new(),
            context: InputContext::default(),
            planner: Planner::new(),
            branches: Vec::with_capacity(MAX_BRANCHES),
            confirmed: loaded.initial,
            closed: 0,
            open_inputs: BTreeMap::new(),
            inflight: Vec::with_capacity(buffers),
            free: (0..buffers).map(|_| FrameBuffer::new()).collect(),
            store: FrameStore::new(STORE_FRAMES),
            client_shown: None,
            next_job: 0,
            next_frame: 1,
            width: hello.width,
            height: hello.height,
            lead_windows,
            out,
            cells: Vec::new(),
            diff: Vec::new(),
        });
    }

    fn run(
        &mut self,
        events: &Receiver<HostEvent>,
    ) -> color_eyre::Result<()> {
        self.replan();
        while let Ok(event) = events.recv() {
            match event {
                HostEvent::Client(ClientMsg::Ping { t_ns }) => {
                    self.send(HostMsg::Pong { t_ns }, Vec::new(), false);
                }
                HostEvent::Client(ClientMsg::Input { window, action }) => {
                    self.on_input(window, action);
                }
                HostEvent::Client(ClientMsg::Close { window, shown }) => {
                    self.client_shown = shown;
                    self.on_close(window);
                }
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

    fn on_input(
        &mut self,
        window: u64,
        action: Action,
    ) {
        if window < self.closed
            || self.open_inputs.values().map(Vec::len).sum::<usize>() >= MAX_OPEN_INPUTS
        {
            return;
        }
        self.open_inputs.entry(window).or_default().push(action);
        if window == self.closed {
            self.replan();
        }
    }

    fn on_close(
        &mut self,
        window: u64,
    ) {
        while self.closed <= window {
            let inputs = self.open_inputs.remove(&self.closed).unwrap_or_default();
            for &action in &inputs {
                self.confirmed = self.confirmed.apply(action);
            }
            let first = inputs.first().copied();
            self.predictor.learn(&self.context, first);
            self.context.observe(first);
            self.confirmed = self.confirmed.tick();
            self.closed += 1;
        }
        let key = self.key(self.confirmed);
        let purpose = Purpose::Truth {
            window: self.closed,
        };
        self.submit(key, purpose);
        self.replan();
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

impl Host {
    /// Plans from the confirmed state plus the inputs of the open window, and keeps only the
    /// branches the client can still reach when their frames arrive.
    fn replan(&mut self) {
        let open = self.open_inputs.get(&self.closed);
        let mut root = self.confirmed;
        for &action in open.into_iter().flatten() {
            root = root.apply(action);
        }
        let phase = match open.and_then(|inputs| inputs.first()) {
            Some(&action) => Phase::Seen(action),
            None => Phase::Open,
        };
        let limits = PlanLimits {
            windows: (self.lead_windows + 3).min(MAX_WINDOWS),
            beam: 16,
            min_prob: 0.002,
        };
        let model: &dyn OutcomeModel = match &self.model {
            HostModel::Predictor => &self.predictor,
            HostModel::Oracle(oracle) => oracle,
        };
        let earliest = self.lead_windows.saturating_sub(1);
        let planned = self
            .planner
            .plan(root, phase, self.context, self.closed, model, limits);
        self.branches.clear();
        self.branches
            .extend(planned.iter().filter(|b| b.window >= earliest).copied());
        for job in &self.inflight {
            let keep = job.purpose != Purpose::Speculative
                || self.branches.iter().any(|b| b.state == job.key.state);
            if !keep {
                job.cancel.store(true, Ordering::Relaxed);
            }
        }
        self.dispatch();
    }

    fn dispatch(&mut self) {
        for index in 0..self.branches.len() {
            if self.free.is_empty() {
                return;
            }
            let state = self.branches[index].state;
            let busy = self
                .inflight
                .iter()
                .any(|job| job.key.state == state && !job.cancel.load(Ordering::Relaxed));
            if busy || self.store.contains_state(&state) {
                continue;
            }
            let key = self.key(state);
            if !self.submit(key, Purpose::Speculative) {
                return;
            }
        }
    }

    fn submit(
        &mut self,
        key: FrameKey,
        purpose: Purpose,
    ) -> bool {
        let Some(frame) = self.free.pop() else {
            return false;
        };
        self.next_job += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        let job = Job {
            key,
            frame,
            cancel: cancel.clone(),
            job_id: self.next_job,
        };
        if let Err(frame) = self.pool.try_submit(job) {
            self.free.push(frame);
            return false;
        }
        self.inflight.push(Inflight {
            key,
            cancel,
            job_id: self.next_job,
            purpose,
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
        let job = self.inflight.swap_remove(index);
        if done.outcome == RenderOutcome::Done {
            done.frame.write_cells(&mut self.cells);
            match job.purpose {
                Purpose::Truth { window } => {
                    let msg = HostMsg::Truth {
                        window,
                        state: done.key.state,
                        frame_hash: frame_hash(&self.cells),
                    };
                    self.send(msg, Vec::new(), false);
                }
                Purpose::Speculative => self.send_frame(done.key.state),
            }
        }
        self.free.push(done.frame);
        self.dispatch();
    }

    /// Sends `self.cells` for `state` as a diff against the frame on the client's screen.
    fn send_frame(
        &mut self,
        state: WorldState,
    ) {
        let base = self.client_shown.filter(|id| self.store.get(*id).is_some());
        encode_diff(
            base.and_then(|id| self.store.get(id))
                .map(|(_, cells)| cells),
            &self.cells,
            &mut self.diff,
        );
        let id = self.next_frame;
        let msg = HostMsg::Frame { id, state, base };
        if self.send(msg, self.diff.clone(), true) {
            self.next_frame = self.next_frame.wrapping_add(1).max(1);
            let pinned: Vec<u32> = base.into_iter().collect();
            self.store.insert(id, state, self.cells.clone(), &pinned);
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
