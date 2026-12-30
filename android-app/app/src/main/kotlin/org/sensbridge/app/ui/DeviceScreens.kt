package org.sensbridge.app.ui

import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.sensbridge.app.Bridge
import org.sensbridge.app.LiveValues
import org.sensbridge.app.PairTarget
import org.sensbridge.app.R
import org.sensbridge.app.Reach
import org.sensbridge.app.device.BluetoothPeer
import org.sensbridge.core.*

@Composable
fun DevicesScreen(b: Bridge, go: (String) -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    Box(Modifier.fillMaxSize()) {
        Page {
            if (s.paired.isEmpty()) item {
                Empty(R.drawable.sym_developer_board, "No devices yet", "A paired Raspberry Pi or Arduino UNO Q appears here. Pairing takes a code that the device shows.")
            }
            items(s.paired, { it.id }) { p ->
                val peer = s.peer(p.id)
                Group(null) {
                    DeviceItem(s, p) { go("device/${p.id}") }
                    if (peer == null || peer.state == LinkState.DISCONNECTED || peer.state == LinkState.FAILED) ActionItem("Connect", symbol = R.drawable.sym_link) { b.connect(p.id) }
                    else ActionItem("Disconnect", symbol = R.drawable.sym_link_off) { b.disconnect(p.id) }
                }
            }
        }
        ExtendedFloatingActionButton({ go("find") }, Modifier.align(Alignment.BottomEnd).padding(16.dp)) {
            Symbol(R.drawable.sym_add)
            Text("Add a device", Modifier.padding(start = 12.dp))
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
    fun search() = scope.launch {
        busy = true
        error = null
        runCatching { withContext(Dispatchers.IO) { discover(3000u, listOf()) } }.onSuccess { found = it }.onFailure { error = it.message }
        busy = false
        searched = true
    }
    LaunchedEffect(b) { b.newlyPaired.collect { done() } }
    // Who opens this page wants to search. Over Bluetooth it needs a permission, so there it takes a tap.
    LaunchedEffect(Unit) { if (target == null) search() }

    target?.let { return PairScreen(b, it) { target = null } }
    val paired = s.paired.map { it.id }.toSet()
    Page {
        item {
            Group("On the local network") {
                found.forEach { d ->
                    val t = PairTarget.Wifi(d.host, d.port.toInt(), d.name)
                    val known = d.id in paired
                    LinkItem(
                        d.name, d.kind.label() + DOT + d.host, d.kind.symbol(),
                        chip = if (known) { { StatusChip("Paired, tap to connect", Tone.NEUTRAL, R.drawable.sym_link) } } else if (d.pairingOpen) { { StatusChip("Ready to pair", Tone.GOOD) } } else null,
                    ) { if (known) { b.remember(d.id, t); b.connect(d.id); done() } else target = t }
                }
                if (busy) Item("Searching…", "Phone and device must be in the same network.", R.drawable.sym_wifi)
                else ActionItem("Search again", if (searched && found.isEmpty()) "Nothing found. Some networks block searching; then enter the address below." else null, R.drawable.sym_search) { search() }
            }
        }
        error?.let { item { Problem(it) } }
        item {
            Section("By address") {
                val p = port.toIntOrNull()?.takeIf { it in 1..65535 }
                val ready = host.isNotEmpty() && p != null
                val pair = { target = PairTarget.Wifi(host, p!!, host) }
                OutlinedTextField(
                    host, { host = it.trim() }, Modifier.fillMaxWidth(), label = { Text("Name or IP address") }, placeholder = { Text("raspberrypi.local") }, singleLine = true,
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Uri, imeAction = ImeAction.Next),
                )
                OutlinedTextField(
                    port, { port = it.filter(Char::isDigit).take(5) }, Modifier.fillMaxWidth(), label = { Text("Port") }, singleLine = true, isError = p == null,
                    supportingText = { Text(if (p == null) "A number from 1 to 65535" else "Usually ${Reach.DEFAULT_PORT}") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number, imeAction = ImeAction.Go), keyboardActions = KeyboardActions { if (ready) pair() },
                )
                MainButton("Pair", symbol = R.drawable.sym_link, enabled = ready, act = pair)
            }
        }
        item {
            Section("Over Bluetooth") {
                Hint("For sensors, and for sound over Bluetooth Classic; not for video. The device must have Bluetooth enabled in its configuration.")
                BluetoothSearch(b) { target = it }
            }
        }
    }
}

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
    SideButton("Search Bluetooth", symbol = R.drawable.sym_bluetooth, enabled = !busy) { if (b.bluetooth.permitted()) search() else ask.launch(b.bluetooth.permissions) }
    if (busy) Working("Searching for a few seconds")
    error?.let { Problem(it) }
    if (nearby?.isEmpty() == true) Hint("Nothing found.")
    nearby.orEmpty().forEach { d ->
        Item(d.name, d.address, R.drawable.sym_bluetooth, below = {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                SideButton("Classic") { choose(PairTarget.Bluetooth(d.address, false, d.name)) }
                SideButton("LE") { choose(PairTarget.Bluetooth(d.address, true, d.name)) }
            }
        })
    }
}

internal const val CODE_LENGTH = 16
/** Shows the code in groups of four, as the device does. The dashes are not part of it. */
internal val codeGroups = VisualTransformation { t ->
    val out = t.text.chunked(4).joinToString("-")
    TransformedText(AnnotatedString(out), object : OffsetMapping {
        override fun originalToTransformed(offset: Int) = (offset + (offset - 1).coerceAtLeast(0) / 4).coerceAtMost(out.length)
        override fun transformedToOriginal(offset: Int) = offset - offset / 5
    })
}

@Composable
private fun Step(n: Int, text: String) = Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
    Box(Modifier.size(28.dp).background(MaterialTheme.colorScheme.primaryContainer, CircleShape), Alignment.Center) {
        Text("$n", color = MaterialTheme.colorScheme.onPrimaryContainer, style = MaterialTheme.typography.labelLarge)
    }
    Text(text, style = MaterialTheme.typography.titleMedium)
}

@Composable
private fun Command(text: String) = SelectionContainer {
    Text(
        text, Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceContainerHigh, RoundedCornerShape(12.dp)).padding(16.dp, 12.dp),
        fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodyLarge,
    )
}

@Composable
private fun PairScreen(b: Bridge, t: PairTarget, cancel: () -> Unit) {
    // Not saveable: the code must not end up in saved state.
    var code by remember { mutableStateOf("") }
    val busy by b.pairing.collectAsStateWithLifecycle()
    val ready = code.length == CODE_LENGTH && !busy
    BackHandler(onBack = cancel) // to the devices found, not out of the search
    Page {
        item {
            Section("Pair with ${t.name}") {
                Step(1, "Get a code on the device")
                Hint("Run this on a Raspberry Pi:")
                Command("sudo sensbridge-pi pair")
                Hint("Or this on an Arduino UNO Q:")
                Command("sudo sensbridge-unoq pair")
            }
        }
        item {
            Section(null) {
                Step(2, "Enter the code")
                OutlinedTextField(
                    code, { code = it.filter(Char::isLetterOrDigit).uppercase().take(CODE_LENGTH) }, Modifier.fillMaxWidth(), label = { Text("Code") }, singleLine = true, enabled = !busy,
                    supportingText = { Text(if (code.length == CODE_LENGTH) "Complete. It works once." else "${code.length} of $CODE_LENGTH characters") },
                    textStyle = MaterialTheme.typography.titleLarge.copy(fontFamily = FontFamily.Monospace), visualTransformation = codeGroups,
                    keyboardOptions = KeyboardOptions(KeyboardCapitalization.Characters, autoCorrectEnabled = false, keyboardType = KeyboardType.Password, imeAction = ImeAction.Go),
                    keyboardActions = KeyboardActions { if (ready) b.pair(t, code) },
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    MainButton("Pair", symbol = R.drawable.sym_link, enabled = ready) { b.pair(t, code) }
                    TextButton(cancel) { Text("Cancel") }
                }
                if (busy) Working("Pairing")
            }
        }
    }
}

@Composable
fun DeviceScreen(b: Bridge, id: String, go: (String) -> Unit, back: () -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    val peer = s.peer(id)
    val d = s.details[id]
    val name = s.paired.find { it.id == id }?.name ?: return Page { item { Empty(R.drawable.sym_link_off, "Not paired", "This device is not paired with this phone.") } }
    val online = s.connected(id)
    // Asks for the location or microphone permission if needed.
    val start = rememberSensorStart { sensor, rate -> b.act { sendSensor(id, sensor, rate, true) } }
    var askUnpair by remember { mutableStateOf(false) }
    var rename by remember { mutableStateOf(false) }
    Page {
        item {
            Section(null) {
                val (text, tone) = peer.status()
                StatusChip(text, tone, if (tone == Tone.NEUTRAL) R.drawable.sym_link_off else tone.symbol)
                Hint(listOfNotNull(d?.kind?.label(), peer?.transport?.takeIf { online }?.let { it.label() + if (peer.udp) " with UDP" else "" }, d?.softwareVersion?.let { "software $it" }).joinToString(DOT).ifEmpty { "Its details are known once it is connected." })
                if (!online) peer?.detail?.let { Problem(it) }
                if (online && peer != null) Figures(
                    "Round trip" to (peer.rttNs?.let(::shortMillis) ?: "–"), "Delay of readings" to (peer.latencyNs?.let(::shortMillis) ?: "–"), "Lost" to percent(peer.lossPermille),
                    "Sending" to rate(peer.txBps), "Receiving" to rate(peer.rxBps), "Send queue" to percent(peer.queuePermille),
                )
                // Also while looking for the device: until then its sensors stay on.
                if (online || peer?.state == LinkState.RECONNECTING) SideButton("Disconnect", Modifier.fillMaxWidth(), R.drawable.sym_link_off) { b.disconnect(id) }
                else MainButton("Connect", Modifier.fillMaxWidth(), R.drawable.sym_link, enabled = peer?.state != LinkState.CONNECTING) { b.connect(id) }
            }
        }
        item {
            val sensors = d?.sensors.orEmpty()
            Group("Sensors of this device", if (sensors.isEmpty()) null else "Switch on to see and record it here. Tap a name for details and rate.") {
                if (sensors.isEmpty()) Item(if (d == null) "Known once connected" else "It offers no sensors", symbol = R.drawable.sym_sensors)
                sensors.forEach { x ->
                    val on = online && peer?.incoming?.any { it.stream == streamOfSensor(x.id) } == true
                    SwitchItem(x.title(), if (on || !x.usable) x.kind.label() + DOT + x.state.label().lowercase() else x.kind.label(), x.kind.symbol(), on, online && x.usable, { go("sensor/$id/${x.id}") }) {
                        b.act { if (it) subscribeSensor(id, x.id, x.defaultRate()) else unsubscribe(id, streamOfSensor(x.id)) }
                    }
                }
            }
        }
        item {
            Group("Sent from this phone", if (online) "What you switch on here goes to $name, and stops when you disconnect." else "Connect first to send something.") {
                s.own?.sensors.orEmpty().filter { it.usable }.sortedByDescending { it.isMicrophone }.forEach { x ->
                    val on = peer?.outgoing?.contains(streamOfSensor(x.id)) == true
                    SwitchItem(x.title(), x.kind.label() + if (x.isMicrophone) "${DOT}not over Bluetooth LE" else "", x.kind.symbol(), on, online, { go("sensor/${LiveValues.OWN}/${x.id}") }) {
                        if (it) start(x.id, x.defaultRate()) else b.act { sendSensor(id, x.id, null, false) }
                    }
                }
                val c = s.camera
                if (c == null) LinkItem("Camera", "Start it first, then choose this device", R.drawable.sym_videocam_off) { go("camera") }
                else SwitchItem("Camera", "Wi-Fi only", R.drawable.sym_videocam, peer?.outgoing?.contains(streamOfCamera(c.toUInt())) == true, online) { on -> b.act { sendCamera(id, c.toUInt(), on) } }
            }
        }
        if (d?.supportsRecording == true) item {
            Group("Recording on the device", "Stores the device's own sensors on its own storage, independent of this phone.") {
                val r = peer?.recording
                val on = r?.state == RemoteRecordState.RECORDING
                SwitchItem(
                    if (on) "Recording" else "Not recording", r?.session ?: if (r == null) "State unknown" else null, R.drawable.sym_radio_button_checked, on, online,
                    below = r?.error?.let { { Problem(it) } },
                ) { b.act { if (it) startDeviceRecording(id, listOf()) else stopDeviceRecording(id) } }
            }
        }
        d?.health?.let { h ->
            item {
                Section("Health") {
                    h.warnings.forEach { Problem(it) }
                    if (h.warnings.isEmpty()) StatusChip("No warnings", Tone.GOOD)
                    Fact("Running for", duration(h.uptimeNs / 1_000_000u))
                    Fact("Processor temperature", h.cpuTempMilliC?.let { "${fixed(it / 1000.0, 1)} °C" })
                    Fact("Free memory", h.memAvailableBytes?.let(::bytes))
                    Fact("Free storage", h.storageFreeBytes?.let(::bytes))
                    h.mcuLinkUp?.let { Fact("Microcontroller", if (it) "Connected" else "No connection") }
                }
            }
        }
        item {
            Section("Ways to connect") {
                // Read again when the state changes.
                val reach = remember(s, id) { b.prefs.reach(id) }
                Fact("Wi-Fi", reach.host?.let { "$it, port ${reach.port}" } ?: "no address known")
                Fact("Bluetooth", reach.bluetooth?.let { "$it, ${if (reach.lowEnergy) "LE" else "Classic"}" } ?: "not set up")
                var use by remember(reach) { mutableStateOf(reach.use) }
                Choices(
                    null, Reach.Use.entries, use, { when (it) { Reach.Use.AUTOMATIC -> "Automatic"; Reach.Use.WIFI -> "Wi-Fi only"; Reach.Use.BLUETOOTH -> "Bluetooth only" } },
                    { when (it) { Reach.Use.AUTOMATIC -> true; Reach.Use.WIFI -> reach.host != null; Reach.Use.BLUETOOTH -> reach.bluetooth != null } },
                ) { use = it; b.setUse(id, it) }
                Hint("Automatic prefers Wi-Fi and falls back to Bluetooth. A running connection stays until the new one works.")
                var addBluetooth by remember { mutableStateOf(false) }
                if (addBluetooth) BluetoothSearch(b) { b.remember(id, it); addBluetooth = false; if (b.prefs.wanted(id)) b.connect(id) }
                else SideButton(if (reach.bluetooth == null) "Add Bluetooth" else "Change Bluetooth", symbol = R.drawable.sym_bluetooth) { addBluetooth = true }
            }
        }
        item {
            Group("Manage") {
                ActionItem("Rename", "The name is for this phone only", R.drawable.sym_edit) { rename = true }
                ActionItem("Unpair", "It must be paired again before it can connect", R.drawable.sym_delete, danger = true) { askUnpair = true }
            }
        }
    }
    if (rename) Rename(name, { rename = false }) { b.act { renameDevice(id, it) } }
    if (askUnpair) Confirm("Unpair $name?", "It must be paired again before it can connect. Also remove this phone on the device.", "Unpair", { askUnpair = false }, danger = true) { b.unpair(id); back() }
}

@Composable
private fun Rename(old: String, dismiss: () -> Unit, save: (String) -> Unit) {
    var name by rememberSaveable { mutableStateOf(old) }
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text("Rename") },
        text = { OutlinedTextField(name, { name = it.take(64) }, Modifier.fillMaxWidth(), label = { Text("Name on this phone") }, singleLine = true) },
        confirmButton = { TextButton({ dismiss(); save(name.trim()) }, enabled = name.isNotBlank() && name.trim() != old) { Text("Save") } },
        dismissButton = { TextButton(dismiss) { Text("Cancel") } },
    )
}
