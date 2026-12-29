package org.sensbridge.app.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ListItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.sensbridge.app.Bridge
import org.sensbridge.app.Reach
import org.sensbridge.app.device.BluetoothPeer
import org.sensbridge.core.*

@Composable
fun HomeScreen(b: Bridge, go: (String) -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    val rec = s.recording
    Page {
        item {
            Section("Recording") {
                Fact("Status", rec?.state?.label() ?: "Off")
                if (rec?.state == RecordState.RECORDING) {
                    Fact("Duration", duration(rec.elapsedMs))
                    Fact("Size", bytes(rec.bytes))
                    if (rec.dropped > 0u) Problem("${rec.dropped} readings could not be stored")
                }
                rec?.error?.let { Problem(it) }
                TextButton({ go("record") }) { Text("Open recording") }
            }
        }
        item {
            Section("Devices") {
                if (s.paired.isEmpty()) Hint("No device is paired yet.")
                s.paired.forEach { p ->
                    val peer = s.peer(p.id)
                    Row(Modifier.fillMaxWidth().clickable { go("device/${p.id}") }, Arrangement.SpaceBetween) {
                        Text(p.name)
                        Text(listOfNotNull(peer?.state?.label() ?: "Not connected", peer?.transport?.label()).joinToString(", "))
                    }
                }
                TextButton({ go(if (s.paired.isEmpty()) "find" else "devices") }) { Text(if (s.paired.isEmpty()) "Find a device" else "All devices") }
            }
        }
        item {
            Section("This phone") {
                val own = s.own?.sensors.orEmpty()
                Fact("Sensors", "${own.count { it.usable }} (${own.count { it.state == SensorState.ACTIVE }} active)")
                Fact("Camera", if (s.camera != null) "On" else "Off")
                Row {
                    TextButton({ go("sensors") }) { Text("Sensors") }
                    TextButton({ go("camera") }) { Text("Camera") }
                }
            }
        }
    }
}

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

private sealed interface Target {
    data class Wifi(val host: String, val port: Int, val name: String) : Target
    data class Bt(val peer: BluetoothPeer, val le: Boolean) : Target
}

@Composable
fun FindScreen(b: Bridge, done: () -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var searched by remember { mutableStateOf(false) }
    var found by remember { mutableStateOf(listOf<FoundDevice>()) }
    var nearby by remember { mutableStateOf(listOf<BluetoothPeer>()) }
    var error by remember { mutableStateOf<String?>(null) }
    var target by remember { mutableStateOf<Target?>(null) }
    var host by rememberSaveable { mutableStateOf("") }
    var port by rememberSaveable { mutableStateOf("${Reach.DEFAULT_PORT}") }

    fun search(block: () -> Unit) = scope.launch {
        busy = true
        error = null
        runCatching { withContext(Dispatchers.IO) { block() } }.onFailure { error = it.message }
        busy = false
        searched = true
    }
    fun searchBluetooth() = search { nearby = b.bluetooth.find(5000) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { if (it.values.all { ok -> ok }) searchBluetooth() else error = b.bluetooth.problem() }

    target?.let { t ->
        return PairScreen(b, t, { target = null }) { id, connected ->
            val old = b.prefs.reach(id)
            b.prefs.setReach(id, when (t) {
                is Target.Wifi -> old.copy(host = t.host, port = t.port)
                is Target.Bt -> old.copy(bluetooth = t.peer.address, lowEnergy = t.le)
            })
            if (connected) b.connect(id)
            done()
        }
    }
    val paired = s.paired.map { it.id }.toSet()
    Page {
        item {
            Section("On the local network") {
                Button({ search { found = discover(3000u, listOf()) } }, enabled = !busy) { Text("Search") }
                if (searched && found.isEmpty() && !busy) Hint("Nothing found. Phone and device must be in the same network. Some networks block searching; then enter the address below.")
                found.forEach { d ->
                    ListItem(
                        supportingContent = { Text("${d.kind.label()}, ${d.host}" + if (d.id in paired) ", paired" else if (d.pairingOpen) ", ready to pair" else "") },
                        trailingContent = {
                            if (d.id in paired) TextButton({
                                b.prefs.setReach(d.id, b.prefs.reach(d.id).copy(host = d.host, port = d.port.toInt()))
                                b.connect(d.id)
                                done()
                            }) { Text("Connect") } else TextButton({ target = Target.Wifi(d.host, d.port.toInt(), d.name) }) { Text("Pair") }
                        },
                    ) { Text(d.name) }
                }
            }
        }
        item {
            Section("By address") {
                OutlinedTextField(host, { host = it.trim() }, Modifier.fillMaxWidth(), label = { Text("Name or IP address") }, singleLine = true)
                OutlinedTextField(port, { port = it.filter(Char::isDigit).take(5) }, label = { Text("Port") }, singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number))
                val p = port.toIntOrNull()?.takeIf { it in 1..65535 }
                Button({ target = Target.Wifi(host, p!!, host) }, enabled = host.isNotEmpty() && p != null) { Text("Pair") }
            }
        }
        item {
            Section("Over Bluetooth") {
                Hint("Sensors and control only, no video. The device must have Bluetooth enabled in its configuration.")
                Button({ if (b.bluetooth.permitted()) searchBluetooth() else ask.launch(b.bluetooth.permissions) }, enabled = !busy) { Text("Search") }
                nearby.forEach { d ->
                    ListItem(
                        supportingContent = { Text(d.address) },
                        trailingContent = {
                            Row {
                                TextButton({ target = Target.Bt(d, false) }) { Text("Classic") }
                                TextButton({ target = Target.Bt(d, true) }) { Text("LE") }
                            }
                        },
                    ) { Text(d.name) }
                }
            }
        }
        if (busy) item { CircularProgressIndicator() }
        error?.let { item { Problem(it) } }
    }
}

@Composable
private fun PairScreen(b: Bridge, t: Target, cancel: () -> Unit, paired: (String, Boolean) -> Unit) {
    // Not saveable: the code must not end up in saved state.
    var code by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    val clean = code.count { it.isLetterOrDigit() }
    Page {
        item {
            Section("Pair with ${when (t) { is Target.Wifi -> t.name; is Target.Bt -> t.peer.name }}") {
                Text("On the device, run")
                Text("sudo sensbridge-pi pair")
                Hint("On the UNO Q the command is sensbridge-unoq. It shows a code that works once.")
                OutlinedTextField(
                    code, { code = it.take(24) }, Modifier.fillMaxWidth(), label = { Text("Code") }, singleLine = true,
                    keyboardOptions = KeyboardOptions(KeyboardCapitalization.Characters, autoCorrectEnabled = false, keyboardType = KeyboardType.Password),
                )
                Row {
                    Button({
                        busy = true
                        val typed = code
                        b.act {
                            try {
                                val id = when (t) {
                                    is Target.Wifi -> pairWifi(Endpoint(t.host, t.port.toUShort()), typed)
                                    is Target.Bt -> pairBluetooth(b.bluetooth.opener(t.peer.address, t.le), typed)
                                }
                                withContext(Dispatchers.Main) { paired(id, true) }
                            } finally {
                                busy = false
                            }
                        }
                    }, enabled = clean == 16 && !busy) { Text("Pair") }
                    TextButton(cancel) { Text("Cancel") }
                }
                if (busy) CircularProgressIndicator()
            }
        }
    }
}

@Composable
fun DeviceScreen(b: Bridge, id: String, go: (String) -> Unit, back: () -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    val peer = s.peer(id)
    val d = s.details[id]
    val name = s.paired.find { it.id == id }?.name ?: return Hint("This device is not paired.")
    val online = s.connected(id)
    var newName by rememberSaveable(name) { mutableStateOf(name) }
    var askUnpair by remember { mutableStateOf(false) }
    Page {
        item {
            Section(name) {
                Fact("Type", d?.kind?.label())
                Fact("Status", peer?.state?.label() ?: "Not connected")
                if (!online) peer?.detail?.let { Hint(it) }
                peer?.transport?.let { Fact("Over", it.label() + if (peer.udp) " with UDP" else "") }
                peer?.rttNs?.let { Fact("Round trip", millis(it)) }
                d?.softwareVersion?.let { Fact("Software", it) }
                if (online) OutlinedButton({ b.disconnect(id) }) { Text("Disconnect") } else Button({ b.connect(id) }) { Text("Connect") }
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
            Section("Phone sensors sent to this device") {
                s.own?.sensors.orEmpty().filter { it.usable }.forEach { x ->
                    val on = peer?.outgoing?.contains(streamOfSensor(x.id)) == true
                    Toggle(x.title(), x.kind.label(), on, online) { b.act { sendSensor(id, x.id, x.defaultRate(), it) } }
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
