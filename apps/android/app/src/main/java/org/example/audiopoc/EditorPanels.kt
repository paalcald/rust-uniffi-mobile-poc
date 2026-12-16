package org.example.audiopoc

import androidx.compose.foundation.horizontalScroll
import androidx.compose.ui.unit.Dp
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ClearAll
import androidx.compose.material.icons.outlined.ContentCut
import androidx.compose.material.icons.outlined.Crop
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.GraphicEq
import androidx.compose.material.icons.outlined.Headphones
import androidx.compose.material.icons.outlined.NoiseAware
import androidx.compose.material.icons.outlined.Schedule
import androidx.compose.material.icons.outlined.TouchApp
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material.icons.outlined.Waves
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.foundation.selection.toggleable
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import org.example.audiocore.OutputFormat
import org.example.audiocore.TrackInfo

/** The edit callback every panel uses: a pure transition on the editing state. */
typealias Edit = ((Screen.Editing) -> Screen.Editing) -> Unit

/** Duration, rate, layout and depth of the loaded file, as compact chips. */
@Composable
fun TrackChips(info: TrackInfo) {
    Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        InfoChip(Icons.Outlined.Schedule, FormInput.formatClock(info.durationMs.toLong()))
        InfoChip(Icons.Outlined.GraphicEq, FormInput.formatRate(info.sampleRateHz))
        InfoChip(Icons.Outlined.Headphones, FormInput.formatChannels(info))
        InfoChip(Icons.Outlined.Tune, FormInput.formatDepth(info))
    }
}

@Composable
private fun InfoChip(icon: ImageVector, text: String) {
    Surface(shape = MaterialTheme.shapes.small, color = MaterialTheme.colorScheme.secondaryContainer) {
        Row(Modifier.padding(horizontal = 10.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(icon, contentDescription = null, modifier = Modifier.size(16.dp), tint = MaterialTheme.colorScheme.onSecondaryContainer)
            Spacer(Modifier.width(6.dp))
            Text(text, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSecondaryContainer)
        }
    }
}

/** Tools, the waveform editor, and the clip and render status below it. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun WaveformCard(
    editing: Screen.Editing,
    operation: Operation,
    playheadMs: State<Long?>,
    enabled: Boolean,
    edit: Edit,
    onCancel: () -> Unit,
    /**
     * Landscape: one toolbar row holds the tools, the clip, the status and
     * [trailing] (the transport), and the hint is left out, so the
     * waveform gets the height.
     */
    compact: Boolean = false,
    waveformHeight: Dp = 208.dp,
    trailing: @Composable RowScope.() -> Unit = {},
) {
    var editingClip by rememberSaveable { mutableStateOf(false) }
    val clipButton = @Composable {
        TextButton(onClick = { editingClip = true }, enabled = enabled, modifier = Modifier.testTag(Tags.CLIP)) {
            Icon(Icons.Outlined.Edit, contentDescription = null, modifier = Modifier.size(16.dp))
            Spacer(Modifier.width(6.dp))
            Text("Clip ${FormInput.formatClock(editing.clip.startMs)} – ${FormInput.formatClock(editing.clip.endMs)}")
        }
    }
    val cancelButton = @Composable {
        if (operation is Operation.Rendering) {
            TextButton(onClick = onCancel, modifier = Modifier.testTag(Tags.CANCEL)) { Text("Cancel") }
        }
    }
    val status = @Composable {
        Text(
            statusLine(editing, operation),
            style = MaterialTheme.typography.labelMedium,
            color = if (editing.preview.rendered != null) MaterialTheme.colorScheme.tertiary else MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.testTag(Tags.STATUS),
        )
    }
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)) {
        Column(Modifier.padding(vertical = 12.dp)) {
            Row(Modifier.padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                SingleChoiceSegmentedButtonRow {
                    val tools = listOf(
                        Triple(Tool.SELECT, Icons.Outlined.TouchApp, "Select") to Tags.TOOL_SELECT,
                        Triple(Tool.CUT, Icons.Outlined.ContentCut, "Cut") to Tags.TOOL_CUT,
                    )
                    tools.forEachIndexed { i, (tool, tag) ->
                        SegmentedButton(
                            selected = editing.tool == tool.first,
                            onClick = { edit { it.withTool(tool.first) } },
                            enabled = enabled,
                            shape = SegmentedButtonDefaults.itemShape(i, tools.size),
                            icon = { Icon(tool.second, contentDescription = null, modifier = Modifier.size(18.dp)) },
                            modifier = Modifier.testTag(tag),
                        ) { Text(tool.third) }
                    }
                }
                if (!compact) Spacer(Modifier.weight(1f))
                IconButton(
                    onClick = { edit { it.clearCuts() } },
                    enabled = enabled && editing.cuts.isNotEmpty(),
                    modifier = Modifier.testTag(Tags.CLEAR_CUTS),
                ) { Icon(Icons.Outlined.ClearAll, contentDescription = "Clear cuts") }
                if (compact) {
                    clipButton()
                    Spacer(Modifier.weight(1f))
                    cancelButton()
                    status()
                    Spacer(Modifier.width(8.dp))
                    trailing()
                }
            }
            // In landscape only the limit warning is worth the height.
            if (!compact || (editing.tool == Tool.CUT && !editing.canCut)) Text(
                when (editing.tool) {
                    Tool.SELECT -> "Tap a section to edit its effects · drag the handles to clip"
                    Tool.CUT -> if (editing.canCut) {
                        "Tap to split the track · tap a cut to remove it"
                    } else {
                        "At most ${editing.maxSections} sections · tap a cut to remove it"
                    }
                },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            )
            Box {
                WaveformEditor(
                    editing = editing,
                    playheadMs = playheadMs,
                    enabled = enabled,
                    onTap = { ms, tolerance -> edit { it.tap(ms, tolerance) } },
                    onMoveHandle = { h, ms -> edit { it.moveHandle(h, ms) } },
                    modifier = Modifier.fillMaxWidth().height(waveformHeight),
                )
                // Only an async render can be stopped, so only it shows progress (over the waveform) and Cancel.
                (operation as? Operation.Rendering)?.let { r ->
                    LinearProgressIndicator(
                        progress = { r.progress },
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp).testTag(Tags.PROGRESS),
                    )
                }
            }
            if (!compact) {
                Row(Modifier.padding(start = 4.dp, end = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                    clipButton()
                    Spacer(Modifier.weight(1f))
                    cancelButton()
                    status()
                }
            }
        }
    }
    if (editingClip) {
        ClipDialog(editing.clip, onDismiss = { editingClip = false }) { span ->
            editingClip = false
            edit { it.withClip(span) }
        }
    }
}

/** A short line on what the preview shows, or what is running. */
private fun statusLine(editing: Screen.Editing, operation: Operation): String {
    val rendered = editing.preview.rendered
    return when {
        operation is Operation.Running -> operation.label
        operation is Operation.Rendering -> "${operation.label} ${(operation.progress * 100).toInt()}%"
        rendered != null -> "Rendered by Rust in ${rendered.elapsedMs} ms"
        else -> "Not rendered yet"
    }
}

/** Typing the clip exactly. The values go to Rust as typed, which validates them. */
@Composable
private fun ClipDialog(clip: Span, onDismiss: () -> Unit, onApply: (Span) -> Unit) {
    var start by rememberSaveable { mutableStateOf(FormInput.formatSeconds(clip.startMs)) }
    var end by rememberSaveable { mutableStateOf(FormInput.formatSeconds(clip.endMs)) }
    var error by remember { mutableStateOf<String?>(null) }
    AlertDialog(
        onDismissRequest = onDismiss,
        icon = { Icon(Icons.Outlined.Crop, contentDescription = null) },
        title = { Text("Clip") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("The part of the track that is played and exported, in seconds.")
                SecondsField("Start", start, Tags.CLIP_START) { start = it; error = null }
                SecondsField("End", end, Tags.CLIP_END) { end = it; error = null }
                error?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall) }
            }
        },
        confirmButton = {
            TextButton(
                onClick = {
                    try {
                        onApply(Span(FormInput.parseSecondsToMs(start, "Start"), FormInput.parseSecondsToMs(end, "End")))
                    } catch (e: FormInput.Invalid) {
                        error = e.message
                    }
                },
                modifier = Modifier.testTag(Tags.CLIP_APPLY),
            ) { Text("Apply") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

@Composable
private fun SecondsField(label: String, value: String, tag: String, onChange: (String) -> Unit) {
    OutlinedTextField(
        value = value,
        onValueChange = onChange,
        label = { Text(label) },
        suffix = { Text("s") },
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
        modifier = Modifier.fillMaxWidth().testTag(tag),
    )
}

/** The selected section's effects, and a shortcut to clip to it. */
@Composable
fun SectionCard(editing: Screen.Editing, enabled: Boolean, edit: Edit) {
    val span = editing.selectedSpan
    val fx = editing.selectedEffects
    val maxCutoff = FormInput.maxCutoffHz(editing.info.sampleRateHz)
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)) {
        Column(Modifier.padding(vertical = 12.dp)) {
            Row(Modifier.padding(start = 16.dp, end = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f).testTag(Tags.SECTION)) {
                    Text(
                        if (editing.cuts.isEmpty()) "Effects · whole track" else "Effects · section ${editing.selected + 1} of ${editing.sections.size}",
                        style = MaterialTheme.typography.titleMedium,
                    )
                    Text(
                        "${FormInput.formatClock(span.startMs)} – ${FormInput.formatClock(span.endMs)}",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                if (editing.cuts.isNotEmpty()) {
                    FilledTonalButton(
                        onClick = { edit { it.clipToSelection() } },
                        enabled = enabled && editing.clip != span,
                        modifier = Modifier.testTag(Tags.KEEP_SECTION),
                    ) {
                        Icon(Icons.Outlined.Crop, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(8.dp))
                        Text("Keep only this")
                    }
                }
            }
            Spacer(Modifier.height(4.dp))
            EffectRow(
                icon = Icons.Outlined.Waves,
                title = "High-pass filter",
                subtitle = "Removes rumble below the cutoff",
                checked = fx.highPass,
                enabled = enabled,
                tag = Tags.HIGH_PASS,
                onCheckedChange = { on -> edit { e -> e.editEffects { it.copy(highPass = on) } } },
            )
            ValueSlider(
                value = FormInput.positionOf(fx.cutoffHz, maxCutoff),
                label = FormInput.formatHz(fx.cutoffHz),
                enabled = enabled && fx.highPass,
                tag = Tags.CUTOFF,
                description = "Cutoff",
                onChange = { p -> edit { e -> e.editEffects { it.copy(cutoffHz = FormInput.cutoffAt(p, maxCutoff)) } } },
            )
            HorizontalDivider(Modifier.padding(horizontal = 16.dp, vertical = 4.dp))
            EffectRow(
                icon = Icons.Outlined.NoiseAware,
                title = "Noise gate",
                subtitle = "Mutes whatever is quieter than the threshold",
                checked = fx.gate,
                enabled = enabled,
                tag = Tags.GATE,
                onCheckedChange = { on -> edit { e -> e.editEffects { it.copy(gate = on) } } },
            )
            ValueSlider(
                value = fx.thresholdDb,
                range = -96f..0f,
                label = FormInput.formatDb(fx.thresholdDb),
                enabled = enabled && fx.gate,
                tag = Tags.THRESHOLD,
                description = "Threshold",
                onChange = { db -> edit { e -> e.editEffects { it.copy(thresholdDb = Math.round(db).toFloat()) } } },
            )
        }
    }
}

@Composable
private fun EffectRow(
    icon: ImageVector,
    title: String,
    subtitle: String,
    checked: Boolean,
    enabled: Boolean,
    tag: String,
    onCheckedChange: (Boolean) -> Unit,
) {
    // The whole row is the touch target (and one node for TalkBack).
    Row(
        Modifier
            .fillMaxWidth()
            .testTag(tag)
            .toggleable(value = checked, enabled = enabled, role = Role.Switch, onValueChange = onCheckedChange)
            .padding(horizontal = 16.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.width(16.dp))
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            Text(subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Switch(checked = checked, onCheckedChange = null, enabled = enabled)
    }
}

@Composable
private fun ValueSlider(
    value: Float,
    label: String,
    enabled: Boolean,
    tag: String,
    description: String,
    range: ClosedFloatingPointRange<Float> = 0f..1f,
    onChange: (Float) -> Unit,
) {
    Row(Modifier.padding(start = 56.dp, end = 16.dp), verticalAlignment = Alignment.CenterVertically) {
        Slider(
            value = value,
            onValueChange = onChange,
            valueRange = range,
            enabled = enabled,
            modifier = Modifier
                .weight(1f)
                .testTag(tag)
                .semantics {
                    contentDescription = description
                    stateDescription = label
                },
        )
        Text(
            label,
            style = MaterialTheme.typography.labelLarge,
            color = if (enabled) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.outline,
            modifier = Modifier.padding(start = 12.dp).widthIn(min = 64.dp),
        )
    }
}

/** The export bit depth. */
@Composable
fun OutputCard(editing: Screen.Editing, enabled: Boolean, edit: Edit) {
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("Output format", style = MaterialTheme.typography.titleMedium)
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                OutputFormat.entries.forEachIndexed { i, f ->
                    SegmentedButton(
                        selected = editing.format == f,
                        onClick = { edit { it.withFormat(f) } },
                        enabled = enabled,
                        shape = SegmentedButtonDefaults.itemShape(i, OutputFormat.entries.size),
                        // No check mark: the fill shows the choice, and the labels need the width.
                        icon = {},
                        modifier = Modifier.testTag(Tags.format(f)),
                    ) { Text(FormInput.formatOptionLabel(f, editing.info), maxLines = 1) }
                }
            }
        }
    }
}
