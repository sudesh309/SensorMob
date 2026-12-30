package org.sensbridge.app.ui

import android.Manifest.permission
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.sensbridge.app.Bridge
import org.sensbridge.app.LiveValues
import org.sensbridge.app.device.Microphones
import org.sensbridge.app.device.PhoneSensors
import org.sensbridge.core.*
import java.util.Locale

/** Asks for what a sensor needs, then runs [action] whatever the answer; the core reports a refusal. */
@Composable
fun rememberSensorStart(action: (UInt, Double) -> Unit): (UInt, Double) -> Unit {
    var waiting by rememberSaveable { mutableStateOf<String?>(null) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        waiting?.split(' ')?.let { (id, rate) -> action(id.toUInt(), rate.toDouble()) }
        waiting = null
    }
    return { id, rate ->
        val need = buildList {
            if (id == PhoneSensors.LOCATION) { add(permission.ACCESS_FINE_LOCATION); add(permission.ACCESS_COARSE_LOCATION) }
            if (Microphones.isMicrophone(id)) add(permission.RECORD_AUDIO)
            if (Build.VERSION.SDK_INT >= 33) add(permission.POST_NOTIFICATIONS)
        }
        if (need.isEmpty()) action(id, rate) else {
            waiting = "$id $rate"
            ask.launch(need.toTypedArray())
        }
    }
}

@Composable
fun PhoneSensorsScreen(b: Bridge, go: (String) -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    val start = rememberSensorStart { id, rate -> b.enableSensor(id, rate) }
    val sensors = s.own?.sensors.orEmpty()

    @Composable
    fun Entry(x: SensorInfo) = Section(x.title()) {
        Toggle(x.kind.label(), x.state.label() + (x.currentRateHz?.let { ", ${rateLabel(it)}${if (x.isMicrophone) "" else " requested"}" } ?: ""), b.enabledRate(x.id) != null) {
            if (it) start(x.id, x.defaultRate()) else b.enableSensor(x.id, null)
        }
        x.error?.let { Problem(it) }
        if (x.isMicrophone && x.state == SensorState.ACTIVE) LiveChart(b, LiveValues.OWN, streamOfSensor(x.id), x)
        TextButton({ go("sensor/${LiveValues.OWN}/${x.id}") }) { Text("Details and rate") }
    }

    Page {
        item { Hint("A sensor or microphone switched on here runs for display and recording. It is sent to a device only if you choose so there.") }
        item { Text("Microphones", style = MaterialTheme.typography.titleLarge) }
        if (sensors.none { it.isMicrophone }) item { Hint("Android reports no microphone.") }
        items(sensors.filter { it.isMicrophone }, { it.id.toLong() }) { Entry(it) }
        item { Text("Other sensors", style = MaterialTheme.typography.titleLarge) }
        items(sensors.filter { it.usable && !it.isMicrophone }, { it.id.toLong() }) { Entry(it) }
        val rest = sensors.filterNot { it.usable }
        if (rest.isNotEmpty()) item {
            Section("Listed by Android, not usable here") { rest.forEach { Fact(it.name, it.error) } }
        }
    }
}

/** Description, configuration and live view of one sensor of the phone or of a device. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SensorScreen(b: Bridge, device: String, id: UInt) {
    val s by b.state.collectAsStateWithLifecycle()
    val own = device == LiveValues.OWN
    val x = (if (own) s.own else s.details[device])?.sensors?.find { it.id == id } ?: return Hint("This sensor is not available now.")
    var rate by rememberSaveable { mutableDoubleStateOf(x.currentRateHz ?: x.defaultRate()) }
    val start = rememberSensorStart { sensor, r -> b.enableSensor(sensor, r) }
    val stream = streamOfSensor(id)
    val on = if (own) b.enabledRate(id) != null else s.peer(device)?.incoming?.any { it.stream == stream } == true
    fun apply(r: Double) = if (own) start(id, r) else b.act { subscribeSensor(device, id, r) }.let { }
    fun stop() = if (own) b.enableSensor(id, null) else b.act { unsubscribe(device, stream) }
    Page {
        item {
            Section(x.title()) {
                LiveChart(b, device, stream, x)
                Fact("Status", x.state.label())
                x.error?.let { Problem(it) }
            }
        }
        item {
            Section("Rate") {
                if (own && x.maxRateHz == null) Hint("This sensor reports changes only; it has no fixed rate.")
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    x.rateChoices().forEach { r ->
                        FilterChip(rate == r, { rate = r; if (on) apply(r) }, { Text(rateLabel(r)) })
                    }
                }
                val possible = x.usable && (own || s.connected(device))
                if (on) Button({ stop() }) { Text("Stop") } else Button({ apply(rate) }, enabled = possible) { Text("Start") }
            }
        }
        if (own && x.isMicrophone) item {
            // Read again when the state changes: some of it is only known while recording.
            val facts by produceState(listOf<Pair<String, String>>(), x) { value = withContext(Dispatchers.IO) { b.microphones.facts(id) } }
            Section("Physical microphones") {
                Hint("A phone may combine several microphones into one. This is what Android reports about them.")
                if (facts.isEmpty()) Hint("Nothing.")
                facts.forEach { (name, value) -> Fact(name, value) }
            }
        }
        item {
            Section("Description") {
                Fact("Kind", x.kind.label())
                Fact("Manufacturer", x.vendor)
                Fact("Version", x.version?.toString())
                Fact("Unit", x.unit.ifEmpty { "none" })
                Fact("Values", x.channels.joinToString())
                Fact("Format", if (x.isMicrophone) "uncompressed, 16 bit" else x.valueType.name.lowercase())
                Fact("Smallest value", x.rangeMin?.let(::number))
                Fact("Largest value", x.rangeMax?.let(::number))
                Fact("Resolution", x.resolution?.let(::number))
                Fact("Power", x.powerMa?.let { "${number(it)} mA" })
                Fact("Rates", if (x.maxRateHz == null) null else if (x.discreteRatesHz.isNotEmpty()) x.discreteRatesHz.joinToString { rateLabel(it) } else "${x.minRateHz?.let(::number) ?: "?"} to ${number(x.maxRateHz!!)} Hz")
                Fact("Read through", x.method.name.lowercase().replace('_', ' '))
                Fact("Clock", x.clock.name.lowercase().replace('_', ' '))
                if (x.simulated) Problem("Simulated: these are not measurements.")
            }
        }
    }
}

@Composable
fun LiveChart(b: Bridge, device: String, stream: UInt, x: SensorInfo) {
    val live by rememberLive(b.live.series(device, stream))
    LineChart(live.times, live.values, x.channels)
    if (x.isMicrophone) return live.last?.let { v ->
        Text(x.channels.zip(v.toList()).joinToString("   ") { (c, y) -> if (x.channels.size == 1) level(y) else "$c ${level(y)}" })
        Hint("Loudness. 0 dB is the loudest sound that can be stored.")
    } ?: Unit
    live.last?.let { v ->
        Text(x.channels.zip(v.toList()).joinToString("   ") { (c, y) -> if (x.channels.size == 1) "${number(y)} ${x.unit}" else "$c ${number(y)}" })
        live.rateHz?.let { Hint("${number(it)} Hz measured") }
    }
}

private fun level(db: Double) = String.format(Locale.getDefault(), "%.0f dB", db)

@Composable
fun LiveScreen(b: Bridge, go: (String) -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    val own = s.own?.sensors.orEmpty().filter { it.state == SensorState.ACTIVE }
    val remote = s.peers.filter { it.state == LinkState.CONNECTED }.flatMap { p ->
        p.incoming.mapNotNull { i -> s.details[p.id]?.sensors?.find { streamOfSensor(it.id) == i.stream }?.let { Triple(p, i, it) } }
    }
    Page {
        if (own.isEmpty() && remote.isEmpty()) item {
            Hint("Nothing is running. Switch on a phone sensor or choose a sensor of a connected device.")
            TextButton({ go("sensors") }) { Text("Sensors and microphones") }
            TextButton({ go("devices") }) { Text("Devices") }
        }
        items(own, { "own-${it.id}" }) { x -> Section("Phone: ${x.title()}") { LiveChart(b, LiveValues.OWN, streamOfSensor(x.id), x) } }
        items(remote, { (p, i, _) -> "${p.id}-${i.stream}" }) { (p, i, x) ->
            Section("${p.name}: ${x.title()}") {
                LiveChart(b, p.id, i.stream, x)
                if (i.missing > 0u) Problem("${i.missing} of ${i.received + i.missing} readings were lost on the way")
            }
        }
    }
}
