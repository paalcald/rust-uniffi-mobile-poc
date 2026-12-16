package org.example.audiopoc.bench

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.example.audiocore.AudioTrack
import org.example.audiocore.OutputFormat
import org.example.audiocore.RenderInfo
import java.io.File

/**
 * Approach 1, the baseline: Rust's API is synchronous and Kotlin moves the
 * blocking call to a background dispatcher. Cancelling the coroutine can't
 * stop native code that is already running.
 */
class SyncStrategy : RenderStrategy {
    override val name = "1 · sync + Dispatchers.IO"
    override val supportsCancellation = false

    override suspend fun render(track: AudioTrack, output: File, format: OutputFormat): RenderInfo =
        withContext(Dispatchers.IO) { track.renderToFile(output.path, format) }
}
