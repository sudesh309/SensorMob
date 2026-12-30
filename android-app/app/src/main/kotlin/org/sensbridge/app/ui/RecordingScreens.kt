package org.sensbridge.app.ui

import android.content.Intent
import android.media.MediaPlayer
import android.net.Uri
import android.widget.MediaController
import android.widget.VideoView
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.FileProvider
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.sensbridge.app.Bridge
import org.sensbridge.app.RecordingResult
import org.sensbridge.app.device.exportStandardMp4
import org.sensbridge.app.zipDirectory
import org.sensbridge.core.*
import java.io.File
import java.io.IOException
import java.text.DateFormat
import java.util.Date

fun RecordState.label() = when (this) {
    RecordState.OFF -> "Off"
    RecordState.RECORDING -> "Recording"
    RecordState.FINALIZING -> "Finishing"
    RecordState.FAILED -> "Failed"
}

private fun RecordMode.label() = when (this) {
    RecordMode.UPLINK -> "This phone"
    RecordMode.DOWNLINK -> "Received"
    RecordMode.BIDIRECTIONAL -> "Both"
    RecordMode.SENSOR_ONLY -> "Sensors and sound"
    RecordMode.CAMERA_ONLY -> "Camera only"
    RecordMode.FULL -> "Everything"
    RecordMode.SELECTED -> "Selected"
}

/** State, duration, storage and result; shown on the home and the recording screen. */
@Composable
fun RecordingFacts(r: RecordingStatus?, last: RecordingResult?) {
    Fact("Status", r?.state?.label() ?: "Starting")
    if (r == null) return
    if (r.state != RecordState.OFF) {
        r.session?.let { Fact("Name", it) }
        Fact("Duration", duration(r.elapsedMs))
        Fact("Size", bytes(r.bytes))
        Fact("Streams", "${r.streams.size}")
    }
    Fact("Free storage", r.freeBytes?.let(::bytes))
    if (r.dropped > 0u) Problem("${r.dropped} readings could not be stored")
    if (r.videoSuspended) Problem("Storage is low: video is no longer stored")
    r.error?.let { Problem(it) }
    if (r.state == RecordState.OFF) last?.let { if (it.intact == true) Hint(it.text) else Problem(it.text) }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun RecordScreen(b: Bridge, go: (String) -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    var mode by rememberSaveable { mutableStateOf(RecordMode.FULL) }
    val picked = remember { mutableStateListOf<StreamRef>() }
    val devices = remember { mutableStateListOf<String>() }
    val last by b.lastRecording.collectAsStateWithLifecycle()
    var nothingRuns by remember { mutableStateOf(false) }
    val r = s.recording ?: return Hint("Not ready.")
    val on = r.state == RecordState.RECORDING
    val own = s.own
    val choices = own?.sensors.orEmpty().filter { it.usable }.map { StreamRef(own!!.id, streamOfSensor(it.id)) to "Phone: ${it.title()}" } +
        own?.cameras.orEmpty().map { StreamRef(own!!.id, streamOfCamera(it.id)) to "Phone: ${it.name}" } +
        s.details.values.flatMap { d -> d.sensors.filter { it.usable }.map { StreamRef(d.id, streamOfSensor(it.id)) to "${d.name}: ${it.title()}" } }
    val active = own?.sensors.orEmpty().count { it.state == SensorState.ACTIVE } + (if (s.camera != null) 1 else 0) + s.peers.sumOf { it.incoming.size }
    fun start() = b.startRecording(mode, devices.toList(), if (mode == RecordMode.SELECTED) picked.toList() else listOf())
    if (nothingRuns) Confirm(
        "Nothing is running", "No sensor or camera is on, so the recording stays empty until you switch one on.", "Record anyway", { nothingRuns = false },
    ) { start() }
    Page {
        item {
            Section("Recording") {
                if (r.state == RecordState.OFF) Hint("Nothing is stored now. Starting does not switch on any sensor or connection; it stores what is running.")
                RecordingFacts(r, last)
                if (on) {
                    Button({ b.stopRecording() }) { Text("Stop recording") }
                    OutlinedButton({ b.restartRecording() }) { Text("Finish and start a new one") }
                } else Button(
                    { if (active == 0) nothingRuns = true else start() },
                    enabled = r.state != RecordState.FINALIZING && (mode != RecordMode.SELECTED || picked.isNotEmpty() || devices.isNotEmpty()),
                ) { Text("Start recording") }
                TextButton({ go("history") }) { Text("Earlier recordings") }
            }
        }
        if (!on) item {
            Section("What to store") {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    RecordMode.entries.forEach { m -> FilterChip(mode == m, { mode = m }, { Text(m.label()) }) }
                }
                if (mode == RecordMode.SELECTED) choices.forEach { (key, label) -> Pick(label, key in picked) { if (it) picked += key else picked -= key } }
            }
        }
        if (!on && own != null && s.paired.isNotEmpty()) item {
            Section("From which devices") {
                Hint(if (mode == RecordMode.SELECTED) "Everything from the devices chosen here is stored, in addition to the streams above." else "Without a choice, all devices are stored.")
                (listOf(own.id to "This phone") + s.paired.map { it.id to it.name }).forEach { (id, name) ->
                    Pick(name, id in devices) { if (it) devices += id else devices -= id }
                }
            }
        }
        if (on) item {
            Section("Streams") {
                if (r.streams.isEmpty()) Hint("Nothing has arrived yet. Is a sensor running?")
                r.streams.forEach { x ->
                    Fact(choices.find { it.first == x.key }?.second ?: "Stream ${x.key.stream}", "${x.records}")
                    x.error?.let { Problem(it) }
                }
            }
        }
    }
}

@Composable
private fun Pick(label: String, on: Boolean, change: (Boolean) -> Unit) = ListItem(
    modifier = Modifier.toggleable(on, role = Role.Checkbox, onValueChange = change),
    leadingContent = { Checkbox(on, null) },
    colors = ListItemDefaults.colors(containerColor = Color.Transparent),
) { Text(label) }

@Composable
fun HistoryScreen(b: Bridge, go: (String) -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    var list by remember { mutableStateOf<List<SavedSession>?>(null) }
    LaunchedEffect(s.recording?.state) { b.act { list = recordings() } }
    Page {
        if (list == null) item { CircularProgressIndicator() }
        if (list?.isEmpty() == true) item { Hint("There are no recordings.") }
        items(list.orEmpty(), { it.name }) { x ->
            Section(x.name) {
                x.startedUnixNs?.let { Fact("Started", DateFormat.getDateTimeInstance().format(Date((it / 1_000_000u).toLong()))) }
                Fact("Status", x.status.replace(Regex("(?<=[a-z])(?=[A-Z])"), " "))
                Fact("Size", bytes(x.bytes))
                if (x.readable) Fact("Streams", "${x.streams.size}")
                TextButton({ go("session/${x.name}") }) { Text("Open") }
            }
        }
    }
}

@Composable
fun SessionScreen(b: Bridge, name: String, back: () -> Unit) {
    val context = LocalContext.current
    var version by remember { mutableIntStateOf(0) }
    val session by produceState<SavedSession?>(null, name, version) { b.act { value = recordings().find { it.name == name } }.join() }
    var verified by remember { mutableStateOf<VerifyResult?>(null) }
    var busy by remember { mutableStateOf(false) }
    var ask by remember { mutableStateOf(false) }
    val x = session ?: return CircularProgressIndicator()

    fun work(done: String? = null, f: suspend SensBridge.() -> Unit) {
        busy = true
        b.act(done) { try { f() } finally { busy = false } }
    }
    fun share(files: List<File>, type: String) {
        val uris = ArrayList(files.map { FileProvider.getUriForFile(context, "${context.packageName}.files", it) })
        val i = Intent(Intent.ACTION_SEND_MULTIPLE).setType(type).putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        context.startActivity(Intent.createChooser(i, "Share"))
    }
    val exports = remember { File(context.cacheDir, "exports") }
    val saveZip = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/zip")) { uri: Uri? ->
        if (uri != null) work("Saved.") {
            context.contentResolver.openOutputStream(uri)?.use { zipDirectory(File(b.recordingsDir, name), it) } ?: error("cannot write there")
        }
    }

    Page {
        item {
            Section(x.name) {
                Fact("Status", x.status)
                Fact("Size", bytes(x.bytes))
                x.notes.forEach { Hint(it) }
                val lost = x.streams.sumOf { it.dropped }
                if (lost > 0u) Problem("$lost readings are missing because they could not be stored")
                verified?.let { v ->
                    if (v.intact) Text("Intact: ${v.filesChecked} files, ${v.recordsChecked} records checked") else Problem("Damaged")
                    v.problems.forEach { Problem(it) }
                }
                if (busy) CircularProgressIndicator()
                TextButton({ work { verified = verifyRecording(name) } }, enabled = !busy) { Text("Check for damage") }
                TextButton({
                    work {
                        exports.deleteRecursively()
                        val csv = exportCsv(name, exports.path).map(::File)
                        withContext(Dispatchers.Main) { if (csv.isEmpty()) b.messages.tryEmit("This recording has no sensors.") else share(csv, "text/csv") }
                    }
                }, enabled = !busy && x.readable) { Text("Share sensors as CSV") }
                TextButton({
                    work {
                        exports.deleteRecursively()
                        val wav = exportWav(name, null, exports.path)
                        val silent = wav.sumOf { it.filledFrames.toDouble() / it.rateHz.toDouble() }
                        if (silent > 0) b.messages.tryEmit("${number(silent)} s of sound were lost and are silent in the files.")
                        withContext(Dispatchers.Main) { share(wav.map { File(it.path) }, "audio/wav") }
                    }
                }, enabled = !busy && x.streams.any { it.sound && it.records > 0u }) { Text("Share sound as WAV") }
                TextButton({
                    work {
                        exports.deleteRecursively()
                        exports.mkdirs()
                        val out = x.streams.flatMap { it.videoFiles }.map { v -> File(exports, "${name}_${File(v).name}").also { exportStandardMp4(File(v), it) } }
                        withContext(Dispatchers.Main) { share(out, "video/mp4") }
                    }
                }, enabled = !busy && x.streams.any { it.videoFiles.isNotEmpty() }) { Text("Share video as MP4") }
                TextButton({ saveZip.launch("$name.zip") }, enabled = !busy) { Text("Save everything as ZIP") }
                TextButton({ ask = true }, enabled = !busy) { Text("Delete") }
                Hint("Exported files are not encrypted.")
            }
        }
        items(x.streams, { "${it.key.device}-${it.key.stream}" }) { st ->
            Section("${st.deviceName}: ${st.title}") {
                if (st.simulated) Problem("Simulated: these are not measurements.")
                Fact("Stored", if (st.sound) duration(st.durationMs) else "${st.records}")
                val pieces = if (st.sound) " pieces of 20 ms" else ""
                if (st.missing > 0u) Fact("Lost on the network", "${st.missing}$pieces")
                if (st.dropped > 0u) Fact("Not stored", "${st.dropped}$pieces")
                st.error?.let { Problem(it) }
                if (st.unit != null) RecordedChart(b, name, st)
                if (st.sound && st.records > 0u) SoundPlayback(b, name, st)
                st.videoFiles.forEach { Playback(File(it)) }
            }
        }
    }
    if (ask) Confirm("Delete $name?", "This cannot be undone.", "Delete", { ask = false }) { b.act("Deleted.") { deleteRecording(name) }; back() }
}

@Composable
private fun RecordedChart(b: Bridge, session: String, st: SavedStream) {
    val block by produceState<SampleBlock?>(null, session, st.key) { b.act { value = loadSeries(session, st.key, 1000u) }.join() }
    val d = block ?: return
    val n = d.channels.toInt()
    val rows = remember(d) { List(d.timestampsNs.size) { i -> DoubleArray(n) { d.values[i * n + it] } } }
    LineChart(remember(d) { LongArray(d.timestampsNs.size) { d.timestampsNs[it].toLong() } }, rows, st.channels)
    if (st.records > d.timestampsNs.size.toULong()) Hint(if (st.sound) "Loudness in dB; shows a selection." else "Shows a selection; short peaks may be invisible. The CSV export has every value.")
}

/** Plays every piece of sound of the stream, one after another. */
@Composable
private fun SoundPlayback(b: Bridge, session: String, st: SavedStream) {
    val context = LocalContext.current
    val dir = remember { File(context.cacheDir, "listen") }
    var files by remember { mutableStateOf<List<String>?>(null) }
    var n by remember { mutableIntStateOf(0) }
    var preparing by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf(false) }
    val now = files?.getOrNull(n)
    DisposableEffect(now) {
        val player = now?.let { path ->
            MediaPlayer().apply {
                setOnCompletionListener { n++ }
                setOnErrorListener { _, _, _ -> error = true; files = null; true }
                try {
                    setDataSource(path)
                    prepare()
                    start()
                } catch (_: IOException) {
                    error = true
                    files = null
                }
            }
        }
        onDispose { player?.release() }
    }
    DisposableEffect(Unit) { onDispose { dir.deleteRecursively() } }
    if (error) Problem("This phone cannot play the sound.")
    if (now != null) TextButton({ files = null }) { Text("Stop" + if (files!!.size > 1) ", part ${n + 1} of ${files!!.size}" else "") }
    else TextButton({
        preparing = true
        error = false
        b.act {
            try {
                dir.deleteRecursively()
                val made = exportWav(session, st.key, dir.path).map { it.path }
                n = 0
                files = made
            } finally {
                preparing = false
            }
        }
    }, enabled = !preparing) { Text("Play sound") }
}

@Composable
private fun Playback(file: File) {
    var open by remember { mutableStateOf(false) }
    if (!open) return TextButton({ open = true }) { Text("Play ${file.name}") }
    var error by remember { mutableStateOf(false) }
    if (error) return Problem("This phone cannot play the file.")
    AndroidView(
        factory = { c ->
            VideoView(c).apply {
                setMediaController(MediaController(c).also { it.setAnchorView(this) })
                setOnErrorListener { _, _, _ -> error = true; true }
                setOnPreparedListener { start() }
                setVideoPath(file.path)
            }
        },
        onRelease = { it.stopPlayback() },
        modifier = Modifier.fillMaxWidth().height(260.dp),
    )
}
