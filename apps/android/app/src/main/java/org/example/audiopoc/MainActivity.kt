package org.example.audiopoc

import android.content.ActivityNotFoundException
import android.os.Bundle
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.outlined.AudioFile
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.SaveAlt
import androidx.compose.material3.BottomAppBar
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.FloatingActionButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import org.example.audiocore.OutputFormat
import org.example.audiocore.coreVersion

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        // Calling coreVersion() first loads libaudio_core.so through JNA and
        // checks the UniFFI contract version and API checksums.
        Log.i("AudioPoC", "Rust audio_core ${coreVersion()} loaded")
        setContent {
            AudioPocTheme { AudioScreen() }
        }
    }
}

/** Test tags: the stable handles UI tests use to find controls. */
object Tags {
    const val OPEN = "open"
    const val WAVEFORM = "waveform"
    const val TOOL_SELECT = "toolSelect"
    const val TOOL_CUT = "toolCut"
    const val CLEAR_CUTS = "clearCuts"
    const val CLIP = "clip"
    const val CLIP_START = "clipStart"
    const val CLIP_END = "clipEnd"
    const val CLIP_APPLY = "clipApply"
    const val SECTION = "section"
    const val KEEP_SECTION = "keepSection"
    const val HIGH_PASS = "highPassToggle"
    const val CUTOFF = "cutoff"
    const val GATE = "gateToggle"
    const val THRESHOLD = "threshold"
    const val STATUS = "status"
    const val PLAY = "play"
    const val RENDER = "render"
    const val EXPORT = "export"
    const val PROGRESS = "renderProgress"
    const val CANCEL = "cancelRender"
    fun format(f: OutputFormat) = "format_${f.name}"
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AudioScreen(vm: AudioViewModel = viewModel()) {
    val s by vm.state.collectAsStateWithLifecycle()
    // Passed down as State and read only while drawing, so moving the
    // playhead redraws the waveform without recomposing the screen.
    val playhead = vm.playheadMs.collectAsStateWithLifecycle()
    val snackbar = remember { SnackbarHostState() }

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri?.let(vm::load)
    }
    val openFile = { picker.launch(arrayOf("audio/*")) }
    val exporter = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("audio/wav")) { uri ->
        if (uri != null) vm.finishExport(uri) else vm.cancelExport()
    }
    // Export step 2: open the save dialog once a validated render is ready.
    val op = s.operation
    LaunchedEffect(op) {
        if (op is Operation.ExportReady) {
            try {
                exporter.launch(op.suggestedName)
                vm.exportDialogOpened()
            } catch (e: ActivityNotFoundException) {
                vm.exportDialogFailed(e.message ?: "no app can save documents")
            }
        }
    }
    // Each message is shown once. A newer one restarts this effect, which
    // replaces the snackbar on screen.
    val message = s.message
    LaunchedEffect(message) {
        if (message != null) {
            val error = message is Message.Error
            snackbar.showSnackbar(
                message.text,
                withDismissAction = error,
                duration = if (error) SnackbarDuration.Long else SnackbarDuration.Short,
            )
            vm.messageShown(message)
        }
    }

    val editing = s.editing
    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Column {
                        Text("Audio PoC")
                        editing?.let {
                            Text(
                                it.fileName,
                                style = MaterialTheme.typography.bodyMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                },
                actions = {
                    if (editing != null) {
                        IconButton(onClick = openFile, enabled = s.operation == Operation.Idle, modifier = Modifier.testTag(Tags.OPEN)) {
                            Icon(Icons.Outlined.FolderOpen, contentDescription = "Open another file")
                        }
                    }
                },
            )
        },
        bottomBar = { if (editing != null) Transport(s, vm) },
        snackbarHost = { SnackbarHost(snackbar) },
    ) { padding ->
        if (editing == null) {
            EmptyState(busy = s.operation != Operation.Idle, onOpen = openFile, modifier = Modifier.padding(padding))
        } else {
            Column(
                Modifier
                    .padding(padding)
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 16.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                TrackChips(editing.info)
                WaveformCard(editing, s.operation, playhead, s.canEdit, vm::update, onCancel = vm::cancelOperation)
                SectionCard(editing, s.canEdit, vm::update)
                OutputCard(editing, s.canEdit, vm::update)
                Spacer(Modifier.height(8.dp))
            }
        }
    }
}

/** Play/Stop as the main action, with re-render and export beside it. */
@Composable
private fun Transport(s: UiState, vm: AudioViewModel) {
    val playing = s.editing?.preview is Preview.Playing
    BottomAppBar(
        actions = {
            IconButton(onClick = vm::renderPreview, enabled = s.canEdit, modifier = Modifier.testTag(Tags.RENDER)) {
                Icon(Icons.Outlined.Refresh, contentDescription = "Render preview")
            }
            TextButton(onClick = vm::startExport, enabled = s.canEdit, modifier = Modifier.testTag(Tags.EXPORT)) {
                Icon(Icons.Outlined.SaveAlt, contentDescription = null, modifier = Modifier.size(ButtonDefaults.IconSize))
                Spacer(Modifier.size(ButtonDefaults.IconSpacing))
                Text("Export WAV")
            }
        },
        floatingActionButton = {
            FloatingActionButton(
                onClick = { if (s.canEdit) vm.togglePlayback() },
                containerColor = if (s.canEdit) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerHighest,
                elevation = FloatingActionButtonDefaults.bottomAppBarFabElevation(),
                modifier = Modifier.testTag(Tags.PLAY),
            ) {
                if (playing) {
                    Icon(Icons.Filled.Stop, contentDescription = "Stop preview")
                } else {
                    Icon(Icons.Filled.PlayArrow, contentDescription = "Play preview")
                }
            }
        },
    )
}

@Composable
private fun EmptyState(busy: Boolean, onOpen: () -> Unit, modifier: Modifier = Modifier) {
    Box(modifier.fillMaxSize().padding(32.dp), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
            Surface(shape = CircleShape, color = MaterialTheme.colorScheme.primaryContainer, modifier = Modifier.size(112.dp)) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        Icons.Outlined.AudioFile,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onPrimaryContainer,
                        modifier = Modifier.size(52.dp),
                    )
                }
            }
            Text("No audio yet", style = MaterialTheme.typography.headlineSmall)
            Text(
                "Open a WAV file (up to 60 s) to clip it and add effects to parts of it. " +
                    "Every edit is processed natively by the Rust core.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )
            Button(
                onClick = onOpen,
                enabled = !busy,
                contentPadding = PaddingValues(horizontal = 24.dp, vertical = 14.dp),
                modifier = Modifier.testTag(Tags.OPEN),
            ) {
                Icon(Icons.Outlined.FolderOpen, contentDescription = null, modifier = Modifier.size(ButtonDefaults.IconSize))
                Spacer(Modifier.size(ButtonDefaults.IconSpacing))
                Text(if (busy) "Loading…" else "Open WAV file")
            }
            Text(
                "Rust core v${remember { coreVersion() }}",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.outline,
            )
        }
    }
}
