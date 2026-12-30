package org.sensbridge.app.ui

import android.Manifest.permission
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.sensbridge.app.Bridge
import org.sensbridge.app.LiveValues
import org.sensbridge.app.R
import org.sensbridge.app.State
import org.sensbridge.app.device.Microphones
import org.sensbridge.app.device.PhoneSensors
import org.sensbridge.core.*

/** True if none of [any] is granted and Android would not even ask again. */
internal fun Context.blocked(any: List<String>): Boolean {
    val a = activity() ?: return false
    return any.none { ContextCompat.checkSelfPermission(a, it) == PackageManager.PERMISSION_GRANTED || ActivityCompat.shouldShowRequestPermissionRationale(a, it) }
}

private val location = listOf(permission.ACCESS_FINE_LOCATION, permission.ACCESS_COARSE_LOCATION)
private fun needs(sensor: UInt) = if (sensor == PhoneSensors.LOCATION) location else if (Microphones.isMicrophone(sensor)) listOf(permission.RECORD_AUDIO) else listOf()

/** Asks for what a sensor needs, then runs [action]; the core reports a refusal. If Android no longer asks, says what to do. */
@Composable
fun rememberSensorStart(action: (UInt, Double) -> Unit): (UInt, Double) -> Unit {
    val context = LocalContext.current
    var waiting by rememberSaveable { mutableStateOf<String?>(null) }
    var blocked by remember { mutableStateOf<String?>(null) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        waiting?.split(' ')?.let { (id, rate) ->
            val need = needs(id.toUInt())
            if (need.isNotEmpty() && context.blocked(need)) blocked = if (need == location) "location" else "microphone" else action(id.toUInt(), rate.toDouble())
        }
        waiting = null
    }
    blocked?.let { Blocked(it) { blocked = null } }
    return { id, rate ->
        val need = needs(id) + if (Build.VERSION.SDK_INT >= 33) listOf(permission.POST_NOTIFICATIONS) else listOf()
        if (need.isEmpty()) action(id, rate) else {
            waiting = "$id $rate"
            ask.launch(need.toTypedArray())
        }
    }
}

/** The devices that get this sensor of the phone. */
private fun State.receivers(sensor: UInt) = peers.filter { streamOfSensor(sensor) in it.outgoing }
/** A sensor also runs while it is only sent; its switch must not say "off" then. */
private fun Bridge.isOn(s: State, sensor: UInt) = enabledRate(sensor) != null || s.receivers(sensor).isNotEmpty()
/** Off is off: ends sending, too. */
private fun Bridge.switchOff(s: State, sensor: UInt) {
    s.receivers(sensor).forEach { p -> act { sendSensor(p.id, sensor, null, false) } }
    enableSensor(sensor, null)
}

private fun SensorInfo.now(on: Boolean, to: List<PeerInfo>) = when {
    state == SensorState.ACTIVE || on && state == SensorState.AVAILABLE -> (listOf("On") + listOfNotNull(currentRateHz?.let(::rateLabel)) + to.map { "sent to ${it.name}" }).joinToString(DOT)
    on || state != SensorState.AVAILABLE && state != SensorState.INACTIVE -> state.label()
    else -> "Off"
}

@Composable
fun PhoneSensorsScreen(b: Bridge, go: (String) -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    val start = rememberSensorStart { id, rate -> b.enableSensor(id, rate) }
    val sensors = s.own?.sensors.orEmpty()

    @Composable
    fun Entry(x: SensorInfo) {
        val on = b.isOn(s, x.id)
        val now = x.now(on, s.receivers(x.id))
        val sound = x.isMicrophone && x.state == SensorState.ACTIVE
        SwitchItem(
            x.title(), if (x.isMicrophone) now else x.kind.label() + DOT + now, x.kind.symbol(), on, open = { go("sensor/${LiveValues.OWN}/${x.id}") },
            below = if (x.error == null && !sound) null else { {
                x.error?.let { Problem(it) }
                if (sound) Loudness(b, streamOfSensor(x.id), x)
            } },
        ) { if (it) start(x.id, x.defaultRate()) else b.switchOff(s, x.id) }
    }

    Page {
        item { Hint("What you switch on runs for display and recording. It is sent to a device only if you choose so on that device's page. Tap a name for details and rate.", Modifier.padding(horizontal = 16.dp)) }
        item {
            Group("Microphones") {
                val all = sensors.filter { it.isMicrophone }
                if (all.isEmpty()) Item("No microphone", "Android reports none.", R.drawable.sym_mic)
                all.forEach { Entry(it) }
            }
        }
        val rest = sensors.filter { it.usable && !it.isMicrophone }.groupBy { it.kind.group() }
        listOf("Movement", "Position", "Surroundings", "Other sensors").forEach { name ->
            rest[name]?.let { all -> item(name) { Group(name) { all.forEach { Entry(it) } } } }
        }
        val not = sensors.filterNot { it.usable }
        if (not.isNotEmpty()) item { Section("Listed by Android, not usable here") { not.forEach { Fact(it.name, it.error) } } }
    }
}

/** Configuration, live view and description of one sensor of the phone or of a device. */
@Composable
fun SensorScreen(b: Bridge, device: String, id: UInt) {
    val s by b.state.collectAsStateWithLifecycle()
    val own = device == LiveValues.OWN
    val x = (if (own) s.own else s.details[device])?.sensors?.find { it.id == id }
        ?: return Page { item { Empty(R.drawable.sym_sensors, "Not available", "This sensor is not there now. It may be unplugged, or its device is not connected.") } }
    var rate by rememberSaveable { mutableDoubleStateOf(x.currentRateHz ?: x.defaultRate()) }
    val start = rememberSensorStart { sensor, r -> b.enableSensor(sensor, r) }
    val stream = streamOfSensor(id)
    val on = if (own) b.isOn(s, id) else s.peer(device)?.incoming?.any { it.stream == stream } == true
    fun apply(r: Double) = if (own) start(id, r) else b.act { subscribeSensor(device, id, r) }.let { }
    fun stop() = if (own) b.switchOff(s, id) else b.act { unsubscribe(device, stream) }.let { }
    Page {
        item {
            Group(null) {
                SwitchItem(
                    if (on) "On" else "Off", (listOf(if (own) "This phone" else s.details[device]?.name, x.kind.label()) + (if (own) s.receivers(id).map { "sent to ${it.name}" } else listOf())).joinToString(DOT), x.kind.symbol(), on,
                    enabled = on || x.usable && (own || s.connected(device)), below = x.error?.let { { Problem(it) } },
                ) { if (it) apply(rate) else stop() }
            }
        }
        item {
            Section(if (x.isMicrophone) "Loudness" else "Readings") {
                if (x.simulated) Simulated()
                if (on || x.state == SensorState.ACTIVE) {
                    LiveChart(b, device, stream, x)
                    Hint((if (x.isMicrophone) "0 dB is the loudest sound that can be stored. " else "") + "Touch the chart to read a value.")
                } else Hint("Switch it on to see its readings.")
            }
        }
        item {
            Section("Rate") {
                if (own && x.maxRateHz == null) Hint("This sensor reports changes only; it has no fixed rate.")
                Choices(null, x.rateChoices(), rate, ::rateLabel) { rate = it; if (on) apply(it) }
                Hint(if (x.isMicrophone) "16 kHz is enough for speech. A higher rate sounds better and takes more data." else "A higher rate shows faster changes and takes more battery and data.")
            }
        }
        if (own && x.isMicrophone) item {
            // Read again when the state changes: some of it is only known while recording.
            val facts by produceState(listOf<Pair<String, String>>(), x) { value = withContext(Dispatchers.IO) { b.microphones.facts(id) } }
            Section("Physical microphones") {
                Hint("A phone may combine several microphones into one. This is what Android reports about them.")
                if (facts.isEmpty()) Hint("It reports nothing.")
                facts.forEach { (name, value) -> Fact(name, value) }
            }
        }
        item {
            Section("Technical details") {
                Fact("Kind", x.kind.label())
                Fact("Manufacturer", x.vendor)
                Fact("Version", x.version?.toString())
                Fact("Unit", unitLabel(x.unit).ifEmpty { "none" })
                Fact("Values", x.channels.joinToString())
                Fact("Format", if (x.isMicrophone) "uncompressed, 16 bit" else x.valueType.name.lowercase())
                Fact("Smallest value", x.rangeMin?.let(::number))
                Fact("Largest value", x.rangeMax?.let(::number))
                Fact("Resolution", x.resolution?.let(::number))
                Fact("Power", x.powerMa?.let { "${number(it)} mA" })
                Fact("Rates", if (x.maxRateHz == null) null else if (x.discreteRatesHz.isNotEmpty()) x.discreteRatesHz.joinToString { rateLabel(it) } else "${x.minRateHz?.let(::number) ?: "?"} to ${number(x.maxRateHz!!)} Hz")
                Fact("Read through", x.method.name.lowercase().replace('_', ' '))
                Fact("Clock", x.clock.name.lowercase().replace('_', ' '))
            }
        }
    }
}

@Composable
private fun Loudness(b: Bridge, stream: UInt, x: SensorInfo) {
    val live by rememberLive(b.live.series(LiveValues.OWN, stream))
    LevelMeter(x.channels, live.last)
}

@Composable
fun LiveChart(b: Bridge, device: String, stream: UInt, x: SensorInfo) {
    val live by rememberLive(b.live.series(device, stream))
    LineChart(live.times, live.values, x.channels, unitLabel(x.unit), live = true, note = if (x.isMicrophone) null else live.rateHz?.let { "${fixed(it, 1)} Hz measured" }, say = if (x.isMicrophone) ::level else null)
}

@Composable
fun LiveScreen(b: Bridge, go: (String) -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    val own = s.own?.sensors.orEmpty().filter { it.state == SensorState.ACTIVE }
    val remote = s.peers.filter { it.state == LinkState.CONNECTED }.flatMap { p ->
        p.incoming.mapNotNull { i -> s.details[p.id]?.sensors?.find { streamOfSensor(it.id) == i.stream }?.let { Triple(p, i, it) } }
    }

    @Composable
    fun Card(x: SensorInfo, from: String, device: String, stream: UInt, problem: String?) = Group(null) {
        LinkItem(if (x.simulated) x.name else x.title(), from, x.kind.symbol(), true, chip = if (x.simulated) { { Simulated() } } else null, below = {
            LiveChart(b, device, stream, x)
            problem?.let { Problem(it) }
        }) { go("sensor/$device/${x.id}") }
    }

    Page {
        if (own.isEmpty() && remote.isEmpty()) item {
            Empty(R.drawable.sym_show_chart, "Nothing is running", "Switch on a sensor of this phone or of a connected device to see its readings here.") {
                MainButton("Sensors and microphones", symbol = R.drawable.sym_sensors) { go("sensors") }
                SideButton("Choose a device", symbol = R.drawable.sym_developer_board) { go("devices") }
            }
        } else item { Hint("Touch a chart to read a value.", Modifier.padding(horizontal = 16.dp)) }
        items(own, { "own-${it.id}" }) { x -> Card(x, "This phone", LiveValues.OWN, streamOfSensor(x.id), null) }
        items(remote, { (p, i, _) -> "${p.id}-${i.stream}" }) { (p, i, x) ->
            Card(x, p.name, p.id, i.stream, if (i.missing > 0u) "${i.missing} of ${i.received + i.missing} readings were lost on the way" else null)
        }
    }
}
