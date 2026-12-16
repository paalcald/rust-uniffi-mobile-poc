package org.example.audiopoc

import android.content.Context
import java.io.File

/**
 * The app's working files, defined in one place.
 *
 * They live in `noBackupFilesDir`, not `cacheDir`: Android may purge cache
 * files at any moment under storage pressure (seen on a nearly full
 * emulator, which deleted a preview between rendering and playing it). These
 * files must survive until the app is done with them, and the app deletes
 * them itself: the staged input right after load, the export temp after
 * copying, and the preview when a new track loads.
 */
class WorkFiles(context: Context) {
    private val root = File(context.noBackupFilesDir, "work")

    /** Copy of the picked document, alive only during `AudioTrack.load`. */
    val staged = File(root, "staged/source.wav")

    /** The latest preview render, played by MediaPlayer. */
    val preview = File(root, "preview/preview.wav")

    /** An export render waiting for its destination. */
    val export = File(root, "export/export.wav")
}
