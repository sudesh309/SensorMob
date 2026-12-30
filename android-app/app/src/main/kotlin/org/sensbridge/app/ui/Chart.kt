package org.sensbridge.app.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.sensbridge.app.Series
import java.util.Locale
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.log10
import kotlin.math.pow
import kotlin.math.roundToInt

/** Display does not need every sample: about ten pictures per second are enough. */
@Composable
fun rememberLive(series: Series): State<Series.Snapshot> = produceState(series.snapshot(), series) {
    while (true) {
        value = series.snapshot()
        delay(100)
    }
}

/** Round numbers around everything from [low] to [high]; at least two. */
internal fun ticks(low: Double, high: Double): List<Double> {
    val span = (high - low).takeIf { it > 0 } ?: maxOf(abs(high) / 5, 1e-3)
    val rough = span / 4
    val unit = 10.0.pow(floor(log10(rough)))
    val step = unit * listOf(1.0, 2.0, 5.0, 10.0).first { it * unit >= rough * 0.999 }
    val first = floor(low / step + 1e-9)
    val last = maxOf(ceil(high / step - 1e-9), first + 1)
    return (0..(last - first).roundToInt()).map { (first + it) * step }
}

/** As many decimals as fit the scale, so that a changing value keeps its length. */
internal fun decimals(step: Double, more: Int = 0) = (more - floor(log10(step) + 1e-9).toInt()).coerceIn(0, 6)
internal fun fixed(v: Double, decimals: Int): String = when {
    !v.isFinite() -> "–"
    abs(v) >= 1e6 -> number(v)
    // Without this a value just below zero reads "-0.0".
    else -> String.format(Locale.getDefault(), "%.${decimals}f", (v * 10.0.pow(decimals)).let { if (abs(it) < 0.5) 0.0 else v })
}

/**
 * One line per channel over time. The latest values stand below as text; touching the
 * chart shows those of another moment. [live]: the right edge is now.
 */
@Composable
fun LineChart(times: LongArray, values: List<DoubleArray>, channels: List<String>, unit: String, live: Boolean, note: String? = null, say: ((Double) -> String)? = null) {
    val n = minOf(times.size, values.size)
    var low = Double.POSITIVE_INFINITY
    var high = Double.NEGATIVE_INFINITY
    for (i in 0 until n) for (v in values[i]) if (v.isFinite()) { low = minOf(low, v); high = maxOf(high, v) }
    if (n < 2 || low > high) return Hint(if (live) "Waiting for readings…" else "Too few readings for a chart.")
    val scale = ticks(low, high)
    val step = scale[1] - scale[0]
    val total = (times[n - 1] - times[0]).coerceAtLeast(1)
    var touched by remember { mutableStateOf<Float?>(null) } // 0 to 1
    val at = touched?.let { f -> nearest(times, n, times[0] + (f * total.toDouble()).toLong()) }
    val shown = values[at ?: (n - 1)]
    val text: (Double) -> String = say ?: { fixed(it, decimals(step, 2)) + if (unit.isEmpty()) "" else " $unit" }

    val colors = colors
    val axis = MaterialTheme.colorScheme.outlineVariant
    val ink = MaterialTheme.colorScheme.onSurfaceVariant
    val labels = rememberTextMeasurer()
    val style = MaterialTheme.typography.labelSmall.digits().copy(color = ink)
    val marks = scale.map { labels.measure(fixed(it, decimals(step)), style) }
    val lines = channels.indices.take(colors.lines.size)
    val seconds = total / 1e9
    val left = marks.maxOf { it.size.width } + with(LocalDensity.current) { 8.dp.toPx() }
    val plotLeft by rememberUpdatedState(left)
    val name = "Chart over ${number(seconds)} seconds, from ${text(low)} to ${text(high)}"

    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Canvas(
            Modifier.fillMaxWidth().height(168.dp).semantics { contentDescription = name }
                .pointerInput(live) {
                    detectTapGestures(onPress = { touched = fraction(it.x - plotLeft, size.width - plotLeft); if (tryAwaitRelease() && live) touched = null })
                }
                .pointerInput(live) {
                    detectHorizontalDragGestures(onDragEnd = { if (live) touched = null }, onDragCancel = { if (live) touched = null }) { c, _ -> touched = fraction(c.position.x - plotLeft, size.width - plotLeft) }
                },
        ) {
            val top = marks.last().size.height / 2f
            val bottom = size.height - top - 4.dp.toPx()
            val right = size.width - 6.dp.toPx() // room for the dots at the end
            fun x(i: Int) = left + ((times[i] - times[0]) / total.toDouble() * (right - left)).toFloat()
            fun y(v: Double) = bottom - ((v - scale.first()) / (scale.last() - scale.first()) * (bottom - top)).toFloat()
            scale.forEachIndexed { i, v ->
                drawLine(axis, Offset(left, y(v)), Offset(size.width, y(v)), 1.dp.toPx())
                drawText(marks[i], topLeft = Offset(left - 8.dp.toPx() - marks[i].size.width, y(v) - marks[i].size.height / 2f))
            }
            for (c in lines) {
                val path = Path()
                var pen = false
                var start = 0f
                var end = 0f
                for (i in 0 until n) {
                    val v = values[i].getOrNull(c)
                    if (v == null || !v.isFinite()) { pen = false; continue }
                    if (pen) path.lineTo(x(i), y(v)) else { path.moveTo(x(i), y(v)); if (i == 0) start = x(i) }
                    pen = true
                    end = x(i)
                }
                if (lines.size == 1 && values.all { it.getOrNull(c)?.isFinite() == true }) {
                    val area = Path().apply { addPath(path); lineTo(end, bottom); lineTo(start, bottom); close() }
                    drawPath(area, colors.lines[c], alpha = 0.1f)
                }
                drawPath(path, colors.lines[c], style = Stroke(2.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round))
            }
            val moment = at ?: (n - 1)
            if (at != null) drawLine(ink, Offset(x(at), top), Offset(x(at), bottom), 1.dp.toPx())
            for (c in lines) shown.getOrNull(c)?.takeIf(Double::isFinite)?.let {
                drawCircle(colors.card, 6.dp.toPx(), Offset(x(moment), y(it)))
                drawCircle(colors.lines[c], 4.dp.toPx(), Offset(x(moment), y(it)))
            }
        }
        FlowRow(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}, Arrangement.spacedBy(16.dp), Arrangement.spacedBy(4.dp)) {
            for (c in lines) Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                val value = shown.getOrNull(c)?.let(text) ?: "–"
                if (lines.size == 1) Text(value, style = MaterialTheme.typography.headlineSmall.digits()) else {
                    Box(Modifier.size(10.dp).background(colors.lines[c], CircleShape))
                    Text(channels[c], color = ink, style = MaterialTheme.typography.bodyMedium)
                    Text(value, style = MaterialTheme.typography.titleSmall.digits())
                }
            }
        }
        val age = at?.let { if (live) (times[n - 1] - times[it]) / 1e9 else (times[it] - times[0]) / 1e9 }
        val span = when {
            age != null -> if (live) "${fixed(age, 1)} s ago" else "At ${fixed(age, 1)} s"
            live -> "Last ${fixed(seconds, if (seconds < 10) 1 else 0)} s"
            else -> "At the end, after ${fixed(seconds, 1)} s"
        }
        Hint(listOfNotNull(span, note).joinToString(DOT))
    }
}

private fun fraction(x: Float, width: Float) = (x / width.coerceAtLeast(1f)).coerceIn(0f, 1f)

private fun nearest(times: LongArray, n: Int, t: Long): Int {
    val i = times.binarySearch(t, 0, n)
    if (i >= 0) return i
    val next = (-i - 1).coerceIn(0, n - 1)
    return if (next > 0 && t - times[next - 1] < times[next] - t) next - 1 else next
}

/** How loud it is now: one bar per channel, from -60 dB to the loudest sound that can be stored. */
@Composable
fun LevelMeter(channels: List<String>, db: DoubleArray?) = Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
    channels.forEachIndexed { c, name ->
        val v = db?.getOrNull(c)
        Row(
            Modifier.fillMaxWidth().semantics(mergeDescendants = true) { contentDescription = "Loudness" + if (channels.size > 1) " $name" else "" },
            Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
        ) {
            if (channels.size > 1) Text(name, Modifier.width(48.dp), MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium)
            Box(Modifier.weight(1f).height(8.dp).background(MaterialTheme.colorScheme.surfaceContainerHighest, CircleShape)) {
                val part = ((v ?: -60.0) / 60 + 1).coerceIn(0.0, 1.0).toFloat()
                if (part > 0) Box(Modifier.fillMaxWidth(part).fillMaxHeight().background(MaterialTheme.colorScheme.primary, CircleShape))
            }
            Text(v?.let(::level) ?: "–", Modifier.width(56.dp), style = MaterialTheme.typography.labelLarge.digits())
        }
    }
}

fun level(db: Double) = String.format(Locale.getDefault(), "%.0f dB", db)
