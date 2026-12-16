//! `AudioTrack::render_to_file_async`: same results as the sync render, work
//! off the polling thread, cancellation by drop, throttled progress.
//!
//! Futures are driven by a tiny thread-parking executor, so no async runtime
//! is needed (the foreign bindings bring their own: Kotlin coroutines, Swift
//! tasks).

mod common;
use common::*;

use std::future::Future;
use std::path::Path;
use std::pin::pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

use audio_core::{AudioError, OutputFormat, RenderProgressListener};

struct ThreadWaker {
    thread: Thread,
    wakes: AtomicUsize,
}

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.wakes.fetch_add(1, Ordering::SeqCst);
        self.thread.unpark();
    }
}

fn thread_waker() -> (Arc<ThreadWaker>, Waker) {
    let w = Arc::new(ThreadWaker {
        thread: thread::current(),
        wakes: AtomicUsize::new(0),
    });
    (w.clone(), Waker::from(w))
}

/// Minimal executor: poll, park until woken, repeat.
fn block_on<F: Future>(f: F) -> F::Output {
    let (_, waker) = thread_waker();
    let mut cx = Context::from_waker(&waker);
    let mut f = pin!(f);
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        thread::park();
    }
}

fn path(p: &Path) -> String {
    p.to_str().unwrap().to_owned()
}

fn temp_files(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".tmp-"))
        .collect()
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_micros(200));
    }
}

/// 60 s of 48 kHz stereo (the PoC maximum): long enough to cancel mid-render.
fn long_track(dir: &tempfile::TempDir) -> Arc<audio_core::AudioTrack> {
    let src = tmp_path(dir, "long.wav");
    write_f32(&src, 2, 48_000, &sine(440.0, 0.4, 48_000 * 60, 2, 48_000));
    load(&src).unwrap()
}

/// Records every progress call with the name of the calling thread.
#[derive(Default)]
struct Recorder {
    calls: Mutex<Vec<(u64, u64, String)>>,
}

struct Probe(Arc<Recorder>);

impl RenderProgressListener for Probe {
    fn on_progress(&self, done_frames: u64, total_frames: u64) {
        let name = thread::current().name().unwrap_or("").to_owned();
        self.0
            .calls
            .lock()
            .unwrap()
            .push((done_frames, total_frames, name));
    }
}

#[test]
fn async_render_matches_the_sync_render_byte_for_byte() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "src.wav");
    write_f32(&src, 2, 44_100, &sine(1_000.0, 0.5, 44_100, 2, 44_100));
    let track = load(&src).unwrap();
    track.set_trim(100, 900).unwrap();
    let (sync_out, async_out) = (tmp_path(&dir, "sync.wav"), tmp_path(&dir, "async.wav"));

    let expected = track
        .render_to_file(path(&sync_out), OutputFormat::Pcm24)
        .unwrap();
    let info = block_on(track.clone().render_to_file_async(
        path(&async_out),
        OutputFormat::Pcm24,
        None,
    ))
    .unwrap();

    assert_eq!(info.output_path, path(&async_out));
    assert_eq!(
        (info.frame_count, info.bits_per_sample),
        (expected.frame_count, 24)
    );
    assert_eq!(
        std::fs::read(&async_out).unwrap(),
        std::fs::read(&sync_out).unwrap()
    );
}

#[test]
fn the_render_runs_off_the_polling_thread_and_wakes_it_when_done() {
    let dir = tempfile::tempdir().unwrap();
    let track = long_track(&dir);
    let out = tmp_path(&dir, "out.wav");
    let (counter, waker) = thread_waker();
    let mut cx = Context::from_waker(&waker);
    let mut fut = pin!(track.render_to_file_async(path(&out), OutputFormat::Pcm16, None));

    // The first poll only starts the render, so it returns at once.
    let t0 = Instant::now();
    assert!(fut.as_mut().poll(&mut cx).is_pending());
    assert!(
        t0.elapsed() < Duration::from_millis(200),
        "{:?}",
        t0.elapsed()
    );

    wait_until("the wake-up", || counter.wakes.load(Ordering::SeqCst) > 0);
    let Poll::Ready(info) = fut.as_mut().poll(&mut cx) else {
        panic!("woken but not ready");
    };
    assert_eq!(info.unwrap().frame_count, 48_000 * 60);
    assert!(out.exists());
}

#[test]
fn errors_come_back_typed() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "src.wav");
    write_i16(&src, spec16(1, 8_000), &ramp(800, 1));
    let track = load(&src).unwrap();

    let missing_dir = dir.path().join("no/such/dir/o.wav");
    let err = block_on(track.clone().render_to_file_async(
        path(&missing_dir),
        OutputFormat::Pcm16,
        None,
    ))
    .unwrap_err();
    assert!(
        matches!(err, AudioError::OutputWriteFailed { .. }),
        "{err:?}"
    );

    let err =
        block_on(track.render_to_file_async(path(&src), OutputFormat::Pcm16, None)).unwrap_err();
    assert!(
        matches!(err, AudioError::OutputWriteFailed { .. }),
        "{err:?}"
    );
}

#[test]
fn dropping_the_future_stops_the_render_and_leaves_no_files() {
    let dir = tempfile::tempdir().unwrap();
    let track = long_track(&dir);
    let out = tmp_path(&dir, "out.wav");
    std::fs::write(&out, b"previous").unwrap();
    let recorder = Arc::new(Recorder::default());
    let (_, waker) = thread_waker();
    let mut cx = Context::from_waker(&waker);

    {
        let mut fut = Box::pin(track.render_to_file_async(
            path(&out),
            OutputFormat::Pcm24,
            Some(Box::new(Probe(recorder.clone()))),
        ));
        assert!(fut.as_mut().poll(&mut cx).is_pending());
        wait_until("the render to start", || !temp_files(dir.path()).is_empty());
        // `fut` is dropped here, as UniFFI does when the caller cancels.
        // The drop joins the render thread, so the checks below need no waiting.
    }
    let calls_at_drop = recorder.calls.lock().unwrap().len();

    assert!(
        temp_files(dir.path()).is_empty(),
        "temp file still there after the drop returned"
    );
    assert_eq!(std::fs::read(&out).unwrap(), b"previous", "target replaced");
    let (done, total, _) = recorder
        .calls
        .lock()
        .unwrap()
        .last()
        .cloned()
        .unwrap_or_default();
    assert!(
        done < total,
        "render ran to the end ({done} of {total} frames)"
    );
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(
        recorder.calls.lock().unwrap().len(),
        calls_at_drop,
        "progress after the drop returned"
    );
}

#[test]
fn progress_is_throttled_monotonic_and_reported_on_the_render_thread() {
    let dir = tempfile::tempdir().unwrap();
    let track = long_track(&dir);
    let recorder = Arc::new(Recorder::default());
    let caller = thread::current().name().map(str::to_owned);

    block_on(track.render_to_file_async(
        path(&tmp_path(&dir, "out.wav")),
        OutputFormat::Pcm16,
        Some(Box::new(Probe(recorder.clone()))),
    ))
    .unwrap();

    let calls = recorder.calls.lock().unwrap();
    let total = 48_000 * 60;
    // 704 chunks, but only one report per whole percent.
    assert_eq!(calls.len(), 101);
    assert!(calls.windows(2).all(|w| w[0].0 < w[1].0), "not increasing");
    assert_eq!(calls.last().map(|c| (c.0, c.1)), Some((total, total)));
    for (_, t, name) in calls.iter() {
        assert_eq!(*t, total);
        assert_eq!(name, "audio_core-render");
        assert_ne!(Some(name), caller.as_ref());
    }
}

#[test]
fn concurrent_async_renders_of_one_track_all_succeed() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "src.wav");
    write_f32(&src, 2, 48_000, &sine(440.0, 0.4, 48_000, 2, 48_000));
    let track = load(&src).unwrap();
    let expected_path = tmp_path(&dir, "expected.wav");
    track
        .render_to_file(path(&expected_path), OutputFormat::Pcm16)
        .unwrap();
    let expected = std::fs::read(expected_path).unwrap();

    let outs: Vec<_> = (0..8)
        .map(|i| tmp_path(&dir, &format!("c{i}.wav")))
        .collect();
    thread::scope(|s| {
        for o in &outs {
            let track = track.clone();
            s.spawn(move || {
                block_on(track.render_to_file_async(path(o), OutputFormat::Pcm16, None)).unwrap()
            });
        }
    });
    for o in &outs {
        assert_eq!(std::fs::read(o).unwrap(), expected);
    }
}
