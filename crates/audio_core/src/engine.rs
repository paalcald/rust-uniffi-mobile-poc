//! A Rust-owned event loop for renders: the foreign side submits commands
//! and receives progress and outcomes as events through a [`RenderListener`].
//!
//! ```text
//!  caller threads ──submit/cancel──▶ queue (Mutex + Condvar)
//!                                        │
//!                               worker threads (N) ── render ──┐
//!                                                              │ Event (mpsc)
//!                                                              ▼
//!                                      dispatcher thread ──▶ RenderListener
//! ```
//!
//! Workers never call foreign code. Every listener call happens on the one
//! dispatcher thread, so events arrive serialized and in the order they were
//! produced, and a slow listener delays event delivery but never a render.
//! No lock is held while the listener runs.

use std::collections::{HashMap, VecDeque};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle, ThreadId};

use crate::api::{AudioTrack, OutputFormat, RenderInfo};
use crate::error::AudioError;
use crate::render::Flow;

/// Upper bound for the worker count. More threads than this only add memory
/// and contention for a CPU-bound render.
const MAX_WORKERS: u32 = 64;

/// Identifies one submitted render. Unique per [`AudioEngine`], never reused.
/// Kotlin and Swift see it as an unsigned 64-bit integer type alias.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JobId(u64);

uniffi::custom_newtype!(JobId, u64);

impl JobId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Receives the events of an [`AudioEngine`]. Implemented in Kotlin or Swift.
///
/// For every submitted job the listener gets zero or more
/// [`on_progress`](Self::on_progress) calls with increasing values, then
/// exactly one terminal call ([`on_completed`](Self::on_completed),
/// [`on_failed`](Self::on_failed) or [`on_internal_error`](Self::on_internal_error)),
/// and nothing after it.
///
/// **Threading:** all methods are called on the engine's single dispatcher
/// thread (`audio-engine-events`), one at a time, never on the thread that
/// submitted the job. Return quickly: while a method runs, later events wait.
/// Calling the engine from a listener method is allowed. An exception thrown
/// by a method is caught and ignored, and the engine keeps running.
#[uniffi::export(foreign)]
pub trait RenderListener: Send + Sync {
    /// The job has rendered `frames_done` of `total_frames`. Sent at most
    /// once per whole percent, and not for the final chunk (the terminal
    /// event covers it), so short renders may send none.
    fn on_progress(&self, job: JobId, frames_done: u64, total_frames: u64);

    /// The job wrote its output file.
    fn on_completed(&self, job: JobId, info: RenderInfo);

    /// The job failed with the same typed error the synchronous
    /// `render_to_file` would return. A cancelled job (by
    /// [`AudioEngine::cancel`] or [`AudioEngine::shutdown`]) reports
    /// `AudioError::Cancelled` and has left no output file.
    fn on_failed(&self, job: JobId, error: AudioError);

    /// The render panicked: a bug in the Rust core, not a problem with the
    /// input. The synchronous API reports the same case as an internal error
    /// (Kotlin: `InternalException`).
    fn on_internal_error(&self, job: JobId, detail: String);
}

/// Errors of the engine itself, as opposed to the [`AudioError`]s of a render.
#[derive(Debug, thiserror::Error, uniffi::Error, PartialEq, Eq)]
pub enum EngineError {
    /// [`AudioEngine::shutdown`] has been called; the engine takes no new jobs.
    #[error("the engine is shut down")]
    ShutDown,
    /// The operating system refused to start a thread.
    #[error("could not start an engine thread: {detail}")]
    ThreadSpawnFailed { detail: String },
}

/// Runs renders on its own worker threads and reports their progress and
/// outcomes to a [`RenderListener`].
///
/// [`submit_render`](Self::submit_render) queues a job and returns its
/// [`JobId`] at once. Jobs start in submission order as workers become free.
///
/// **Threading:** every method may be called from any thread, including from
/// inside the listener. `submit_render` and `cancel` never block on a render.
/// `shutdown` (and dropping the engine) blocks until all threads have
/// stopped, which is at most about one render chunk after it is called.
///
/// **Lifetime:** the engine holds the listener until it shuts down. If the
/// listener also references the engine, that cycle is only broken by calling
/// `shutdown` explicitly (Kotlin: `close()` also does it).
#[derive(uniffi::Object)]
pub struct AudioEngine {
    shared: Arc<Shared>,
    worker_count: u32,
    dispatcher_id: ThreadId,
    /// Thread handles; `None` once joined. Joining happens under this lock,
    /// so a second concurrent `shutdown` also waits until everything stopped.
    threads: Mutex<Option<Threads>>,
}

struct Threads {
    workers: Vec<JoinHandle<()>>,
    dispatcher: JoinHandle<()>,
}

/// State shared by the engine handle and its workers.
struct Shared {
    state: Mutex<State>,
    work_available: Condvar,
}

struct State {
    next_id: u64,
    queue: VecDeque<Job>,
    /// Cancel flags of the jobs that are rendering right now.
    running: HashMap<JobId, Arc<AtomicBool>>,
    /// Sends events to the dispatcher. `None` after shutdown, which (once the
    /// workers' clones are gone too) ends the dispatcher.
    events: Option<Sender<Event>>,
}

struct Job {
    id: JobId,
    track: Arc<AudioTrack>,
    output_path: String,
    format: OutputFormat,
}

enum Event {
    Progress { job: JobId, done: u64, total: u64 },
    Completed { job: JobId, info: RenderInfo },
    Failed { job: JobId, error: AudioError },
    Panicked { job: JobId, detail: String },
}

#[uniffi::export]
impl AudioEngine {
    /// Starts `workers` worker threads and one dispatcher thread that calls
    /// `listener`. `workers == 0` means one per available CPU core; values
    /// above 64 are capped at 64.
    #[uniffi::constructor]
    pub fn new(listener: Arc<dyn RenderListener>, workers: u32) -> Result<Arc<Self>, EngineError> {
        let worker_count = match workers {
            0 => thread::available_parallelism().map_or(1, |n| n.get() as u32),
            n => n,
        }
        .min(MAX_WORKERS);

        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                next_id: 1,
                queue: VecDeque::new(),
                running: HashMap::new(),
                events: Some(tx.clone()),
            }),
            work_available: Condvar::new(),
        });

        let dispatcher = spawn("audio-engine-events".into(), move || {
            dispatch(&rx, listener.as_ref())
        })?;
        let mut threads = Threads {
            workers: Vec::new(),
            dispatcher,
        };
        for i in 0..worker_count {
            let (worker_shared, worker_tx) = (Arc::clone(&shared), tx.clone());
            let spawned = spawn(format!("audio-engine-worker-{i}"), move || {
                work(&worker_shared, &worker_tx)
            });
            match spawned {
                Ok(handle) => threads.workers.push(handle),
                Err(e) => {
                    // The dispatcher ends once every sender is gone.
                    drop(tx);
                    shared.close();
                    threads.join();
                    return Err(e);
                }
            }
        }
        drop(tx);
        Ok(Arc::new(Self {
            shared,
            worker_count,
            dispatcher_id: threads.dispatcher.thread().id(),
            threads: Mutex::new(Some(threads)),
        }))
    }

    /// The number of worker threads, after resolving 0 and capping.
    pub fn worker_count(&self) -> u32 {
        self.worker_count
    }

    /// Queues a render of `track`'s edit, as `AudioTrack::render_to_file`
    /// would do it, and returns at once. The edit settings are read when the
    /// job starts, not when it is submitted. Fails only after shutdown.
    pub fn submit_render(
        &self,
        track: Arc<AudioTrack>,
        output_path: String,
        format: OutputFormat,
    ) -> Result<JobId, EngineError> {
        let mut state = self.shared.lock();
        if state.events.is_none() {
            return Err(EngineError::ShutDown);
        }
        let id = JobId(state.next_id);
        state.next_id += 1;
        state.queue.push_back(Job {
            id,
            track,
            output_path,
            format,
        });
        drop(state);
        self.shared.work_available.notify_one();
        Ok(id)
    }

    /// Requests cancellation of `job`. A queued job is removed and never
    /// starts; a running job stops within one render chunk and deletes its
    /// partial output. Either way the job then reports `on_failed` with
    /// `AudioError::Cancelled`, unless it finished first.
    ///
    /// Returns true if the job was queued or running, false if it is
    /// unknown or already finished (cancelling is then a no-op).
    pub fn cancel(&self, job: JobId) -> bool {
        let mut state = self.shared.lock();
        if let Some(pos) = state.queue.iter().position(|j| j.id == job) {
            state.queue.remove(pos);
            state.send(Event::Failed {
                job,
                error: AudioError::Cancelled {
                    detail: "before it started".into(),
                },
            });
            return true;
        }
        match state.running.get(&job) {
            Some(flag) => {
                flag.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    /// Stops the engine: refuses new jobs, cancels queued and running jobs
    /// (each reports `AudioError::Cancelled`), delivers every remaining event,
    /// stops all threads and releases the listener. Idempotent.
    ///
    /// Blocks until done, except when called from inside the listener: then
    /// it only starts the shutdown, which completes after the listener
    /// method returns.
    pub fn shutdown(&self) {
        self.shared.close();
        if thread::current().id() == self.dispatcher_id {
            return;
        }
        let mut threads = self.threads.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(t) = threads.take() {
            t.join();
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Shared {
    /// No foreign code runs and nothing can panic while this lock is held,
    /// so a poisoned lock still guards consistent state.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The first step of shutdown: cancels everything and drops the engine's
    /// event sender. Never blocks.
    fn close(&self) {
        let mut state = self.lock();
        for job in std::mem::take(&mut state.queue) {
            state.send(Event::Failed {
                job: job.id,
                error: AudioError::Cancelled {
                    detail: "engine shut down before the job started".into(),
                },
            });
        }
        for flag in state.running.values() {
            flag.store(true, Ordering::Relaxed);
        }
        state.events = None;
        drop(state);
        self.work_available.notify_all();
    }
}

impl State {
    fn send(&self, event: Event) {
        if let Some(tx) = &self.events {
            // Fails only if the dispatcher is gone, and then nobody is
            // listening any more.
            let _ = tx.send(event);
        }
    }
}

impl Threads {
    fn join(self) {
        // A thread can only have panicked outside our catch_unwind guards
        // (a bug); there is nothing left to clean up for it either way.
        for w in self.workers {
            let _ = w.join();
        }
        let _ = self.dispatcher.join();
    }
}

fn spawn(name: String, f: impl FnOnce() + Send + 'static) -> Result<JoinHandle<()>, EngineError> {
    thread::Builder::new()
        .name(name)
        .spawn(f)
        .map_err(|e| EngineError::ThreadSpawnFailed {
            detail: e.to_string(),
        })
}

/// A worker: takes jobs until shutdown. Ends when the engine closes.
fn work(shared: &Shared, events: &Sender<Event>) {
    loop {
        let (job, cancel) = {
            let mut state = shared.lock();
            loop {
                if state.events.is_none() {
                    return;
                }
                if let Some(job) = state.queue.pop_front() {
                    let cancel = Arc::new(AtomicBool::new(false));
                    state.running.insert(job.id, Arc::clone(&cancel));
                    break (job, cancel);
                }
                state = shared
                    .work_available
                    .wait(state)
                    .unwrap_or_else(|p| p.into_inner());
            }
        };
        let id = job.id;
        let terminal = run(job, &cancel, events);
        shared.lock().running.remove(&id);
        // Sent after leaving `running`, so a late `cancel` returns false
        // rather than claiming a job whose outcome is already decided.
        let _ = events.send(terminal);
    }
}

/// Renders one job, sending throttled progress, and returns its terminal event.
fn run(job: Job, cancel: &AtomicBool, events: &Sender<Event>) -> Event {
    let id = job.id;
    let mut last_percent = 0;
    let mut on_progress = |done: crate::units::Frames, total: crate::units::Frames| {
        if cancel.load(Ordering::Relaxed) {
            return Flow::Cancel;
        }
        let (done, total) = (done.get() as u64, total.get() as u64);
        let percent = done * 100 / total.max(1);
        if percent > last_percent && done < total {
            last_percent = percent;
            let _ = events.send(Event::Progress {
                job: id,
                done,
                total,
            });
        }
        Flow::Continue
    };
    let result = panic::catch_unwind(AssertUnwindSafe(|| {
        job.track
            .render_with_progress(job.output_path, job.format, &mut on_progress)
    }));
    match result {
        Ok(Ok(info)) => Event::Completed { job: id, info },
        Ok(Err(error)) => Event::Failed { job: id, error },
        Err(payload) => Event::Panicked {
            job: id,
            detail: panic_message(payload.as_ref()),
        },
    }
}

/// The dispatcher: delivers events until every sender is gone.
fn dispatch(events: &Receiver<Event>, listener: &dyn RenderListener) {
    for event in events {
        // UniFFI turns an exception thrown by a foreign listener into a
        // panic. Contain it so one bad callback doesn't stop the delivery of
        // every later event.
        let _ = panic::catch_unwind(AssertUnwindSafe(|| match event {
            Event::Progress { job, done, total } => listener.on_progress(job, done, total),
            Event::Completed { job, info } => listener.on_completed(job, info),
            Event::Failed { job, error } => listener.on_failed(job, error),
            Event::Panicked { job, detail } => listener.on_internal_error(job, detail),
        }));
    }
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "render panicked".into())
}
