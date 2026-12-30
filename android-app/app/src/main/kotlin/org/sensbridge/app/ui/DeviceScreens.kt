package org.sensbridge.app.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.sensbridge.app.Bridge
import org.sensbridge.app.PairTarget
import org.sensbridge.app.Reach
import org.sensbridge.app.device.BluetoothPeer
import org.sensbridge.core.*

@Composable
fun HomeScreen(b: Bridge, go: (String) -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    val last by b.lastRecording.collectAsStateWithLifecycle()
    val own = s.own?.sensors.orEmpty()
    val running = own.count { it.state == SensorState.ACTIVE }
    val live = s.peers.filter { it.state == LinkState.CONNECTED }
    Page {
        item {
            Section("Recording") {
                RecordingFacts(s.recording, last)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (s.recording?.state == RecordState.RECORDING) Button({ b.stopRecording() }) { Text("Stop recording") }
                    TextButton({ go("record") }) { Text(if (s.recording?.state == RecordState.RECORDING) "Details" else "Record") }
                }
            }
        }
        item {
            Section("Streaming") {
                Fact("Sent", streams(live.sumOf { it.outgoing.size }))
                Fact("Received", streams(live.sumOf { it.incoming.size }))
                Fact("Phone sensors running", "$running of ${own.count { it.usable }}")
                Fact("Camera", if (s.camera == null) "Off" else if (live.any { streamOfCamera(s.camera!!.toUInt()) in it.outgoing }) "On, being sent" else "On")
                s.cameraError?.let { Problem(it) }
                Row {
                    TextButton({ go("sensors") }) { Text("Sensors and microphones") }
                    TextButton({ go("camera") }) { Text("Camera") }
                }
            }
        }
        if (s.paired.isEmpty()) item {
            Section("Devices") {
                Hint("No device is paired yet.")
                TextButton({ go("find") }) { Text("Find a device") }
            }
        }
        items(s.paired, { it.id }) { p ->
            val peer = s.peer(p.id)
            val d = s.details[p.id]
            Section(p.name) {
                d?.let { Fact("Type", it.kind.label()) }
                Fact("Connection", listOfNotNull(peer?.quality() ?: "Not connected", peer?.transport?.label()).joinToString(", "))
                if (peer?.state == LinkState.CONNECTED) {
                    Fact("Streams", "${peer.outgoing.size} sent, ${peer.incoming.size} received")
                    Fact("Sending, receiving", "${rate(peer.txBps)}, ${rate(peer.rxBps)}")
                    Fact("Loss", percent(peer.lossPermille))
                    Fact("Delay of readings", peer.latencyNs?.let(::millis) ?: "no readings")
                    Fact("Send queue", percent(peer.queuePermille))
                    d?.health?.let { h ->
                        Fact("Health", if (h.warnings.isEmpty()) "No warnings" else "See below")
                        h.warnings.forEach { Problem(it) }
                    }
                    val faulty = d?.sensors.orEmpty().filter { it.state == SensorState.FAULTED }
                    if (faulty.isNotEmpty()) Problem("Faulted: ${faulty.joinToString { it.name }}")
                } else peer?.detail?.let { Hint(it) }
                TextButton({ go("device/${p.id}") }) { Text("Open") }
            }
        }
    }
}

private fun streams(n: Int) = if (n == 1) "1 stream" else "$n streams"

@Composable
fun DevicesScreen(b: Bridge, go: (String) -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    Page {
        item { Button({ go("find") }) { Text("Find and pair a device") } }
        if (s.paired.isEmpty()) item { Hint("Paired devices appear here.") }
        items(s.paired, { it.id }) { p ->
            val peer = s.peer(p.id)
            Section(p.name) {
                Fact("Status", peer?.state?.label() ?: "Not connected")
                peer?.transport?.let { Fact("Over", it.label()) }
                if (peer?.state != LinkState.CONNECTED) peer?.detail?.let { Hint(it) }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (peer == null || peer.state == LinkState.DISCONNECTED) Button({ b.connect(p.id) }) { Text("Connect") }
                    else OutlinedButton({ b.disconnect(p.id) }) { Text("Disconnect") }
                    TextButton({ go("device/${p.id}") }) { Text("Details") }
                }
            }
        }
    }
}

/** Keeps the chosen device when the phone is turned. */
private val targetSaver = Saver<PairTarget?, ArrayList<String>>(
    save = { t ->
        when (t) {
            null -> null
            is PairTarget.Wifi -> arrayListOf("w", t.host, "${t.port}", t.name)
            is PairTarget.Bluetooth -> arrayListOf("b", t.address, "${t.lowEnergy}", t.name)
        }
    },
    restore = { l -> if (l[0] == "w") PairTarget.Wifi(l[1], l[2].toInt(), l[3]) else PairTarget.Bluetooth(l[1], l[2].toBoolean(), l[3]) },
)

@Composable
fun FindScreen(b: Bridge, done: () -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var searched by remember { mutableStateOf(false) }
    var found by remember { mutableStateOf(listOf<FoundDevice>()) }
    var error by remember { mutableStateOf<String?>(null) }
    var target by rememberSaveable(stateSaver = targetSaver) { mutableStateOf<PairTarget?>(null) }
    var host by rememberSaveable { mutableStateOf("") }
    var port by rememberSaveable { mutableStateOf("${Reach.DEFAULT_PORT}") }
    LaunchedEffect(b) { b.newlyPaired.collect { done() } }

    target?.let { return PairScreen(b, it) { target = null } }
    val paired = s.paired.map { it.id }.toSet()
    Page {
        item {
            Section("On the local network") {
                Button({
                    scope.launch {
                        busy = true
                        error = null
                        runCatching { withContext(Dispatchers.IO) { discover(3000u, listOf()) } }.onSuccess { found = it }.onFailure { error = it.message }
                        busy = false
                        searched = true
                    }
                }, enabled = !busy) { Text("Search") }
                if (busy) CircularProgressIndicator()
                error?.let { Problem(it) }
                if (searched && found.isEmpty() && !busy) Hint("Nothing found. Phone and device must be in the same network. Some networks block searching; then enter the address below.")
                found.forEach { d ->
                    val t = PairTarget.Wifi(d.host, d.port.toInt(), d.name)
                    Choice(d.name, "${d.kind.label()}, ${d.host}" + if (d.id in paired) ", paired" else if (d.pairingOpen) ", ready to pair" else "") {
                        if (d.id in paired) TextButton({ b.remember(d.id, t); b.connect(d.id); done() }) { Text("Connect") }
                        else TextButton({ target = t }) { Text("Pair") }
                    }
                }
            }
        }
        item {
            Section("By address") {
                OutlinedTextField(host, { host = it.trim() }, Modifier.fillMaxWidth(), label = { Text("Name or IP address") }, singleLine = true)
                OutlinedTextField(port, { port = it.filter(Char::isDigit).take(5) }, label = { Text("Port") }, singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number))
                val p = port.toIntOrNull()?.takeIf { it in 1..65535 }
                Button({ target = PairTarget.Wifi(host, p!!, host) }, enabled = host.isNotEmpty() && p != null) { Text("Pair") }
            }
        }
        item {
            Section("Over Bluetooth") {
                Hint("Sensors and control only, no video. The device must have Bluetooth enabled in its configuration.")
                BluetoothSearch(b) { target = it }
            }
        }
    }
}

@Composable
private fun Choice(name: String, detail: String, actions: @Composable () -> Unit) = ListItem(
    supportingContent = { Text(detail) },
    trailingContent = { Row { actions() } },
    colors = ListItemDefaults.colors(containerColor = Color.Transparent),
) { Text(name) }

/** Asks for the permissions only when the user searches. */
@Composable
private fun BluetoothSearch(b: Bridge, choose: (PairTarget.Bluetooth) -> Unit) {
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var nearby by remember { mutableStateOf<List<BluetoothPeer>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    fun search() = scope.launch {
        busy = true
        error = null
        runCatching { withContext(Dispatchers.IO) { b.bluetooth.find(5000) } }.onSuccess { nearby = it }.onFailure { error = it.message }
        busy = false
    }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        if (it.values.all { ok -> ok }) search() else error = b.bluetooth.problem()
    }
    Button({ if (b.bluetooth.permitted()) search() else ask.launch(b.bluetooth.permissions) }, enabled = !busy) { Text("Search Bluetooth") }
    if (busy) CircularProgressIndicator()
    error?.let { Problem(it) }
    if (nearby?.isEmpty() == true) Hint("Nothing found.")
    nearby.orEmpty().forEach { d ->
        Choice(d.name, d.address) {
            TextButton({ choose(PairTarget.Bluetooth(d.address, false, d.name)) }) { Text("Classic") }
            TextButton({ choose(PairTarget.Bluetooth(d.address, true, d.name)) }) { Text("LE") }
        }
    }
}

@Composable
private fun PairScreen(b: Bridge, t: PairTarget, cancel: () -> Unit) {
    // Not saveable: the code must not end up in saved state.
    var code by remember { mutableStateOf("") }
    val busy by b.pairing.collectAsStateWithLifecycle()
    val clean = code.count { it.isLetterOrDigit() }
    Page {
        item {
            Section("Pair with ${t.name}") {
                Text("On the device, run")
                Text("sudo sensbridge-pi pair", fontFamily = FontFamily.Monospace)
                Hint("On the UNO Q the command is sensbridge-unoq. It shows a code that works once.")
                OutlinedTextField(
                    code, { code = it.take(24) }, Modifier.fillMaxWidth(), label = { Text("Code") }, singleLine = true,
                    keyboardOptions = KeyboardOptions(KeyboardCapitalization.Characters, autoCorrectEnabled = false, keyboardType = KeyboardType.Password),
                )
                Row {
                    Button({ b.pair(t, code) }, enabled = clean == 16 && !busy) { Text("Pair") }
                    TextButton(cancel) { Text("Cancel") }
                }
                if (busy) CircularProgressIndicator()
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun DeviceScreen(b: Bridge, id: String, go: (String) -> Unit, back: () -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    val peer = s.peer(id)
    val d = s.details[id]
    val name = s.paired.find { it.id == id }?.name ?: return Hint("This device is not paired.")
    val online = s.connected(id)
    var newName by rememberSaveable(name) { mutableStateOf(name) }
    // Asks for the location or microphone permission if needed.
    val start = rememberSensorStart { sensor, rate -> b.act { sendSensor(id, sensor, rate, true) } }
    var askUnpair by remember { mutableStateOf(false) }
    Page {
        item {
            Section(name) {
                Fact("Type", d?.kind?.label())
                Fact("Status", peer?.state?.label() ?: "Not connected")
                if (!online) peer?.detail?.let { Hint(it) }
                peer?.transport?.let { Fact("Over", it.label() + if (peer.udp) " with UDP" else "") }
                if (online) Fact("Quality", peer?.quality())
                peer?.rttNs?.let { Fact("Round trip", millis(it)) }
                d?.softwareVersion?.let { Fact("Software", it) }
                // Also while looking for the device: until then its sensors stay on.
                if (online || peer?.state == LinkState.RECONNECTING) OutlinedButton({ b.disconnect(id) }) { Text("Disconnect") } else Button({ b.connect(id) }) { Text("Connect") }
            }
        }
        item {
            Section("Ways to connect") {
                // Read again when the state changes.
                val reach = remember(s, id) { b.prefs.reach(id) }
                Fact("Wi-Fi", reach.host?.let { "$it, port ${reach.port}" } ?: "no address known")
                Fact("Bluetooth", reach.bluetooth?.let { "$it, ${if (reach.lowEnergy) "LE" else "Classic"}" } ?: "not set up")
                var use by remember(reach) { mutableStateOf(reach.use) }
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Reach.Use.entries.forEach { u ->
                        val possible = when (u) {
                            Reach.Use.AUTOMATIC -> true
                            Reach.Use.WIFI -> reach.host != null
                            Reach.Use.BLUETOOTH -> reach.bluetooth != null
                        }
                        val label = when (u) { Reach.Use.AUTOMATIC -> "Automatic"; Reach.Use.WIFI -> "Wi-Fi only"; Reach.Use.BLUETOOTH -> "Bluetooth only" }
                        FilterChip(use == u, { use = u; b.setUse(id, u) }, { Text(label) }, enabled = possible)
                    }
                }
                Hint("Automatic prefers Wi-Fi and falls back to Bluetooth. A running connection stays until the new one works.")
                var addBluetooth by remember { mutableStateOf(false) }
                if (addBluetooth) BluetoothSearch(b) { b.remember(id, it); addBluetooth = false; if (b.prefs.wanted(id)) b.connect(id) }
                else TextButton({ addBluetooth = true }) { Text(if (reach.bluetooth == null) "Add Bluetooth" else "Change Bluetooth") }
            }
        }
        item {
            Section("Sensors of this device") {
                if (d == null) Hint("Known once connected.")
                d?.sensors.orEmpty().forEach { x ->
                    val on = peer?.incoming?.any { it.stream == streamOfSensor(x.id) } == true
                    Toggle(x.title(), "${x.kind.label()}, ${x.state.label()}", on && online, online && x.usable) {
                        b.act { if (it) subscribeSensor(id, x.id, x.defaultRate()) else unsubscribe(id, streamOfSensor(x.id)) }
                    }
                    TextButton({ go("sensor/$id/${x.id}") }) { Text("Details and rate") }
                    HorizontalDivider()
                }
            }
        }
        item {
            Section("Sent from this phone") {
                s.own?.sensors.orEmpty().filter { it.usable }.sortedByDescending { it.isMicrophone }.forEach { x ->
                    val on = peer?.outgoing?.contains(streamOfSensor(x.id)) == true
                    Toggle(x.title(), x.kind.label() + if (x.isMicrophone) ", not over Bluetooth LE" else "", on, online) { if (it) start(x.id, x.defaultRate()) else b.act { sendSensor(id, x.id, null, false) } }
                }
                s.camera?.let { c ->
                    Toggle("Camera", "Wi-Fi only", peer?.outgoing?.contains(streamOfCamera(c.toUInt())) == true, online) { on -> b.act { sendCamera(id, c.toUInt(), on) } }
                }
            }
        }
        d?.health?.let { h ->
            item {
                Section("Health") {
                    Fact("Running for", duration(h.uptimeNs / 1_000_000u))
                    Fact("Processor temperature", h.cpuTempMilliC?.let { "${number(it / 1000.0)} °C" })
                    Fact("Free memory", h.memAvailableBytes?.let(::bytes))
                    Fact("Free storage", h.storageFreeBytes?.let(::bytes))
                    h.mcuLinkUp?.let { Fact("Microcontroller", if (it) "Connected" else "No connection") }
                    h.warnings.forEach { Problem(it) }
                }
            }
        }
        if (d?.supportsRecording == true) item {
            Section("Recording on the device") {
                val r = peer?.recording
                Hint("Stores the device's own sensors on its own storage, independent of this phone.")
                Fact("Status", r?.state?.name?.lowercase()?.replaceFirstChar(Char::uppercase) ?: "Unknown")
                r?.session?.let { Fact("Session", it) }
                r?.error?.let { Problem(it) }
                if (r?.state == RemoteRecordState.RECORDING) Button({ b.act { stopDeviceRecording(id) } }, enabled = online) { Text("Stop") }
                else Button({ b.act { startDeviceRecording(id, listOf()) } }, enabled = online) { Text("Start") }
            }
        }
        item {
            Section("Manage") {
                OutlinedTextField(newName, { newName = it.take(64) }, Modifier.fillMaxWidth(), label = { Text("Name on this phone") }, singleLine = true)
                Row {
                    TextButton({ b.act { renameDevice(id, newName.trim()) } }, enabled = newName.isNotBlank() && newName != name) { Text("Rename") }
                    TextButton({ askUnpair = true }) { Text("Unpair") }
                }
            }
        }
    }
    if (askUnpair) Confirm("Unpair $name?", "It must be paired again before it can connect. Also remove this phone on the device.", "Unpair", { askUnpair = false }) { b.unpair(id); back() }
}
