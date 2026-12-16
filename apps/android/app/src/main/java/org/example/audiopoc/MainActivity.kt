package org.example.audiopoc

import android.os.Bundle
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import org.example.audiocore.TrackInfo
import org.example.audiocore.coreVersion

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Calling coreVersion() first loads libaudio_core.so through JNA and
        // checks the UniFFI contract version and API checksums.
        Log.i("AudioPoC", "Rust audio_core ${coreVersion()} loaded")
        setContent {
            MaterialTheme {
                Surface(Modifier.fillMaxSize()) { AudioScreen() }
            }
        }
    }
}

/** One plain screen: a control surface for the Rust API, not a design deliverable. */
@Composable
private fun AudioScreen(vm: AudioViewModel = viewModel()) {
    val s by vm.state.collectAsStateWithLifecycle()

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri?.let(vm::load)
    }
    val exporter = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("audio/wav")) { uri ->
        uri?.let(vm::export)
    }
    val loaded = s.info != null
    val enabled = loaded && !s.busy

    Column(
        Modifier
            .safeDrawingPadding()
            .verticalScroll(rememberScrollState())
            .padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Text("Audio PoC", style = MaterialTheme.typography.headlineMedium)
        Text("Rust core v${remember { coreVersion() }}", style = MaterialTheme.typography.bodySmall)

        Button(onClick = { picker.launch(arrayOf("audio/*")) }, enabled = !s.busy) {
            Text("Choose WAV file")
        }
        s.info?.let { TrackSummary(s.fileName.orEmpty(), it) }

        Section("Trim (seconds)")
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            NumberField("Start", s.trimStart, enabled, Modifier.weight(1f)) { v -> vm.edit { it.copy(trimStart = v) } }
            NumberField("End", s.trimEnd, enabled, Modifier.weight(1f)) { v -> vm.edit { it.copy(trimEnd = v) } }
        }

        Section("High-pass")
        Toggle("Enabled", s.highPassEnabled, enabled) { v -> vm.edit { it.copy(highPassEnabled = v) } }
        NumberField("Cutoff (Hz)", s.cutoffHz, enabled && s.highPassEnabled) { v -> vm.edit { it.copy(cutoffHz = v) } }

        Section("Noise gate")
        Toggle("Enabled", s.gateEnabled, enabled) { v -> vm.edit { it.copy(gateEnabled = v) } }
        NumberField("Threshold (dBFS)", s.thresholdDb, enabled && s.gateEnabled, signed = true) { v ->
            vm.edit { it.copy(thresholdDb = v) }
        }

        HorizontalDivider()
        Button(onClick = vm::renderPreview, enabled = enabled, modifier = Modifier.fillMaxWidth()) {
            Text("Render preview")
        }
        OutlinedButton(
            onClick = vm::togglePlayback,
            enabled = !s.busy && s.preview != null,
            modifier = Modifier.fillMaxWidth(),
        ) { Text(if (s.playing) "Stop preview" else "Play preview") }
        Button(
            onClick = { exporter.launch(exportName(s.fileName)) },
            enabled = enabled,
            modifier = Modifier.fillMaxWidth(),
        ) { Text("Export WAV") }

        Text(
            "Status: ${s.status}",
            color = if (s.isError) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface,
        )
    }
}

@Composable
private fun TrackSummary(name: String, info: TrackInfo) {
    val khz = info.sampleRateHz.toInt() / 1000.0
    val layout = if (info.channels.toInt() == 1) "Mono" else "Stereo"
    Text("Track: $name")
    Text("Duration: ${formatSeconds(info.durationMs)} s (${info.frameCount} frames)")
    Text("Format: ${"%.1f".format(khz)} kHz · $layout")
}

@Composable
private fun Section(title: String) {
    Text(title, style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(top = 8.dp))
}

@Composable
private fun Toggle(label: String, checked: Boolean, enabled: Boolean, onChange: (Boolean) -> Unit) {
    // The whole row is the touch target (and one node for TalkBack).
    Row(
        Modifier
            .fillMaxWidth()
            .toggleable(value = checked, enabled = enabled, role = Role.Checkbox, onValueChange = onChange),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(checked = checked, onCheckedChange = null, enabled = enabled)
        Text(label, Modifier.padding(start = 12.dp))
    }
}

@Composable
private fun NumberField(
    label: String,
    value: String,
    enabled: Boolean,
    modifier: Modifier = Modifier,
    signed: Boolean = false,
    onChange: (String) -> Unit,
) {
    OutlinedTextField(
        value = value,
        onValueChange = onChange,
        label = { Text(label) },
        enabled = enabled,
        singleLine = true,
        // The decimal keyboard has no minus key on many IMEs, so signed fields use text.
        keyboardOptions = KeyboardOptions(keyboardType = if (signed) KeyboardType.Text else KeyboardType.Decimal),
        modifier = modifier.fillMaxWidth(),
    )
}

private fun exportName(source: String?): String =
    (source?.substringBeforeLast('.') ?: "audio") + "-edited.wav"
