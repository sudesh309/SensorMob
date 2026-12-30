package org.sensbridge.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.sensbridge.app.Bridge
import org.sensbridge.app.R
import org.sensbridge.app.RecordingResult
import org.sensbridge.app.State
import org.sensbridge.core.*

@Composable
fun HomeScreen(b: Bridge, go: (String) -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    val last by b.lastRecording.collectAsStateWithLifecycle()
    val own = s.own?.sensors.orEmpty()
    val running = own.count { it.state == SensorState.ACTIVE }
    val live = s.peers.filter { it.state == LinkState.CONNECTED }
    val sending = s.camera?.let { c -> live.any { streamOfCamera(c.toUInt()) in it.outgoing } } == true
    val record = rememberRecordStart(s) { b.startRecording(RecordMode.FULL, listOf(), listOf()) }
    var askStop by remember { mutableStateOf(false) }
    Page {
        item {
            Section(null) {
                RecordingState(s.recording, last)
                if (s.recording?.state == RecordState.RECORDING) MainButton("Stop recording", Modifier.fillMaxWidth(), R.drawable.sym_stop, stops = true) { b.stopRecording() }
                else MainButton("Start recording", Modifier.fillMaxWidth(), R.drawable.sym_radio_button_checked, enabled = s.recording.mayStart(), act = record)
            }
        }
        item {
            Group("This phone") {
                LinkItem("Sensors and microphones", if (running == 0) "All off" else "$running of ${own.count { it.usable }} on", R.drawable.sym_sensors, running > 0) { go("sensors") }
                LinkItem(
                    "Camera", if (s.camera == null) "Off" else if (sending) "On${DOT}being sent" else "On", if (s.camera == null) R.drawable.sym_videocam_off else R.drawable.sym_videocam, s.camera != null,
                    below = s.cameraError?.let { { Problem(it) } },
                ) { go("camera") }
            }
        }
        if (s.paired.isEmpty()) item {
            Empty(R.drawable.sym_developer_board, "Pair your first device", "Send this phone's sensors, sound and camera to a Raspberry Pi or Arduino UNO Q, and see its sensors here.") {
                MainButton("Find a device", symbol = R.drawable.sym_search) { go("find") }
            }
        } else item {
            Group("Devices") {
                s.paired.forEach { DeviceItem(s, it) { go("device/${it.id}") } }
                ActionItem("Add a device", symbol = R.drawable.sym_add) { go("find") }
            }
        }
        if (running > 0 || s.camera != null || s.recording?.state == RecordState.RECORDING || s.peers.any { it.state != LinkState.DISCONNECTED && it.state != LinkState.FAILED }) item {
            SideButton("Stop everything", Modifier.fillMaxWidth(), R.drawable.sym_power_settings_new) { askStop = true }
        }
    }
    if (askStop) Confirm("Stop everything?", "Switches off all sensors, microphones and the camera, and ends every connection. A running recording is finished and saved.", "Stop everything", { askStop = false }) { b.stopAll() }
}

/** A paired device with its state; problems come with it. */
@Composable
fun DeviceItem(s: State, p: PairedDevice, open: () -> Unit) {
    val peer = s.peer(p.id)
    val d = s.details[p.id]
    val (text, tone) = peer.status()
    val online = peer?.state == LinkState.CONNECTED
    val faulty = d?.sensors.orEmpty().filter { it.state == SensorState.FAULTED }
    val problems = if (!online) listOf() else d?.health?.warnings.orEmpty() + if (faulty.isEmpty()) listOf() else listOf("Faulted: ${faulty.joinToString { it.name }}")
    LinkItem(
        p.name, if (online) listOfNotNull(peer.transport?.label(), "${peer.outgoing.size} sent", "${peer.incoming.size} received").joinToString(DOT) else peer?.detail ?: d?.kind?.label(),
        d?.kind.symbol(), online, chip = { StatusChip(text, tone, if (tone == Tone.NEUTRAL) R.drawable.sym_link_off else tone.symbol) },
        below = if (problems.isEmpty()) null else { { problems.forEach { Problem(it) } } }, open = open,
    )
}

/** Also after a failed recording, whose error stays visible until then. */
fun RecordingStatus?.mayStart() = this?.state == RecordState.OFF || this?.state == RecordState.FAILED

/** State, time, storage and result; shown on the home and the recording page. */
@Composable
fun RecordingState(r: RecordingStatus?, last: RecordingResult?) {
    val on = r?.state == RecordState.RECORDING
    Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}, Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Spacer(Modifier.size(12.dp).background(if (on) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.outlineVariant, CircleShape))
        Text(when (r?.state) { null -> "Starting"; RecordState.OFF -> "Not recording"; else -> r.state.label() }, style = MaterialTheme.typography.titleMedium)
    }
    if (r == null) return
    if (r.state != RecordState.OFF) {
        Text(duration(r.elapsedMs), style = MaterialTheme.typography.displaySmall.digits())
        r.session?.let { Hint(it) }
        Figures("Size" to bytes(r.bytes), "Streams" to "${r.streams.size}", "Free storage" to (r.freeBytes?.let(::bytes) ?: "not reported"))
    } else Hint("Stores what is running now; it switches nothing on." + (r.freeBytes?.let { " ${bytes(it)} free." } ?: ""))
    if (r.dropped > 0u) Problem("${r.dropped} readings could not be stored")
    if (r.videoSuspended) Problem("Storage is low: video is no longer stored")
    r.error?.let { Problem(it) }
    if (r.state == RecordState.OFF) last?.let { if (it.intact == true) StatusChip(it.text, Tone.GOOD) else Problem(it.text) }
}

/** Asks first if nothing is running: such a recording would stay empty. */
@Composable
fun rememberRecordStart(s: State, start: () -> Unit): () -> Unit {
    var ask by remember { mutableStateOf(false) }
    val active = s.own?.sensors.orEmpty().any { it.state == SensorState.ACTIVE } || s.camera != null || s.peers.any { it.incoming.isNotEmpty() }
    if (ask) Confirm("Nothing is running", "No sensor or camera is on, so the recording stays empty until you switch one on.", "Record anyway", { ask = false }, confirm = start)
    return { if (active) start() else ask = true }
}
