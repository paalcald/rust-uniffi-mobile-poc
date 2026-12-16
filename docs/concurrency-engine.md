## Approach 4: a Rust-owned event loop (`AudioEngine`)

The app does not call the render itself. It sends commands to an engine
object that Rust owns, and Rust reports progress and outcomes back as events
through a listener that the app implements. This is the "dispatch work to a
native backend, receive completions later" model. Code:
`crates/audio_core/src/engine.rs`, tests in
`crates/audio_core/tests/engine_events.rs`, Kotlin adapter in
`apps/android/app/src/androidTest/.../bench/EngineStrategy.kt`.

### How it works

```text
 app threads ──submitRender / cancel──▶ queue (Mutex + Condvar)
                                            │
                                 N worker threads ── render ──┐
                                                              │ events (mpsc channel)
                                                              ▼
                                  1 dispatcher thread ──▶ RenderListener (Kotlin/Swift)
```

- `AudioEngine(listener, workers)` starts `workers` worker threads
  (`0` = one per CPU core, capped at 64) and one dispatcher thread. All of
  them are plain `std::thread`s; there is no async runtime and no new
  dependency.
- `submitRender(track, outputPath, format)` appends a job to a FIFO queue and
  returns a `JobId` at once. A free worker takes the next job and runs the
  same render as `renderToFile` (`render_with_progress`), so output bytes and
  error categories are identical to the synchronous API. The track's edit
  settings are read when the job starts, not when it is submitted.
- Workers never call foreign code. They put events on a channel, and the
  dispatcher thread is the only thread that calls the listener. No lock is
  held while the listener runs.
- The `RenderListener` is a UniFFI foreign trait
  (`#[uniffi::export(foreign)]`). In UniFFI 0.33 a callback method can take
  records and error types as arguments, so the failure event carries the
  ordinary `AudioError` (`AudioException` in Kotlin).

### Events and ordering

For every submitted job the listener receives zero or more `onProgress`
calls, then exactly one terminal event, then nothing more for that job:

| Event | Meaning |
|---|---|
| `onProgress(job, framesDone, totalFrames)` | At most once per whole percent, never for the last chunk. A 60 s render sends about 100; a very short one may send none. |
| `onCompleted(job, info)` | The file was written. `info` is the `RenderInfo` that `renderToFile` would return. |
| `onFailed(job, error)` | The render failed with a typed `AudioError`. Cancellation also ends here, as `AudioError.Cancelled`. |
| `onInternalError(job, detail)` | The render panicked (a bug in Rust). The synchronous API reports this case as `InternalException`. Reporting it as an event keeps "one terminal event per job" true even then. |

Guarantees:
- All listener calls happen on one thread, one at a time, in the order the
  events were produced. Per job, progress values increase and the terminal
  event is last.
- There is no ordering between jobs beyond that: with several workers, jobs
  start in submission order but finish in any order.
- A slow listener delays later events, never a render.
- An exception thrown by a listener method is caught (UniFFI turns it into a
  Rust panic on the dispatcher thread) and ignored; later events are still
  delivered.

### Cancellation

`cancel(job)` returns `true` if the job was still queued or running, and
`false` if it was unknown or already finished.
- Queued job: removed from the queue under the lock, so it never starts.
  Its `onFailed(Cancelled)` is sent immediately, even if every worker is busy.
- Running job: a per-job flag is set. The render's progress callback checks
  it after every 4,096-frame chunk and stops, the writer deletes its temp
  file, and the job reports `onFailed(Cancelled)`.
- A job that finishes at the same moment may still report `onCompleted`.
  Either way it reports exactly once.

### Shutdown

`shutdown()` (also run when the object is destroyed, e.g. Kotlin `close()`)
refuses new jobs (`submitRender` then throws `EngineError.ShutDown`), cancels
queued and running jobs, delivers every remaining event, joins all threads and
releases the listener. It blocks until that is done, about one render chunk.
It is idempotent and may be called from any thread. Called from inside a
listener method, it only starts the shutdown (joining its own thread would
deadlock); the rest completes once the listener method returns.

The engine holds the listener until shutdown. If the listener references the
engine, that cycle is only broken by an explicit `shutdown()`/`close()`.

### Kotlin call site

Generated API:

```kotlin
typealias JobId = ULong

interface RenderListener {
    fun onProgress(job: JobId, framesDone: ULong, totalFrames: ULong)
    fun onCompleted(job: JobId, info: RenderInfo)
    fun onFailed(job: JobId, error: AudioException)
    fun onInternalError(job: JobId, detail: String)
}

class AudioEngine(listener: RenderListener, workers: UInt) : AutoCloseable {  // throws EngineException
    fun submitRender(track: AudioTrack, outputPath: String, format: OutputFormat): JobId  // throws EngineException
    fun cancel(job: JobId): Boolean
    fun shutdown()
    fun workerCount(): UInt
}
```

Used directly, the listener is called on the Rust dispatcher thread, so UI
code posts to the main thread:

```kotlin
val engine = AudioEngine(object : RenderListener {
    override fun onProgress(job: JobId, framesDone: ULong, totalFrames: ULong) {
        mainHandler.post { showProgress(job, framesDone.toFloat() / totalFrames.toFloat()) }
    }
    override fun onCompleted(job: JobId, info: RenderInfo) {
        mainHandler.post { showDone(job, info) }
    }
    override fun onFailed(job: JobId, error: AudioException) {
        mainHandler.post { showError(job, error) }
    }
    override fun onInternalError(job: JobId, detail: String) {
        mainHandler.post { showBug(job, detail) }
    }
}, workers = 0u)

val job = engine.submitRender(track, out.path, OutputFormat.MATCH_SOURCE)  // returns at once
engine.cancel(job)
engine.close()  // shuts down
```

To use it from coroutines, `EngineStrategy` keeps a map from `JobId` to
`CompletableDeferred<RenderInfo>` that the listener completes, and awaits it.
The terminal event can arrive before `submitRender` returns, so both sides
create the entry with `computeIfAbsent`. On coroutine cancellation it calls
`engine.cancel(job)` and waits (non-cancellably) for the terminal event
before rethrowing, so no native render is still writing when `render`
returns.

### Swift call site

Generated API (`uniffi-bindgen generate --language swift` on a host build):

```swift
public typealias JobId = UInt64

public protocol RenderListener: AnyObject, Sendable {
    func onProgress(job: JobId, framesDone: UInt64, totalFrames: UInt64)
    func onCompleted(job: JobId, info: RenderInfo)
    func onFailed(job: JobId, error: AudioError)
    func onInternalError(job: JobId, detail: String)
}

open class AudioEngine: AudioEngineProtocol, @unchecked Sendable {
    public convenience init(listener: RenderListener, workers: UInt32) throws  // EngineError
    open func submitRender(track: AudioTrack, outputPath: String, format: OutputFormat) throws -> JobId
    open func cancel(job: JobId) -> Bool
    open func shutdown()
    open func workerCount() -> UInt32
}

public enum EngineError: Swift.Error { case ShutDown, ThreadSpawnFailed(detail: String) }
```

```swift
final class Renders: RenderListener {
    func onCompleted(job: JobId, info: RenderInfo) {
        DispatchQueue.main.async { /* update UI */ }
    }
    // onProgress, onFailed, onInternalError likewise
}

let engine = try AudioEngine(listener: Renders(), workers: 0)
let job = try engine.submitRender(track: track, outputPath: out.path, format: .matchSource)
_ = engine.cancel(job: job)
engine.shutdown()
```

The listener must be `Sendable`, because it is called from a Rust thread.
Bridging to `async`/`await` is the same pattern as in Kotlin, with a
`CheckedContinuation` per job instead of a `CompletableDeferred`.

### Trade-offs

- **Threads are owned and bounded by Rust.** The worker count is fixed when
  the engine is created and is the same on Android and iOS. The app cannot
  accidentally run 100 renders at once; extra jobs queue. In exchange, the
  app's own dispatchers and structured concurrency do not limit or see this
  work.
- **Cancellation is explicit and real.** Queued and running jobs can be
  cancelled by id from any thread, without a coroutine or task to cancel.
- **Callbacks arrive on a foreign thread.** Every event is a call from a
  native thread into Kotlin (via JNA) or Swift, and the app must hop to its
  UI thread itself. A completion passes through two thread hand-offs
  (worker → dispatcher → app), which adds latency per job compared with a
  direct call.
- **The app keeps state per job.** Matching events to callers needs a
  `JobId` → continuation map and care with the "event before id" race;
  suspend-style results need an adapter like `EngineStrategy`.
- **Lifecycle is manual.** The engine must be shut down explicitly to stop
  its threads and release the listener; a listener that references the
  engine otherwise keeps both alive.
- **More API surface**: a foreign trait, an object, an id type and an error
  type, all generated for Kotlin and Swift alike.
