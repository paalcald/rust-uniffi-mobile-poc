//! The event-loop API ([`AudioEngine`]): outcomes, cancellation, ordering,
//! parallelism and shutdown, observed through a recording listener.

mod common;
use common::*;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, ThreadId};
use std::time::Duration;

use audio_core::{
    AudioEngine, AudioError, AudioTrack, EngineError, JobId, OutputFormat, RenderInfo,
    RenderListener,
};

#[derive(Debug, Clone, PartialEq)]
enum Ev {
    Progress(JobId, u64, u64),
    Completed(JobId, RenderInfo),
    Failed(JobId, Arc<AudioError>),
    Internal(JobId, String),
}

impl Ev {
    fn job(&self) -> JobId {
        match self {
            Ev::Progress(j, ..) | Ev::Completed(j, _) | Ev::Failed(j, _) | Ev::Internal(j, _) => *j,
        }
    }

    fn is_terminal(&self) -> bool {
        !matches!(self, Ev::Progress(..))
    }
}

/// Records every event and the thread it arrived on.
#[derive(Default)]
struct Recorder {
    events: Mutex<Vec<(Ev, ThreadId)>>,
    changed: Condvar,
    /// If set, the listener shuts this engine down from inside `on_completed`.
    shut_down_on_completion: OnceLock<Arc<AudioEngine>>,
    panic_on_progress: bool,
}

impl Recorder {
    fn push(&self, ev: Ev) {
        self.events
            .lock()
            .unwrap()
            .push((ev, thread::current().id()));
        self.changed.notify_all();
    }

    fn events(&self) -> Vec<Ev> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .map(|(e, _)| e.clone())
            .collect()
    }

    /// Waits until `done` holds for the events so far, then returns them.
    fn wait_until(&self, done: impl Fn(&[Ev]) -> bool) -> Vec<Ev> {
        let guard = self.events.lock().unwrap();
        let (guard, timeout) = self
            .changed
            .wait_timeout_while(guard, Duration::from_secs(60), |evs| {
                let evs: Vec<Ev> = evs.iter().map(|(e, _)| e.clone()).collect();
                !done(&evs)
            })
            .unwrap();
        assert!(!timeout.timed_out(), "timed out; events: {:?}", *guard);
        guard.iter().map(|(e, _)| e.clone()).collect()
    }

    fn wait_terminal(&self, job: JobId) -> Ev {
        let evs = self.wait_until(|evs| evs.iter().any(|e| e.job() == job && e.is_terminal()));
        evs.into_iter()
            .find(|e| e.job() == job && e.is_terminal())
            .unwrap()
    }

    fn wait_progress(&self, job: JobId) {
        self.wait_until(|evs| {
            evs.iter()
                .any(|e| matches!(e, Ev::Progress(j, ..) if *j == job))
        });
    }
}

impl RenderListener for Recorder {
    fn on_progress(&self, job: JobId, frames_done: u64, total_frames: u64) {
        self.push(Ev::Progress(job, frames_done, total_frames));
        if self.panic_on_progress {
            panic!("listener failure (expected by the test)");
        }
    }

    fn on_completed(&self, job: JobId, info: RenderInfo) {
        self.push(Ev::Completed(job, info));
        if let Some(engine) = self.shut_down_on_completion.get() {
            engine.shutdown();
        }
    }

    fn on_failed(&self, job: JobId, error: AudioError) {
        self.push(Ev::Failed(job, Arc::new(error)));
    }

    fn on_internal_error(&self, job: JobId, detail: String) {
        self.push(Ev::Internal(job, detail));
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    /// 60 s of 48 kHz stereo: long enough to observe and cancel mid-render.
    long: Arc<AudioTrack>,
    /// 0.5 s of 48 kHz stereo.
    short: Arc<AudioTrack>,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, frames: usize| {
        let p = tmp_path(&dir, name);
        write_f32(&p, 2, 48_000, &sine(440.0, 0.5, frames, 2, 48_000));
        load(&p).unwrap()
    };
    let long = write("long.wav", 60 * 48_000);
    let short = write("short.wav", 24_000);
    Fixture { dir, long, short }
}

impl Fixture {
    fn out(&self, name: &str) -> PathBuf {
        tmp_path(&self.dir, name)
    }

    fn temp_files(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.dir.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().contains(".tmp-"))
            .collect()
    }
}

fn engine(listener: &Arc<Recorder>, workers: u32) -> Arc<AudioEngine> {
    AudioEngine::new(listener.clone(), workers).unwrap()
}

fn submit(engine: &AudioEngine, track: &Arc<AudioTrack>, out: &Path) -> JobId {
    engine
        .submit_render(track.clone(), path_str(out), OutputFormat::Pcm16)
        .unwrap()
}

fn path_str(p: &Path) -> String {
    p.to_str().unwrap().to_owned()
}

fn is_cancelled(ev: &Ev) -> bool {
    matches!(ev, Ev::Failed(_, e) if matches!(**e, AudioError::Cancelled { .. }))
}

#[test]
fn completed_render_matches_the_synchronous_render() {
    let f = fixture();
    f.long.set_trim(1_000, 31_000).unwrap();
    let expected = f.out("sync.wav");
    let sync_info = f
        .long
        .render_to_file(path_str(&expected), OutputFormat::Pcm16)
        .unwrap();

    let rec = Arc::new(Recorder::default());
    let engine = engine(&rec, 2);
    let out = f.out("engine.wav");
    let job = submit(&engine, &f.long, &out);

    let Ev::Completed(_, info) = rec.wait_terminal(job) else {
        panic!("{:?}", rec.events());
    };
    assert_eq!(
        info,
        RenderInfo {
            output_path: path_str(&out),
            ..sync_info
        }
    );
    assert_eq!(
        std::fs::read(&out).unwrap(),
        std::fs::read(&expected).unwrap()
    );

    // Progress: increasing, below the total, at most one per whole percent.
    let progress: Vec<(u64, u64)> = rec
        .events()
        .iter()
        .filter_map(|e| match e {
            Ev::Progress(_, d, t) => Some((*d, *t)),
            _ => None,
        })
        .collect();
    assert!(!progress.is_empty());
    assert!(progress.len() <= 99, "{} progress events", progress.len());
    assert!(progress.windows(2).all(|w| w[0].0 < w[1].0));
    assert!(
        progress
            .iter()
            .all(|&(d, t)| t == info.frame_count && d < t)
    );

    // Every event arrives on one engine thread, never the caller's.
    engine.shutdown();
    let threads: Vec<ThreadId> = rec.events.lock().unwrap().iter().map(|e| e.1).collect();
    assert!(threads.iter().all(|t| *t == threads[0]));
    assert_ne!(threads[0], thread::current().id());
}

#[test]
fn failure_is_reported_with_the_typed_error() {
    let f = fixture();
    let rec = Arc::new(Recorder::default());
    let engine = engine(&rec, 1);
    let job = submit(&engine, &f.short, &f.out("no/such/dir/o.wav"));
    let ev = rec.wait_terminal(job);
    assert!(
        matches!(&ev, Ev::Failed(_, e) if matches!(**e, AudioError::OutputWriteFailed { .. })),
        "{ev:?}"
    );
}

#[test]
fn cancelling_a_running_job_stops_it_and_leaves_no_file() {
    let f = fixture();
    let rec = Arc::new(Recorder::default());
    let engine = engine(&rec, 1);
    let out = f.out("o.wav");
    let job = submit(&engine, &f.long, &out);
    rec.wait_progress(job);

    assert!(engine.cancel(job));
    assert!(is_cancelled(&rec.wait_terminal(job)));
    assert!(!out.exists());
    assert!(f.temp_files().is_empty(), "{:?}", f.temp_files());
    // A finished job: no-op.
    assert!(!engine.cancel(job));
}

#[test]
fn a_cancelled_queued_job_never_starts() {
    let f = fixture();
    let rec = Arc::new(Recorder::default());
    let engine = engine(&rec, 1);
    let running = submit(&engine, &f.long, &f.out("a.wav"));
    let queued = submit(&engine, &f.short, &f.out("b.wav"));

    assert!(engine.cancel(queued));
    // Reported promptly, while the only worker is still busy.
    assert!(is_cancelled(&rec.wait_terminal(queued)));
    assert!(engine.cancel(running));
    rec.wait_terminal(running);

    let of_queued: Vec<Ev> = rec
        .events()
        .into_iter()
        .filter(|e| e.job() == queued)
        .collect();
    assert_eq!(of_queued.len(), 1, "{of_queued:?}");
    assert!(!f.out("b.wav").exists());
}

#[test]
fn several_workers_render_in_parallel() {
    let f = fixture();
    let rec = Arc::new(Recorder::default());
    let engine = engine(&rec, 2);
    let a = submit(&engine, &f.long, &f.out("a.wav"));
    let b = submit(&engine, &f.long, &f.out("b.wav"));
    rec.wait_progress(a);
    rec.wait_progress(b);
    // Both made progress before either finished: they ran at the same time.
    assert!(rec.events().iter().all(|e| !e.is_terminal()));
    engine.shutdown();
}

#[test]
fn one_worker_runs_jobs_one_after_another_in_submission_order() {
    let f = fixture();
    let rec = Arc::new(Recorder::default());
    let engine = engine(&rec, 1);
    let a = submit(&engine, &f.long, &f.out("a.wav"));
    let b = submit(&engine, &f.long, &f.out("b.wav"));
    rec.wait_progress(a);
    engine.cancel(a);
    rec.wait_progress(b);
    engine.cancel(b);
    rec.wait_terminal(b);

    let evs = rec.events();
    let a_end = evs.iter().position(|e| e.job() == a && e.is_terminal());
    let b_start = evs.iter().position(|e| e.job() == b);
    assert!(a_end < b_start, "{evs:?}");
}

#[test]
fn every_job_gets_exactly_one_terminal_event_and_nothing_after_it() {
    let f = fixture();
    let rec = Arc::new(Recorder::default());
    let engine = engine(&rec, 3);
    let mut jobs = Vec::new();
    for i in 0..24 {
        let track = if i % 4 == 0 { &f.long } else { &f.short };
        let job = submit(&engine, track, &f.out(&format!("o{i}.wav")));
        if i % 3 == 0 {
            engine.cancel(job);
        }
        jobs.push(job);
    }
    // Let a few finish, then cancel the rest through shutdown.
    rec.wait_until(|evs| evs.iter().filter(|e| e.is_terminal()).count() >= 6);
    engine.shutdown();

    let evs = rec.events();
    for job in jobs {
        let of_job: Vec<&Ev> = evs.iter().filter(|e| e.job() == job).collect();
        let terminals = of_job.iter().filter(|e| e.is_terminal()).count();
        assert_eq!(terminals, 1, "{job:?}: {of_job:?}");
        assert!(of_job.last().unwrap().is_terminal(), "{job:?}: {of_job:?}");
    }
    assert!(f.temp_files().is_empty(), "{:?}", f.temp_files());
}

#[test]
fn shutdown_cancels_queued_and_running_jobs_and_refuses_new_ones() {
    let f = fixture();
    let rec = Arc::new(Recorder::default());
    let engine = engine(&rec, 1);
    let jobs: Vec<JobId> = (0..3)
        .map(|i| submit(&engine, &f.long, &f.out(&format!("o{i}.wav"))))
        .collect();
    rec.wait_progress(jobs[0]);

    // Blocks until every event has been delivered.
    engine.shutdown();
    let evs = rec.events();
    for job in &jobs {
        let terminal: Vec<&Ev> = evs
            .iter()
            .filter(|e| e.job() == *job && e.is_terminal())
            .collect();
        assert!(terminal.len() == 1 && is_cancelled(terminal[0]), "{evs:?}");
    }
    assert!(f.temp_files().is_empty());
    assert_eq!(
        engine.submit_render(
            f.short.clone(),
            path_str(&f.out("x.wav")),
            OutputFormat::Pcm16
        ),
        Err(EngineError::ShutDown)
    );
    engine.shutdown(); // idempotent
    // The engine released the listener.
    assert_eq!(Arc::strong_count(&rec), 1);
}

#[test]
fn dropping_the_engine_shuts_it_down() {
    let f = fixture();
    let rec = Arc::new(Recorder::default());
    let engine = engine(&rec, 1);
    let a = submit(&engine, &f.long, &f.out("a.wav"));
    let b = submit(&engine, &f.long, &f.out("b.wav"));
    drop(engine);
    let evs = rec.events();
    assert!(evs.iter().filter(|e| e.is_terminal()).all(is_cancelled));
    assert!(
        [a, b]
            .iter()
            .all(|j| evs.iter().any(|e| e.job() == *j && e.is_terminal()))
    );
    assert_eq!(Arc::strong_count(&rec), 1);
}

#[test]
fn the_listener_may_shut_the_engine_down() {
    let f = fixture();
    let rec = Arc::new(Recorder::default());
    let engine = engine(&rec, 1);
    rec.shut_down_on_completion
        .set(engine.clone())
        .ok()
        .unwrap();
    let job = submit(&engine, &f.short, &f.out("o.wav"));
    // Must not deadlock: from the listener, shutdown only starts it.
    assert!(matches!(rec.wait_terminal(job), Ev::Completed(..)));
    engine.shutdown();
    assert_eq!(
        engine.submit_render(
            f.short.clone(),
            path_str(&f.out("x.wav")),
            OutputFormat::Pcm16
        ),
        Err(EngineError::ShutDown)
    );
}

#[test]
fn a_panicking_listener_does_not_stop_event_delivery() {
    let f = fixture();
    let rec = Arc::new(Recorder {
        panic_on_progress: true,
        ..Recorder::default()
    });
    let engine = engine(&rec, 1);
    let job = submit(&engine, &f.long, &f.out("o.wav"));
    assert!(matches!(rec.wait_terminal(job), Ev::Completed(..)));
}

#[test]
fn worker_count_defaults_to_the_cpu_count_and_is_capped() {
    let rec = Arc::new(Recorder::default());
    let cpus = thread::available_parallelism().map_or(1, |n| n.get() as u32);
    assert_eq!(engine(&rec, 0).worker_count(), cpus.min(64));
    assert_eq!(engine(&rec, 3).worker_count(), 3);
    assert_eq!(engine(&rec, 1_000).worker_count(), 64);
}
