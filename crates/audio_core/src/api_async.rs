//! Approach 2: the render as a UniFFI `async fn` (Kotlin `suspend fun`,
//! Swift `async throws`).
//!
//! UniFFI only *polls* a Rust future from the foreign side; it brings no
//! executor and no thread pool. A future that did the render inside `poll`
//! would block whichever coroutine or task thread polled it. So the future
//! here does no work itself: its first poll starts a dedicated render
//! thread, and every poll only checks a one-shot slot that the render
//! thread fills. No async runtime (tokio etc.) and no extra dependency is
//! needed.
//!
//! Dropping the future (UniFFI frees it when the Kotlin coroutine is
//! cancelled) raises a cancel flag that the render checks after every
//! chunk, then **waits for the render thread to stop**. That wait is bounded
//! by one chunk, or by the final fsync + rename if the render was already
//! past its last chunk. So once a cancelled call has returned, the render
//! touches no file any more: either it stopped and wrote nothing, or (when
//! cancelled during its final write) it completed. A new render to the same
//! path can't be overwritten by a "cancelled" one.

use std::future::Future;
use std::panic::{self, AssertUnwindSafe};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::thread;

use crate::api::{AudioTrack, OutputFormat, RenderInfo};
use crate::error::AudioError;
use crate::render::Flow;
use crate::units::Frames;

/// Receives render progress. Implemented in Kotlin or Swift.
///
/// **Threading:** called on the Rust render thread, never on the caller's
/// thread or dispatcher. Keep it short and hand the values to the UI
/// yourself (e.g. update a `StateFlow`). It is called at most about 101
/// times per render: once per whole percent reached, and always once at the
/// end.
#[uniffi::export(callback_interface)]
pub trait RenderProgressListener: Send + Sync {
    fn on_progress(&self, done_frames: u64, total_frames: u64);
}

#[uniffi::export]
impl AudioTrack {
    /// Async variant of [`AudioTrack::render_to_file`] with the same result,
    /// errors and output bytes.
    ///
    /// The render runs on a Rust thread started for this call, so the
    /// awaiting coroutine or task is suspended, not blocked. Cancelling it
    /// stops the render within one 4,096-frame chunk and leaves no file (an
    /// existing file at `output_path` is kept), unless the render was
    /// already writing its last bytes, in which case it completes. The
    /// cancelled call returns only after the render thread has stopped.
    #[uniffi::method(default(listener = None))]
    pub async fn render_to_file_async(
        self: Arc<Self>,
        output_path: String,
        format: OutputFormat,
        listener: Option<Box<dyn RenderProgressListener>>,
    ) -> Result<RenderInfo, AudioError> {
        RenderTask {
            request: Some(Request {
                track: self,
                output_path,
                format,
                listener,
            }),
            running: None,
        }
        .await
    }
}

/// What the render thread hands back: the render result, or the payload of
/// a panic, re-raised on the polling thread so UniFFI reports it the same
/// way as a panic in the synchronous API (`InternalException`).
type Outcome = thread::Result<Result<RenderInfo, AudioError>>;

/// A one-shot slot shared by the future and its render thread.
#[derive(Default)]
struct Slot {
    outcome: Option<Outcome>,
    /// The waker of the latest poll. `None` after the future is dropped, so
    /// a late completion doesn't wake a freed UniFFI future.
    waker: Option<Waker>,
}

#[derive(Default)]
struct Shared {
    slot: Mutex<Slot>,
    cancelled: AtomicBool,
}

impl Shared {
    /// The slot holds plain data that a panic can't leave half-updated
    /// (every write is a single assignment), so a poisoned lock is safe to
    /// recover.
    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn complete(&self, outcome: Outcome) {
        let waker = {
            let mut slot = self.slot();
            slot.outcome = Some(outcome);
            slot.waker.take()
        };
        // Wake outside the lock: the waker may poll synchronously.
        if let Some(w) = waker {
            w.wake();
        }
    }
}

/// The future behind [`AudioTrack::render_to_file_async`]. Its first poll
/// moves `request` to a render thread; later polls check `running`.
struct RenderTask {
    request: Option<Request>,
    running: Option<Running>,
}

struct Request {
    track: Arc<AudioTrack>,
    output_path: String,
    format: OutputFormat,
    listener: Option<Box<dyn RenderProgressListener>>,
}

/// A started render. Dropping it (UniFFI drops the future when the foreign
/// coroutine is cancelled) tells the render thread to stop, forgets the
/// waker, and joins the thread, so nothing happens to the output after the
/// drop returns. After completion the flag is never read and the join only
/// waits for the thread's last instructions.
///
/// The join blocks the dropping thread for at most one chunk plus a final
/// write. A progress listener must therefore never block waiting for the
/// thread that cancels the render.
struct Running {
    shared: Arc<Shared>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Ordering::Relaxed);
        self.shared.slot().waker = None;
        if let Some(t) = self.thread.take() {
            // A panic on the render thread was already caught and moved into
            // the slot, so the thread itself always ends normally.
            let _ = t.join();
        }
    }
}

impl Future for RenderTask {
    type Output = Result<RenderInfo, AudioError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // `RenderTask` holds no self-references, so it is `Unpin`.
        let this = &mut *self;
        if let Some(request) = this.request.take() {
            let shared = Arc::new(Shared::default());
            // Register the waker before the thread can complete.
            shared.slot().waker = Some(cx.waker().clone());
            let thread = match spawn_render(request, &shared) {
                Ok(t) => t,
                Err(e) => return Poll::Ready(Err(e)),
            };
            this.running = Some(Running {
                shared,
                thread: Some(thread),
            });
        }
        let Some(Running { shared, .. }) = &this.running else {
            // Polled after completion: a caller bug, as with any future.
            panic!("RenderTask polled after completion");
        };
        let mut slot = shared.slot();
        match slot.outcome.take() {
            Some(outcome) => {
                drop(slot);
                this.running = None;
                match outcome {
                    Ok(result) => Poll::Ready(result),
                    Err(payload) => panic::resume_unwind(payload),
                }
            }
            None => {
                slot.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

/// Starts the render on a new thread. One thread per render keeps the
/// semantics of the sync API (renders run in parallel, none waits behind
/// another), and its cost (tens of µs) is small next to a render.
fn spawn_render(
    request: Request,
    shared: &Arc<Shared>,
) -> Result<thread::JoinHandle<()>, AudioError> {
    let Request {
        track,
        output_path,
        format,
        listener,
    } = request;
    let shared = Arc::clone(shared);
    thread::Builder::new()
        .name("audio_core-render".into())
        .spawn(move || {
            let mut throttle = ProgressThrottle::default();
            let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
                track.render_with_progress(output_path, format, &mut |done, total| {
                    if let Some(l) = &listener
                        && throttle.should_report(done, total)
                    {
                        l.on_progress(done.get() as u64, total.get() as u64);
                    }
                    if shared.cancelled.load(Ordering::Relaxed) {
                        Flow::Cancel
                    } else {
                        Flow::Continue
                    }
                })
            }));
            shared.complete(outcome);
        })
        // No dedicated error variant fits; like any other failure before
        // the first byte, nothing was written.
        .map_err(|e| AudioError::OutputWriteFailed {
            detail: format!("could not start the render thread: {e}"),
        })
}

/// Lets through one progress report per whole percent, plus the final one,
/// so a long render makes ~100 foreign calls instead of one per chunk.
#[derive(Default)]
struct ProgressThrottle {
    last_percent: Option<u64>,
}

impl ProgressThrottle {
    fn should_report(&mut self, done: Frames, total: Frames) -> bool {
        let total = total.get().max(1) as u64;
        let percent = done.get() as u64 * 100 / total;
        if self.last_percent.is_some_and(|p| p >= percent) {
            return false;
        }
        self.last_percent = Some(percent);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn throttle_reports_each_percent_once_and_the_end() {
        let mut t = ProgressThrottle::default();
        let total = Frames::new(1_000_000);
        let reported = (4096..1_000_000usize)
            .step_by(4096)
            .chain([1_000_000])
            .filter(|&d| t.should_report(Frames::new(d), total))
            .count();
        // 0 % (first chunk) through 100 %.
        assert_eq!(reported, 101);
    }

    #[test]
    fn throttle_reports_every_chunk_of_a_short_render() {
        let mut t = ProgressThrottle::default();
        let total = Frames::new(10_000);
        let seen: Vec<_> = [4096, 8192, 10_000]
            .into_iter()
            .filter(|&d| t.should_report(Frames::new(d), total))
            .collect();
        assert_eq!(seen, vec![4096, 8192, 10_000]);
    }
}
