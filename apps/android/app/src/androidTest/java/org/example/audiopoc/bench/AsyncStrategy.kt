package org.example.audiopoc.bench

import org.example.audiocore.AudioTrack
import org.example.audiocore.OutputFormat
import org.example.audiocore.RenderInfo
import org.example.audiocore.RenderProgressListener
import java.io.File

/**
 * Approach 2: UniFFI async. Rust's `async fn render_to_file_async` is a
 * Kotlin `suspend fun`; the render runs on a Rust-owned thread, so no
 * dispatcher switch is needed and the caller's thread is never blocked.
 * Cancelling the coroutine drops the Rust future, which stops the render.
 *
 * With [withProgress], a listener receives the (throttled, ~100 per render)
 * progress calls, like the engine's always-on progress events. That variant
 * shows the cost of Rust → Kotlin callbacks on its own.
 */
class AsyncStrategy(private val withProgress: Boolean) : RenderStrategy {
    override val name = if (withProgress) "2b · UniFFI async + progress listener" else "2 · UniFFI async (suspend)"
    override val supportsCancellation = true

    private val listener = object : RenderProgressListener {
        override fun onProgress(doneFrames: ULong, totalFrames: ULong) = Unit
    }

    override suspend fun render(track: AudioTrack, output: File, format: OutputFormat): RenderInfo =
        track.renderToFileAsync(output.path, format, if (withProgress) listener else null)
}

fun asyncStrategies(): List<RenderStrategy> = listOf(AsyncStrategy(withProgress = false), AsyncStrategy(withProgress = true))
