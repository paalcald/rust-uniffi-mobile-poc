package org.example.audiopoc

import android.content.ActivityNotFoundException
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
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import org.example.audiocore.OutputFormat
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

/** Test tags: the stable handles UI tests use to find controls. */
object Tags {
    const val TRIM_START = "trimStart"
    const val TRIM_END = "trimEnd"
    const val HIGH_PASS = "highPassToggle"
    const val CUTOFF = "cutoff"
    const val GATE = "gateToggle"
    const val THRESHOLD = "threshold"
    const val STATUS = "status"
    const val PROGRESS = "renderProgress"
    const val CANCEL = "cancelRender"
    fun format(f: OutputFormat) = "format_${f.name}"
}

/** One plain screen: a control surface for the Rust API, not a design deliverable. */
@Composable
private fun AudioScreen(vm: AudioViewModel = viewModel()) {
    val s by vm.state.collectAsStateWithLifecycle()

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri?.let(vm::load)
    }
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

    val editing = s.editing
    val form = editing?.form
    val enabled = s.canEdit

    Column(
        Modifier
            .safeDrawingPadding()
            .verticalScroll(rememberScrollState())
            .padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Text("Audio PoC", style = MaterialTheme.typography.headlineMedium)
        Text("Rust core v${remember { coreVersion() }}", style = MaterialTheme.typography.bodySmall)

        Button(onClick = { picker.launch(arrayOf("audio/*")) }, enabled = s.operation == Operation.Idle) {
            Text("Choose WAV file")
        }
        editing?.let { TrackSummary(it.fileName, it.info) }

        Section("Trim (seconds)")
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            NumberField("Start", form?.trimStart.orEmpty(), enabled, Tags.TRIM_START, Modifier.weight(1f)) { v ->
                vm.edit { it.copy(trimStart = v) }
            }
            NumberField("End", form?.trimEnd.orEmpty(), enabled, Tags.TRIM_END, Modifier.weight(1f)) { v ->
                vm.edit { it.copy(trimEnd = v) }
            }
        }

        val f = form ?: Form(trimStart = "", trimEnd = "")
        Section("High-pass")
        Toggle("Enabled", f.highPassEnabled, enabled, Tags.HIGH_PASS) { v -> vm.edit { it.copy(highPassEnabled = v) } }
        NumberField("Cutoff (Hz)", f.cutoffHz, enabled && f.highPassEnabled, Tags.CUTOFF) { v ->
            vm.edit { it.copy(cutoffHz = v) }
        }

        Section("Noise gate")
        Toggle("Enabled", f.gateEnabled, enabled, Tags.GATE) { v -> vm.edit { it.copy(gateEnabled = v) } }
        NumberField("Threshold (dBFS)", f.thresholdDb, enabled && f.gateEnabled, Tags.THRESHOLD, signed = true) { v ->
            vm.edit { it.copy(thresholdDb = v) }
        }

        Section("Output format")
        Column(Modifier.selectableGroup()) {
            OutputFormat.entries.forEach { fmt ->
                Choice(
                    label = FormInput.formatOptionLabel(fmt, editing?.info),
                    selected = f.outputFormat == fmt,
                    enabled = enabled,
                    tag = Tags.format(fmt),
                ) { vm.edit { it.copy(outputFormat = fmt) } }
            }
        }

        HorizontalDivider()
        Button(onClick = vm::renderPreview, enabled = enabled, modifier = Modifier.fillMaxWidth()) {
            Text("Render preview")
        }
        OutlinedButton(
            onClick = vm::togglePlayback,
            enabled = s.canPlay,
            modifier = Modifier.fillMaxWidth(),
        ) { Text(if (editing?.preview is Preview.Playing) "Stop preview" else "Play preview") }
        Button(onClick = vm::startExport, enabled = enabled, modifier = Modifier.fillMaxWidth()) {
            Text("Export WAV")
        }

        // Only an async render can be stopped, so only it shows progress and Cancel.
        (s.operation as? Operation.Rendering)?.let { r ->
            LinearProgressIndicator(
                progress = { r.progress },
                modifier = Modifier.fillMaxWidth().testTag(Tags.PROGRESS),
            )
            OutlinedButton(onClick = vm::cancelOperation, modifier = Modifier.fillMaxWidth().testTag(Tags.CANCEL)) {
                Text("Cancel")
            }
        }

        Text(
            "Status: ${s.status.text}",
            color = if (s.status is Status.Error) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface,
            modifier = Modifier.testTag(Tags.STATUS),
        )
    }
}

@Composable
private fun TrackSummary(name: String, info: TrackInfo) {
    Text("Track: $name")
    Text("Duration: ${FormInput.formatSeconds(info.durationMs)} s (${info.frameCount} frames)")
    Text("Format: ${FormInput.formatLabel(info)}")
}

@Composable
private fun Section(title: String) {
    Text(title, style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(top = 8.dp))
}

@Composable
private fun Toggle(label: String, checked: Boolean, enabled: Boolean, tag: String, onChange: (Boolean) -> Unit) {
    // The whole row is the touch target (and one node for TalkBack).
    Row(
        Modifier
            .fillMaxWidth()
            .testTag(tag)
            .toggleable(value = checked, enabled = enabled, role = Role.Checkbox, onValueChange = onChange),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(checked = checked, onCheckedChange = null, enabled = enabled)
        Text(label, Modifier.padding(start = 12.dp))
    }
}

@Composable
private fun Choice(label: String, selected: Boolean, enabled: Boolean, tag: String, onSelect: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .testTag(tag)
            .selectable(selected = selected, enabled = enabled, role = Role.RadioButton, onClick = onSelect),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(selected = selected, onClick = null, enabled = enabled)
        Text(label, Modifier.padding(start = 12.dp))
    }
}

@Composable
private fun NumberField(
    label: String,
    value: String,
    enabled: Boolean,
    tag: String,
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
        modifier = modifier.fillMaxWidth().testTag(tag),
    )
}
