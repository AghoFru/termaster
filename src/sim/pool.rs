use crate::geometry::FrameBuffer;
use crate::sim::plan::MAX_WORKERS;
use crate::sim::render::{RenderOutcome, Renderer, SceneStatic};
use crate::sim::state::{Action, FrameKey};
use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Condvar, Mutex};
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

#[derive(Default)]
struct Lanes {
    critical: VecDeque<Job>,
    speculative: VecDeque<Job>,
    closed: bool,
}

/// Two bounded lanes. Workers always take a critical job before a speculative one.
struct JobQueue {
    lanes: Mutex<Lanes>,
    ready: Condvar,
    capacity: usize,
}

impl JobQueue {
    fn push(
        &self,
        job: Job,
        critical: bool,
    ) -> Result<(), FrameBuffer> {
        let Ok(mut lanes) = self.lanes.lock() else {
            return Err(job.frame);
        };
        let lane = if critical {
            &mut lanes.critical
        } else {
            &mut lanes.speculative
        };
        if lane.len() >= self.capacity {
            return Err(job.frame);
        }
        lane.push_back(job);
        drop(lanes);
        self.ready.notify_one();
        return Ok(());
    }

    /// Blocks for the next job. Returns `None` once the queue is closed.
    fn pop(&self) -> Option<Job> {
        let mut lanes = self.lanes.lock().ok()?;
        loop {
            if lanes.closed {
                return None;
            }
            if let Some(job) = lanes.critical.pop_front() {
                return Some(job);
            }
            if let Some(job) = lanes.speculative.pop_front() {
                return Some(job);
            }
            lanes = self.ready.wait(lanes).ok()?;
        }
    }

    fn close(&self) {
        if let Ok(mut lanes) = self.lanes.lock() {
            lanes.closed = true;
        }
        self.ready.notify_all();
    }
}

/// A fixed set of render threads fed by a bounded two-lane job queue.
pub struct WorkerPool {
    queue: Arc<JobQueue>,
    handles: Vec<JoinHandle<()>>,
    workers: usize,
}

impl WorkerPool {
    /// Starts `workers` threads (at most `MAX_WORKERS`). Each lane holds one job per worker,
    /// so queued work never grows past three times the worker count.
    pub fn new(
        scene: Arc<SceneStatic>,
        workers: usize,
        results: SyncSender<EngineMsg>,
    ) -> Self {
        let workers = workers.clamp(1, MAX_WORKERS);
        let queue = Arc::new(JobQueue {
            lanes: Mutex::new(Lanes::default()),
            ready: Condvar::new(),
            capacity: workers,
        });
        let handles = (0..workers)
            .map(|index| {
                let scene = scene.clone();
                let queue = queue.clone();
                let results = results.clone();
                std::thread::Builder::new()
                    .name(format!("spec-render-{index}"))
                    .spawn(move || worker_loop(Renderer::new(scene), &queue, &results))
                    .expect("spawn render worker")
            })
            .collect();
        return Self {
            queue,
            handles,
            workers,
        };
    }

    pub fn workers(&self) -> usize {
        return self.workers;
    }

    /// Queues a speculative job. When the lane is full, gives back the job's frame buffer.
    pub fn try_submit(
        &self,
        job: Job,
    ) -> Result<(), FrameBuffer> {
        return self.queue.push(job, false);
    }

    /// Queues a job that the next free worker takes before any speculative job.
    pub fn try_submit_critical(
        &self,
        job: Job,
    ) -> Result<(), FrameBuffer> {
        return self.queue.push(job, true);
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        // Closing the queue ends each worker after its current job.
        self.queue.close();
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

fn worker_loop(
    mut renderer: Renderer,
    queue: &JobQueue,
    results: &SyncSender<EngineMsg>,
) {
    while let Some(job) = queue.pop() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::state::WorldState;

    fn job(id: u64) -> Job {
        return Job {
            key: FrameKey {
                state: WorldState::default(),
                width: 1,
                height: 1,
            },
            frame: FrameBuffer::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            job_id: id,
        };
    }

    #[test]
    fn critical_jobs_go_first_and_lanes_are_bounded() {
        let queue = JobQueue {
            lanes: Mutex::new(Lanes::default()),
            ready: Condvar::new(),
            capacity: 2,
        };
        assert!(queue.push(job(1), false).is_ok());
        assert!(queue.push(job(2), false).is_ok());
        assert!(queue.push(job(3), false).is_err());
        assert!(queue.push(job(4), true).is_ok());
        assert_eq!(queue.pop().unwrap().job_id, 4);
        assert_eq!(queue.pop().unwrap().job_id, 1);
        queue.close();
        assert!(queue.pop().is_none());
    }
}
