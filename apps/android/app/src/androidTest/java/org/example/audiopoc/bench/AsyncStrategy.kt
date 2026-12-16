package org.example.audiopoc.bench

import org.example.audiocore.AudioTrack
import org.example.audiocore.OutputFormat
import org.example.audiocore.RenderInfo
import java.io.File

/**
 * Approach 2: UniFFI async. Rust's `async fn render_to_file_async` is a
 * Kotlin `suspend fun`; the render runs on a Rust-owned thread, so no
 * dispatcher switch is needed and the caller's thread is never blocked.
 * Cancelling the coroutine drops the Rust future, which stops the render.
 */
class AsyncStrategy : RenderStrategy {
    override val name = "2 · UniFFI async (suspend)"
    override val supportsCancellation = true

    override suspend fun render(track: AudioTrack, output: File, format: OutputFormat): RenderInfo =
        track.renderToFileAsync(output.path, format)
}

fun asyncStrategy(): RenderStrategy? = AsyncStrategy()
