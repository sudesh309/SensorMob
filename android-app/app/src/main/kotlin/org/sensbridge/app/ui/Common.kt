package org.sensbridge.app.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material3.Card
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.sensbridge.app.Series
import org.sensbridge.core.DeviceType
import org.sensbridge.core.LinkState
import org.sensbridge.core.PeerInfo
import org.sensbridge.core.SensorInfo
import org.sensbridge.core.SensorState
import org.sensbridge.core.SensorType
import org.sensbridge.core.Transport
import java.util.Locale
import kotlin.math.abs

@Composable
fun Page(content: LazyListScope.() -> Unit) = LazyColumn(
    Modifier.fillMaxWidth(),
    contentPadding = PaddingValues(16.dp),
    verticalArrangement = Arrangement.spacedBy(12.dp),
    content = content,
)

@Composable
fun Section(title: String, content: @Composable ColumnScope.() -> Unit) = Card(Modifier.fillMaxWidth()) {
    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(title, style = MaterialTheme.typography.titleMedium)
        content()
    }
}

/** A long value moves below its name instead of squeezing it. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun Fact(name: String, value: String?) = FlowRow(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
    Text(name, Modifier.padding(end = 16.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
    Text(value ?: "not reported", fontWeight = FontWeight.Medium)
}

@Composable
fun Hint(text: String) = Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)

@Composable
fun Problem(text: String) = Text(text, color = MaterialTheme.colorScheme.error)

@Composable
fun Toggle(title: String, detail: String?, on: Boolean, enabled: Boolean = true, change: (Boolean) -> Unit) = ListItem(
    supportingContent = detail?.let { { Text(it) } },
    colors = ListItemDefaults.colors(containerColor = Color.Transparent),
    trailingContent = { Switch(on, change, Modifier.semantics { contentDescription = title }, enabled = enabled) },
) { Text(title) }

/** Display does not need every sample: about ten pictures per second are enough. */
@Composable
fun rememberLive(series: Series): State<Series.Snapshot> = produceState(series.snapshot(), series) {
    while (true) {
        value = series.snapshot()
        delay(100)
    }
}

val lineColors = listOf(
    Color(0xFF2A78C8), Color(0xFFC4552D), Color(0xFF2E8B57), Color(0xFF8A5BB5), Color(0xFFB58900), Color(0xFF5C6B73),
)

/** One line per channel over time. Shows the numbers' range beside it. */
@Composable
fun LineChart(times: LongArray, values: List<DoubleArray>, channels: List<String>, modifier: Modifier = Modifier) {
    val finite = values.asSequence().flatMap { it.asSequence() }.filter(Double::isFinite)
    val low = finite.minOrNull()
    val high = finite.maxOrNull()
    if (low == null || high == null || times.size < 2) return Hint("No readings yet")
    val span = (high - low).takeIf { it > 0 } ?: maxOf(abs(high), 1.0)
    val axis = MaterialTheme.colorScheme.outlineVariant
    val seconds = (times.last() - times.first()) / 1e9
    Column(modifier) {
        Text(number(high), style = MaterialTheme.typography.labelSmall)
        Canvas(
            Modifier.fillMaxWidth().height(140.dp)
                .semantics { contentDescription = "Chart from ${number(low)} to ${number(high)} over ${number(seconds)} seconds" },
        ) {
            drawLine(axis, center.copy(x = 0f, y = size.height), center.copy(x = size.width, y = size.height))
            drawLine(axis, center.copy(x = 0f, y = 0f), center.copy(x = size.width, y = 0f))
            val total = (times.last() - times.first()).coerceAtLeast(1).toDouble()
            channels.indices.take(lineColors.size).forEach { c ->
                val path = Path()
                var pen = false
                values.forEachIndexed { i, v ->
                    val y = v.getOrNull(c)
                    if (y == null || !y.isFinite()) { pen = false; return@forEachIndexed }
                    val px = ((times[i] - times.first()) / total * size.width).toFloat()
                    val py = ((high - y) / span * size.height).toFloat()
                    if (pen) path.lineTo(px, py) else path.moveTo(px, py)
                    pen = true
                }
                drawPath(path, lineColors[c], style = Stroke(2.dp.toPx()))
            }
        }
        Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
            Text(number(low), style = MaterialTheme.typography.labelSmall)
            Text("${number(seconds)} s", style = MaterialTheme.typography.labelSmall)
        }
        if (channels.size > 1) Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            channels.take(lineColors.size).forEachIndexed { i, n -> Text(n, color = lineColors[i], style = MaterialTheme.typography.labelMedium) }
        }
    }
}

fun number(v: Double): String = when {
    !v.isFinite() -> "–"
    v != 0.0 && (abs(v) >= 1e6 || abs(v) < 1e-3) -> String.format(Locale.getDefault(), "%.3e", v)
    abs(v) >= 100 -> String.format(Locale.getDefault(), "%.1f", v)
    else -> String.format(Locale.getDefault(), "%.3f", v)
}

fun bytes(b: ULong): String = when {
    b >= 1_000_000_000u -> String.format(Locale.getDefault(), "%.2f GB", b.toDouble() / 1e9)
    b >= 1_000_000u -> String.format(Locale.getDefault(), "%.1f MB", b.toDouble() / 1e6)
    else -> String.format(Locale.getDefault(), "%.1f kB", b.toDouble() / 1e3)
}

fun rate(bps: ULong): String =
    if (bps >= 1_000_000u) String.format(Locale.getDefault(), "%.1f Mbit/s", bps.toDouble() / 1e6) else String.format(Locale.getDefault(), "%.1f kbit/s", bps.toDouble() / 1e3)
fun millis(ns: ULong) = "${number(ns.toDouble() / 1e6)} ms"
fun duration(ms: ULong): String = (ms / 1000u).toLong().let { "%d:%02d:%02d".format(it / 3600, it / 60 % 60, it % 60) }

fun SensorType.label(): String = when (this) {
    is SensorType.Other -> name.replace('_', ' ')
    else -> this::class.simpleName.orEmpty().replace(Regex("(?<=[a-z])(?=[A-Z])"), " ").lowercase()
}.replaceFirstChar(Char::uppercase)

fun DeviceType.label() = when (this) {
    DeviceType.ANDROID -> "Android"
    DeviceType.RASPBERRY_PI -> "Raspberry Pi"
    DeviceType.ARDUINO_UNO_Q -> "Arduino UNO Q"
    DeviceType.GENERIC_LINUX -> "Linux"
    DeviceType.SIMULATOR -> "Simulator"
}

fun Transport.label() = when (this) {
    Transport.WIFI -> "Wi-Fi"
    Transport.BLUETOOTH_CLASSIC -> "Bluetooth"
    Transport.BLUETOOTH_LE -> "Bluetooth LE"
}

/** Limits chosen for sensor streams: beyond them delays or gaps become noticeable. */
fun PeerInfo.quality(): String = when {
    state != LinkState.CONNECTED -> state.label()
    lossPermille > 50u || (rttNs ?: 0u) > 500_000_000u || queuePermille > 800u -> "Poor"
    lossPermille > 10u || (rttNs ?: 0u) > 150_000_000u || queuePermille > 400u -> "Fair"
    else -> "Good"
}

fun percent(permille: UInt) = String.format(Locale.getDefault(), "%.1f %%", permille.toInt() / 10.0)

fun LinkState.label() = when (this) {
    LinkState.DISCONNECTED -> "Not connected"
    LinkState.CONNECTING -> "Connecting"
    LinkState.CONNECTED -> "Connected"
    LinkState.RECONNECTING -> "Reconnecting"
    LinkState.FAILED -> "Failed"
}

fun SensorState.label() = when (this) {
    SensorState.AVAILABLE -> "Available"
    SensorState.ACTIVE -> "Active"
    SensorState.INACTIVE -> "Inactive"
    SensorState.UNSUPPORTED -> "Not supported"
    SensorState.TEMPORARILY_UNAVAILABLE -> "Temporarily unavailable"
    SensorState.FAULTED -> "Faulted"
}

val SensorInfo.isMicrophone get() = kind == SensorType.Microphone
fun SensorInfo.title() = if (simulated) "$name (simulated)" else name
val SensorInfo.usable get() = state != SensorState.UNSUPPORTED

/** Rates to offer, within what the sensor reports. */
fun SensorInfo.rateChoices(): List<Double> {
    if (discreteRatesHz.isNotEmpty()) return discreteRatesHz
    val max = maxRateHz ?: 10.0
    val steps = listOf(0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 25.0, 50.0, 100.0, 200.0, 400.0)
    return (steps.filter { it >= (minRateHz ?: 0.0) && it < max } + max).distinct()
}
/** For a microphone: enough for speech at a third of the data of 48 kHz. */
fun SensorInfo.defaultRate() = rateChoices().let { r ->
    if (isMicrophone) r.firstOrNull { it >= 16_000 } ?: r.last() else r.lastOrNull { it <= 10 } ?: r.first()
}
fun rateLabel(hz: Double) = "${number(hz).trimEnd('0').trimEnd('.', ',')} Hz"
