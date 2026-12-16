package org.example.audiopoc

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import java.io.File

/**
 * The document picker returns `content://` URIs, but Rust takes plain
 * filesystem paths. Copy the picked document into app-private cache storage
 * and give Rust that path.
 */
object Staging {
    fun stage(context: Context, uri: Uri): File {
        val dir = File(context.cacheDir, "staged").apply { mkdirs() }
        // One source at a time: the previous staged copy is replaced.
        val dest = File(dir, "source.wav")
        context.contentResolver.openInputStream(uri).use { input ->
            requireNotNull(input) { "Cannot open $uri" }
            dest.outputStream().use { input.copyTo(it) }
        }
        return dest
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
