package org.example.audiopoc

import android.os.Bundle
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.example.audiocore.AudioException
import org.example.audiocore.AudioTrack
import org.example.audiocore.TrackInfo
import org.example.audiocore.coreVersion

private const val TAG = "AudioPoC"

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Calling coreVersion() first loads libaudio_core.so through JNA and
        // checks the UniFFI contract version and API checksums.
        Log.i(TAG, "Rust audio_core ${coreVersion()} loaded")
        setContent {
            MaterialTheme {
                Surface(Modifier.fillMaxSize()) { AudioScreen() }
            }
        }
    }
}

private sealed interface LoadState {
    data object Idle : LoadState
    data object Loading : LoadState
    data class Loaded(val name: String, val info: TrackInfo) : LoadState
    data class Failed(val message: String) : LoadState
}

@Composable
private fun AudioScreen() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var state by remember { mutableStateOf<LoadState>(LoadState.Idle) }

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        state = LoadState.Loading
        scope.launch {
            state = withContext(Dispatchers.IO) {
                // Providers may throw from query() (revoked grant, buggy cloud
                // provider). The name is cosmetic, so fall back instead of crashing.
                val name = runCatching { Staging.displayName(context, uri) }
                    .getOrDefault("selected file")
                try {
                    val path = Staging.stage(context, uri).absolutePath
                    // Milestone 1 only needs metadata, so the handle is freed right away.
                    val info = AudioTrack.load(path).use { it.info() }
                    Log.i(TAG, "Loaded $name: $info")
                    LoadState.Loaded(name, info)
                } catch (e: AudioException) {
                    Log.w(TAG, "Rust rejected $name", e)
                    LoadState.Failed("${e.javaClass.simpleName}: ${e.detail()}")
                } catch (e: Exception) {
                    Log.e(TAG, "Staging failed for $name", e)
                    LoadState.Failed("Could not read file: ${e.message}")
                }
            }
        }
    }

    Column(
        Modifier.safeDrawingPadding().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text("Audio PoC", style = MaterialTheme.typography.headlineMedium)
        Text("Rust core v${remember { coreVersion() }}", style = MaterialTheme.typography.bodySmall)

        Button(
            onClick = { picker.launch(arrayOf("audio/*")) },
            enabled = state != LoadState.Loading,
        ) { Text("Choose WAV file") }

        when (val s = state) {
            LoadState.Idle -> Text("Status: Ready")
            LoadState.Loading -> Text("Status: Loading…")
            is LoadState.Loaded -> TrackSummary(s.name, s.info)
            is LoadState.Failed -> Text("Error: ${s.message}", color = MaterialTheme.colorScheme.error)
        }
    }
}

@Composable
private fun TrackSummary(name: String, info: TrackInfo) {
    val seconds = info.durationMs.toLong() / 1000.0
    val khz = info.sampleRateHz.toInt() / 1000.0
    val layout = when (info.channels.toInt()) { 1 -> "Mono"; 2 -> "Stereo"; else -> "${info.channels} ch" }
    Text("Track: $name")
    Text("Duration: ${"%.1f".format(seconds)} s (${info.frameCount} frames)")
    Text("Format: ${"%.1f".format(khz)} kHz · $layout")
}

private fun AudioException.detail(): String = when (this) {
    is AudioException.FileNotFound -> detail
    is AudioException.UnsupportedFormat -> detail
    is AudioException.InvalidAudioData -> detail
    is AudioException.DurationLimitExceeded -> detail
    is AudioException.UnsupportedChannelCount -> detail
    is AudioException.InvalidTrimRange -> detail
    is AudioException.InvalidFilterSettings -> detail
    is AudioException.OutputWriteFailed -> detail
}
