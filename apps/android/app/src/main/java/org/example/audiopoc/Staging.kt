package org.example.audiopoc

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import org.example.audiocore.maxInputFileBytes

/**
 * The document picker returns `content://` URIs, but Rust takes plain
 * filesystem paths. Copy the picked document into app-private storage
 * ([WorkFiles.staged]) and give Rust that path.
 */
object Staging {
    /**
     * Copies the picked document into cache storage. Stops (and deletes the
     * partial copy) as soon as it exceeds [maxInputFileBytes], the limit
     * defined once in Rust for every platform, so a huge pick never fills the
     * cache. The caller deletes the returned file once Rust has loaded it.
     */
    fun stage(context: Context, uri: Uri, dest: File, maxBytes: Long = maxInputFileBytes().toLong()): File {
        // One source at a time: the previous staged copy is replaced.
        dest.parentFile!!.mkdirs()
        try {
            context.contentResolver.openInputStream(uri).use { input ->
                requireNotNull(input) { "Cannot open $uri" }
                dest.outputStream().use { out -> copyAtMost(input, out, maxBytes) }
            }
        } catch (e: Throwable) {
            dest.delete()
            throw e
        }
        return dest
    }

    /** Copies [input] to [out], failing once more than [maxBytes] have been read. */
    internal fun copyAtMost(input: InputStream, out: OutputStream, maxBytes: Long) {
        val buf = ByteArray(64 * 1024)
        var total = 0L
        while (true) {
            val n = input.read(buf)
            if (n < 0) return
            total += n
            if (total > maxBytes) {
                throw FormInput.Invalid("File too large: over ${maxBytes / (1024 * 1024)} MiB")
            }
            out.write(buf, 0, n)
        }
    }

    /** Copies a rendered file to a document the user chose for export. */
    fun copyToUri(context: Context, file: File, uri: Uri) {
        // "wt" truncates, so re-exporting over a longer file leaves no stale tail.
        context.contentResolver.openOutputStream(uri, "wt").use { out ->
            requireNotNull(out) { "Cannot write to $uri" }
            file.inputStream().use { it.copyTo(out) }
        }
    }

    fun displayName(context: Context, uri: Uri): String =
        context.contentResolver
            .query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
            ?.use { c -> if (c.moveToFirst()) c.getString(0) else null }
            ?: uri.lastPathSegment
            ?: "selected file"
}
