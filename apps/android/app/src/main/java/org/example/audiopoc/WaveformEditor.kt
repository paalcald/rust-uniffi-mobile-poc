package org.example.audiopoc

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import org.example.audiocore.Waveform
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

/** Vertical layout of the editor, top to bottom: time ruler, waveform, handle grips. */
private val RulerHeight = 20.dp
private val GripBand = 28.dp

/** Horizontal inset of the timeline, so handles at the very start or end stay grabbable. */
private val TimelineInset = 14.dp

/** How close a touch must be to a handle (or a cut) to grab (or remove) it. */
private val TouchRadius = 24.dp

/** Maps between timeline milliseconds and x pixels within the canvas. */
private class Timeline(width: Float, private val inset: Float, private val durationMs: Long) {
    private val span = (width - 2 * inset).coerceAtLeast(1f)

    fun x(ms: Long): Float = inset + span * ms.coerceIn(0, durationMs) / durationMs.coerceAtLeast(1)

    fun ms(x: Float): Long = ((x - inset) / span * durationMs).toLong().coerceIn(0, durationMs)

    fun msPer(px: Float): Long = (px / span * durationMs).toLong()
}

/**
 * The waveform editor: draws the source waveform, the clip with its
 * handles, the cuts and the sections with effects, the processed preview
 * over the clip and the playhead; turns taps and drags into edits.
 *
 * [playheadMs] is the position in the preview, which starts at the clip start.
 * It is read only while drawing, so playback redraws without recomposing.
 */
@Composable
fun WaveformEditor(
    editing: Screen.Editing,
    playheadMs: State<Long?>,
    enabled: Boolean,
    onTap: (ms: Long, toleranceMs: Long) -> Unit,
    onMoveHandle: (Handle, Long) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val labelStyle = MaterialTheme.typography.labelSmall
    val text = rememberTextMeasurer()
    val source = editing.waveform
    val processed = editing.preview.rendered?.processed
    val current by rememberUpdatedState(editing)
    val tap by rememberUpdatedState(onTap)
    val move by rememberUpdatedState(onMoveHandle)

    Canvas(
        modifier
            .testTag(Tags.WAVEFORM)
            .semantics {
                contentDescription = "Waveform"
                stateDescription = describe(editing)
            }
            .pointerInput(enabled) {
                if (!enabled) return@pointerInput
                detectTapGestures { o ->
                    val t = Timeline(size.width.toFloat(), TimelineInset.toPx(), current.durationMs)
                    tap(t.ms(o.x), t.msPer(TouchRadius.toPx()))
                }
            }
            .pointerInput(enabled) {
                if (!enabled) return@pointerInput
                var grabbed: Handle? = null
                detectHorizontalDragGestures(
                    onDragStart = { o ->
                        val t = Timeline(size.width.toFloat(), TimelineInset.toPx(), current.durationMs)
                        val clip = current.clip
                        val (startX, endX) = t.x(clip.startMs) to t.x(clip.endMs)
                        val handle = if (abs(o.x - startX) <= abs(o.x - endX)) Handle.START else Handle.END
                        val x = if (handle == Handle.START) startX else endX
                        // o is where the drag was recognised, a touch slop past the touch-down point.
                        grabbed = handle.takeIf { abs(o.x - x) <= TouchRadius.toPx() + viewConfiguration.touchSlop }
                    },
                    onDragEnd = { grabbed = null },
                    onDragCancel = { grabbed = null },
                    onHorizontalDrag = { change, _ ->
                        val handle = grabbed ?: return@detectHorizontalDragGestures
                        change.consume()
                        val t = Timeline(size.width.toFloat(), TimelineInset.toPx(), current.durationMs)
                        // The handle follows the finger, like a slider thumb.
                        move(handle, t.ms(change.position.x))
                    },
                )
            },
    ) {
        val t = Timeline(size.width, TimelineInset.toPx(), editing.durationMs)
        val top = RulerHeight.toPx()
        val bottom = size.height - GripBand.toPx()
        val clipStartX = t.x(editing.clip.startMs)
        val clipEndX = t.x(editing.clip.endMs)

        drawRuler(t, editing.durationMs, top, colors, text, labelStyle)
        drawSections(t, editing, top, bottom, colors, text, labelStyle)

        // Source waveform: full color inside the clip, muted outside. With a
        // processed preview, the source turns into a ghost behind it.
        val inside = if (processed != null) colors.primary.copy(alpha = 0.22f) else colors.primary
        drawPeaks(source, t.x(0), t.x(editing.durationMs), top, bottom) { x ->
            if (x in clipStartX..clipEndX) inside else colors.outline.copy(alpha = 0.45f)
        }
        processed?.let { p ->
            val endMs = editing.clip.startMs + editing.preview.rendered!!.info.durationMs.toLong()
            drawPeaks(p, clipStartX, t.x(endMs), top, bottom) { colors.tertiary }
        }

        // Dim what the clip leaves out.
        val scrim = colors.surfaceContainerLow.copy(alpha = 0.55f)
        drawRect(scrim, Offset(0f, top), Size(clipStartX, bottom - top))
        drawRect(scrim, Offset(clipEndX, top), Size(size.width - clipEndX, bottom - top))

        editing.cuts.forEach { drawCut(t.x(it), top, bottom, colors.error) }
        playheadMs.value?.let { drawPlayhead(t.x(editing.clip.startMs + it), top, bottom, colors.onSurface) }
        drawHandles(editing, clipStartX, clipEndX, top, bottom, colors, text, labelStyle)
    }
}

/** A spoken summary, also what UI tests read. */
private fun describe(e: Screen.Editing): String = buildString {
    append("Clip ${FormInput.formatClock(e.clip.startMs)} to ${FormInput.formatClock(e.clip.endMs)}. ")
    append(if (e.cuts.isEmpty()) "No cuts. " else "Cuts at ${e.cuts.joinToString { FormInput.formatClock(it) }}. ")
    append("Section ${e.selected + 1} of ${e.sections.size} selected.")
    if (e.preview.rendered != null) append(" Processed preview shown.")
}

/** Second marks along the top, spaced at least ~56 dp apart. */
private fun DrawScope.drawRuler(
    t: Timeline,
    durationMs: Long,
    bottom: Float,
    colors: ColorScheme,
    text: TextMeasurer,
    style: TextStyle,
) {
    val minGap = t.msPer(56.dp.toPx())
    val step = listOf(100L, 250L, 500L, 1_000L, 2_000L, 5_000L, 10_000L, 15_000L).firstOrNull { it >= minGap } ?: 30_000L
    val tick = colors.outlineVariant
    var ms = 0L
    while (ms <= durationMs) {
        val x = t.x(ms)
        drawLine(tick, Offset(x, bottom - 5.dp.toPx()), Offset(x, bottom), strokeWidth = 1.dp.toPx())
        val label = if (step >= 1_000) "${ms / 1000}s" else "${ms / 1000.0}s"
        val layout = text.measure(label, style.copy(color = colors.onSurfaceVariant))
        val lx = (x + 3.dp.toPx()).coerceAtMost(size.width - layout.size.width)
        drawText(layout, topLeft = Offset(lx, bottom - 5.dp.toPx() - layout.size.height + 2.dp.toPx()))
        ms += step
    }
}

/** Sections with effects get a tinted band and badges; the selected section (once there are cuts) an outline. */
private fun DrawScope.drawSections(
    t: Timeline,
    e: Screen.Editing,
    top: Float,
    bottom: Float,
    colors: ColorScheme,
    text: TextMeasurer,
    style: TextStyle,
) {
    e.sections.zip(e.effects).forEachIndexed { i, (span, fx) ->
        val (x0, x1) = t.x(span.startMs) to t.x(span.endMs)
        if (fx.any) {
            drawRect(colors.secondaryContainer.copy(alpha = 0.7f), Offset(x0, top), Size(x1 - x0, bottom - top))
            // Badges stack down the band's left edge, so narrow sections fit them too.
            var by = top + 4.dp.toPx()
            listOfNotNull("HP".takeIf { fx.highPass }, "Gate".takeIf { fx.gate }).forEach { badge ->
                val layout = text.measure(badge, style.copy(color = colors.onSecondary, fontWeight = FontWeight.Bold))
                val w = layout.size.width + 8.dp.toPx()
                val h = layout.size.height + 2.dp.toPx()
                if (x0 + w + 4.dp.toPx() <= x1) {
                    drawRoundRect(colors.secondary, Offset(x0 + 4.dp.toPx(), by), Size(w, h), CornerRadius(4.dp.toPx()))
                    drawText(layout, topLeft = Offset(x0 + 8.dp.toPx(), by + 1.dp.toPx()))
                }
                by += h + 3.dp.toPx()
            }
        }
        if (i == e.selected && e.cuts.isNotEmpty()) {
            val stroke = 2.dp.toPx()
            drawRect(colors.secondary.copy(alpha = 0.08f), Offset(x0, top), Size(x1 - x0, bottom - top))
            drawRoundRect(
                colors.secondary,
                Offset(x0 + stroke / 2, top + stroke / 2),
                Size(x1 - x0 - stroke, bottom - top - stroke),
                CornerRadius(6.dp.toPx()),
                style = androidx.compose.ui.graphics.drawscope.Stroke(stroke),
            )
        }
    }
}

/**
 * Draws a min/max waveform between [x0] and [x1]: one vertical bar per
 * pixel column, each spanning the extremes of the buckets that fall into it.
 */
private fun DrawScope.drawPeaks(w: Waveform, x0: Float, x1: Float, top: Float, bottom: Float, color: (Float) -> Color) {
    val n = w.mins.size
    val columns = (x1 - x0).toInt()
    if (n == 0 || columns <= 0) return
    val mid = (top + bottom) / 2
    val half = (bottom - top) / 2 * 0.92f
    val minBar = 1.dp.toPx()
    for (c in 0 until columns) {
        val from = (c.toLong() * n / columns).toInt()
        val to = max(from + 1, ((c + 1).toLong() * n / columns).toInt()).coerceAtMost(n)
        var lo = 1f
        var hi = -1f
        for (b in from until to) {
            lo = min(lo, w.mins[b])
            hi = max(hi, w.maxs[b])
        }
        val x = x0 + c + 0.5f
        val yTop = mid - hi * half
        val yBottom = max(mid - lo * half, yTop + minBar)
        drawLine(color(x), Offset(x, yTop), Offset(x, yBottom), strokeWidth = 1.2f)
    }
}

private fun DrawScope.drawCut(x: Float, top: Float, bottom: Float, color: Color) {
    drawLine(
        color,
        Offset(x, top),
        Offset(x, bottom),
        strokeWidth = 1.5.dp.toPx(),
        pathEffect = PathEffect.dashPathEffect(floatArrayOf(5.dp.toPx(), 3.dp.toPx())),
    )
    val s = 5.dp.toPx()
    val marker = Path().apply {
        moveTo(x - s, top)
        lineTo(x + s, top)
        lineTo(x, top + s * 1.4f)
        close()
    }
    drawPath(marker, color)
}

private fun DrawScope.drawPlayhead(x: Float, top: Float, bottom: Float, color: Color) {
    drawLine(color, Offset(x, top), Offset(x, bottom), strokeWidth = 2.dp.toPx())
    drawCircle(color, radius = 4.dp.toPx(), center = Offset(x, top))
}

/** The clip edges: a line, a grip below the waveform and a time label beside each grip. */
private fun DrawScope.drawHandles(
    e: Screen.Editing,
    startX: Float,
    endX: Float,
    top: Float,
    bottom: Float,
    colors: ColorScheme,
    text: TextMeasurer,
    style: TextStyle,
) {
    val gripW = 14.dp.toPx()
    val gripH = 22.dp.toPx()
    val gripTop = bottom + 3.dp.toPx()
    for (x in listOf(startX, endX)) {
        drawLine(colors.primary, Offset(x, top), Offset(x, bottom), strokeWidth = 2.dp.toPx())
        drawRoundRect(colors.primary, Offset(x - gripW / 2, gripTop), Size(gripW, gripH), CornerRadius(gripW / 2))
        for (dx in listOf(-2.dp.toPx(), 2.dp.toPx())) {
            drawLine(colors.onPrimary, Offset(x + dx, gripTop + 6.dp.toPx()), Offset(x + dx, gripTop + gripH - 6.dp.toPx()), strokeWidth = 1.dp.toPx())
        }
    }
    val labelStyle = style.copy(color = colors.primary, fontWeight = FontWeight.Medium)
    val start = text.measure(FormInput.formatClock(e.clip.startMs), labelStyle)
    val end = text.measure(FormInput.formatClock(e.clip.endMs), labelStyle)
    val gap = gripW / 2 + 4.dp.toPx()
    // Inside the clip when there is room, outside otherwise.
    val roomy = endX - startX > start.size.width + end.size.width + 4 * gap
    val startLeft = if (roomy) startX + gap else startX - gap - start.size.width
    val endLeft = if (roomy) endX - gap - end.size.width else endX + gap
    val y = gripTop + (gripH - start.size.height) / 2
    drawText(start, topLeft = Offset(startLeft.coerceIn(0f, size.width - start.size.width), y))
    drawText(end, topLeft = Offset(endLeft.coerceIn(0f, size.width - end.size.width), y))
}
