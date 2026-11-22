use crate::geometry::FrameBuffer;
use crate::sim::plan::MAX_WORKERS;
use crate::sim::render::{RenderOutcome, Renderer, SceneStatic};
use crate::sim::state::{Action, FrameKey};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Capacity of the channel that carries inputs and finished renders to the engine.
pub const ENGINE_CHANNEL_CAPACITY: usize = 256;

/// One key event with the time it arrived.
#[derive(Clone, Copy, Debug)]
pub struct InputEvent {
    pub action: Action,
    pub at: Instant,
}

pub struct RenderDone {
    pub key: FrameKey,
    pub frame: FrameBuffer,
    pub outcome: RenderOutcome,
    pub render_time: Duration,
    pub job_id: u64,
}

/// Everything the engine thread waits on arrives on one channel.
pub enum EngineMsg {
    Input(InputEvent),
    /// Boxed: a frame key holds the whole world state and would bloat every input message.
    Rendered(Box<RenderDone>),
}

pub struct Job {
    pub key: FrameKey,
    pub frame: FrameBuffer,
    pub cancel: Arc<AtomicBool>,
    pub job_id: u64,
}

/// A fixed set of render threads fed by a bounded job queue.
pub struct WorkerPool {
    jobs: Option<SyncSender<Job>>,
    handles: Vec<JoinHandle<()>>,
    workers: usize,
}

impl WorkerPool {
    /// Starts `workers` threads (at most `MAX_WORKERS`). The job queue holds one job per
    /// worker, so queued work never grows past twice the worker count.
    pub fn new(
        scene: Arc<SceneStatic>,
        workers: usize,
        results: SyncSender<EngineMsg>,
    ) -> Self {
        let workers = workers.clamp(1, MAX_WORKERS);
        let (jobs_tx, jobs_rx) = sync_channel::<Job>(workers);
        let jobs_rx = Arc::new(Mutex::new(jobs_rx));
        let handles = (0..workers)
            .map(|index| {
                let scene = scene.clone();
                let jobs_rx = jobs_rx.clone();
                let results = results.clone();
                std::thread::Builder::new()
                    .name(format!("spec-render-{index}"))
                    .spawn(move || worker_loop(Renderer::new(scene), &jobs_rx, &results))
                    .expect("spawn render worker")
            })
            .collect();
        return Self {
            jobs: Some(jobs_tx),
            handles,
            workers,
        };
    }

    pub fn workers(&self) -> usize {
        return self.workers;
    }

    /// Queues a job. When the queue is full, gives back the job's frame buffer.
    pub fn try_submit(
        &self,
        job: Job,
    ) -> Result<(), FrameBuffer> {
        let Some(jobs) = &self.jobs else {
            return Err(job.frame);
        };
        return match jobs.try_send(job) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(job)) | Err(TrySendError::Disconnected(job)) => Err(job.frame),
        };
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        // Closing the queue ends each worker after its current job.
        self.jobs = None;
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

fn worker_loop(
    mut renderer: Renderer,
    jobs: &Mutex<Receiver<Job>>,
    results: &SyncSender<EngineMsg>,
) {
    loop {
        let job = {
            let Ok(receiver) = jobs.lock() else {
                return;
            };
            match receiver.recv() {
                Ok(job) => job,
                Err(_) => return,
            }
        };
        let Job {
            key,
            mut frame,
            cancel,
            job_id,
        } = job;
        let started = Instant::now();
        let outcome = renderer.render(&key, &mut frame, &cancel);
        let done = RenderDone {
            key,
            frame,
            outcome,
            render_time: started.elapsed(),
            job_id,
        };
        if results.send(EngineMsg::Rendered(Box::new(done))).is_err() {
            return;
        }
    }
}
