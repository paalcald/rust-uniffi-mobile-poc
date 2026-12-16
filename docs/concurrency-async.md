## Approach 2: UniFFI async (`suspend fun` / `async throws`)

The render is exported as a Rust `async fn`. UniFFI turns it into a Kotlin
`suspend fun` and a Swift `async throws` method, so callers `await` it with
their own concurrency model and need no dispatcher switch.

Code: `crates/audio_core/src/api_async.rs`. Tests:
`crates/audio_core/tests/async_render.rs`. Benchmark strategy:
`apps/android/app/src/androidTest/.../bench/AsyncStrategy.kt`.

### API

```rust
#[uniffi::export(callback_interface)]
pub trait RenderProgressListener: Send + Sync {
    fn on_progress(&self, done_frames: u64, total_frames: u64);
}

#[uniffi::export]
impl AudioTrack {
    #[uniffi::method(default(listener = None))]
    pub async fn render_to_file_async(
        self: Arc<Self>,
        output_path: String,
        format: OutputFormat,
        listener: Option<Box<dyn RenderProgressListener>>,
    ) -> Result<RenderInfo, AudioError>;
}
```

Generated Kotlin:

```kotlin
@Throws(AudioException::class)
suspend fun renderToFileAsync(outputPath: String, format: OutputFormat, listener: RenderProgressListener? = null): RenderInfo

interface RenderProgressListener {
    fun onProgress(doneFrames: ULong, totalFrames: ULong)
}
```

Generated Swift:

```swift
open func renderToFileAsync(outputPath: String, format: OutputFormat, listener: RenderProgressListener? = nil) async throws -> RenderInfo

public protocol RenderProgressListener: AnyObject, Sendable {
    func onProgress(doneFrames: UInt64, totalFrames: UInt64)
}
```

Result, errors and output bytes are the same as `render_to_file`: both call
the same internal render.

### How it works

UniFFI does not run Rust futures. It hands the foreign side a handle, and
the foreign side *polls* it: Kotlin from the coroutine's dispatcher thread,
Swift from the task's executor thread. When the future is pending, Rust
stores a waker; calling the waker makes UniFFI resume the coroutine/task,
which polls again. There is no Rust executor or runtime (no tokio), and
UniFFI 0.33 needs no Cargo feature for this.

A future that rendered inside `poll` would block the polling thread for the
whole render. So the future does no work itself:

1. The first poll spawns a named thread (`audio_core-render`) that runs the
   render and returns `Pending`.
2. When the render finishes, the thread stores the result in a slot shared
   with the future (a `Mutex` plus the last waker, std only) and wakes it.
3. The next poll takes the result and returns `Ready`.

One thread per render keeps the sync API's semantics (renders run in
parallel and never queue behind each other). Creating a thread costs tens
of microseconds, small next to a render; a pool would trade that for a
concurrency limit. A panic in the render is caught on the render thread and
re-raised on the polling thread, so it surfaces as `InternalException` /
`InternalError` just like a panic in the sync API.

| Thread | Runs |
|---|---|
| Caller's coroutine/task thread | the call, each poll (a mutex check), completion, error lifting |
| `audio_core-render` (one per call) | the render: DSP, WAV writing, fsync/rename, progress callbacks |

### Cancellation

- **Kotlin:** cancelling the coroutine makes the generated code throw
  `CancellationException` and free the Rust future. Dropping the future sets
  an `AtomicBool` that the render checks after every 4,096-frame chunk; the
  render then returns `Cancelled`, its temp file is deleted, and an existing
  file at `output_path` is left untouched. Dropping the future also **joins
  the render thread**, so the cancelled call returns only once the render
  has stopped: within one chunk, or after the final fsync + rename if the
  cancel arrived while the render was writing its last bytes (it then
  completes). After that nothing touches the output any more, so a new
  render to the same path can't be overwritten by a cancelled one. The
  join blocks the cancelling thread for that short time, so a progress
  listener must never block waiting for the thread that cancels.
- **Swift:** the UniFFI 0.33 Swift bindings await with a non-cancellable
  continuation and never free the future early, so cancelling the `Task`
  does **not** stop the render: the call runs to the end and returns
  normally. Swift callers needing cancellation must wrap the call (for
  example a separate cancel method on a Rust handle) or use the event-loop
  approach.
- Rust callers cancel by dropping the future, as usual.

### Progress

The optional listener is called **on the render thread**, never on the
caller's dispatcher or actor, so implementations must be thread-safe and
should hand values to the UI themselves (`StateFlow`, `MainActor`). Calls
are throttled to one per whole percent reached plus a final
`(total, total)`, so at most about 101 foreign calls per render instead of
one per chunk (704 for 60 s of 48 kHz audio). Progress is reported before
the cancel flag is checked, so one more call may arrive while the
cancellation is in progress, but none after the cancelled call has returned.

### Call sites

```kotlin
// Kotlin: from any coroutine, including Dispatchers.Main.
val info = track.renderToFileAsync(out.path, OutputFormat.MATCH_SOURCE, object : RenderProgressListener {
    override fun onProgress(doneFrames: ULong, totalFrames: ULong) {
        progress.value = doneFrames.toFloat() / totalFrames.toFloat() // StateFlow: thread-safe
    }
})
```

```swift
// Swift: from any async context.
let info = try await track.renderToFileAsync(outputPath: out.path, format: .matchSource)
```

### Trade-offs

- The call site is idiomatic in both languages; Kotlin gets structured
  cancellation for free.
- Swift cancellation does not reach Rust with UniFFI 0.33 (see above).
- Every poll and the wake-up are FFI crossings, and each render creates a
  thread; the cost is fixed per call, independent of render length.
- The generated Kotlin needs `kotlinx-coroutines-core` on the classpath
  (here it already comes transitively through the AndroidX dependencies).
- Progress callbacks arrive on a foreign-runtime-unaware Rust thread; the
  app must marshal them to its UI thread.
- No queueing or priority: concurrent calls each get their own thread.
