package org.sensbridge.app.ui

import android.content.Intent
import android.media.MediaPlayer
import android.net.Uri
import android.widget.MediaController
import android.widget.VideoView
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.items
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.FileProvider
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.sensbridge.app.Bridge
import org.sensbridge.app.R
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

/** BIDIRECTIONAL stores the same as FULL, so it is not offered. */
private val modes = listOf(RecordMode.FULL) + (RecordMode.entries - RecordMode.FULL - RecordMode.BIDIRECTIONAL)
private fun RecordMode.text() = when (this) {
    RecordMode.FULL, RecordMode.BIDIRECTIONAL -> "Everything" to "All that this phone captures and receives"
    RecordMode.UPLINK -> "This phone" to "Only what this phone captures"
    RecordMode.DOWNLINK -> "Received" to "Only what comes from other devices"
    RecordMode.SENSOR_ONLY -> "Sensors and sound" to "No video"
    RecordMode.CAMERA_ONLY -> "Camera only" to "Only video"
    RecordMode.SELECTED -> "Selected" to "Choose the streams yourself"
}

private fun SavedSession.date() = startedUnixNs?.let { DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT).format(Date((it / 1_000_000u).toLong())) }

/** The core reports the name of its state in lower case. */
private fun SavedSession.result(): Pair<String, Tone> = when {
    !readable -> "Not readable" to Tone.BAD
    status == "complete" -> "Complete" to Tone.GOOD
    status == "recording" -> "Not finished" to Tone.BUSY
    status == "stoppedstoragelow" -> "Ended early: storage was low" to Tone.WARN
    status == "completewitherrors" -> "Finished with errors" to Tone.WARN
    status == "recovered" -> "Recovered after an interruption" to Tone.WARN
    else -> status to Tone.NEUTRAL
}

@Composable
fun RecordScreen(b: Bridge, go: (String) -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    var mode by rememberSaveable { mutableStateOf(RecordMode.FULL) }
    val picked = remember { mutableStateListOf<StreamRef>() }
    val devices = remember { mutableStateListOf<String>() }
    val last by b.lastRecording.collectAsStateWithLifecycle()
    val start = rememberRecordStart(s) { b.startRecording(mode, devices.toList(), if (mode == RecordMode.SELECTED) picked.toList() else listOf()) }
    val r = s.recording ?: return Page { item { Working("Starting") } }
    val on = r.state == RecordState.RECORDING
    val own = s.own
    val choices = own?.sensors.orEmpty().filter { it.usable }.map { StreamRef(own!!.id, streamOfSensor(it.id)) to "Phone: ${it.title()}" } +
        own?.cameras.orEmpty().map { StreamRef(own!!.id, streamOfCamera(it.id)) to "Phone: ${it.name}" } +
        s.details.values.flatMap { d -> d.sensors.filter { it.usable }.map { StreamRef(d.id, streamOfSensor(it.id)) to "${d.name}: ${it.title()}" } }
    Page {
        item {
            Section(null) {
                RecordingState(r, last)
                if (on) {
                    MainButton("Stop recording", Modifier.fillMaxWidth(), R.drawable.sym_stop, stops = true) { b.stopRecording() }
                    SideButton("Finish and start a new one", Modifier.fillMaxWidth(), R.drawable.sym_add) { b.restartRecording() }
                } else MainButton(
                    "Start recording", Modifier.fillMaxWidth(), R.drawable.sym_radio_button_checked,
                    enabled = r.mayStart() && (mode != RecordMode.SELECTED || picked.isNotEmpty() || devices.isNotEmpty()), act = start,
                )
            }
        }
        item { Group(null) { LinkItem("Earlier recordings", "Play, check, share or delete them", R.drawable.sym_folder_open) { go("history") } } }
        if (on) item {
            Section("Being stored") {
                if (r.streams.isEmpty()) Hint("Nothing has arrived yet. Is a sensor running?")
                r.streams.forEach { x ->
                    Fact(choices.find { it.first == x.key }?.second ?: "Stream ${x.key.stream}", "${x.records}")
                    x.error?.let { Problem(it) }
                }
            }
        } else {
            item {
                Group("What to store") {
                    modes.forEach { m -> val (name, what) = m.text(); RadioItem(name, what, mode == m) { mode = m } }
                }
            }
            if (mode == RecordMode.SELECTED) item {
                Group("Streams") { choices.forEach { (key, label) -> CheckItem(label, key in picked) { if (it) picked += key else picked -= key } } }
            }
            if (own != null && s.paired.isNotEmpty()) item {
                Group("From which devices", if (mode == RecordMode.SELECTED) "Everything from the devices chosen here is stored, in addition to the streams above." else "Without a choice, all devices are stored.") {
                    (listOf(own.id to "This phone") + s.paired.map { it.id to it.name }).forEach { (id, name) ->
                        CheckItem(name, id in devices) { if (it) devices += id else devices -= id }
                    }
                }
            }
        }
    }
}

@Composable
fun HistoryScreen(b: Bridge, go: (String) -> Unit) {
    val s by b.state.collectAsStateWithLifecycle()
    var list by remember { mutableStateOf<List<SavedSession>?>(null) }
    LaunchedEffect(s.recording?.state) { b.act { list = recordings() } }
    val all = list
    Page {
        if (all == null) item { Working("Reading the recordings") }
        else if (all.isEmpty()) item { Empty(R.drawable.sym_folder_open, "No recordings yet", "What you record is kept on this phone and appears here.") }
        else item {
            Hint("${all.size} ${if (all.size == 1) "recording" else "recordings"}, ${bytes(all.sumOf { it.bytes })} on this phone", Modifier.padding(horizontal = 16.dp))
        }
        // One row each, so that a long list stays fast; close together like the rows of a group.
        items(all.orEmpty(), { it.name }) { x ->
            val (text, tone) = x.result()
            Group(null) {
                LinkItem(
                    x.name, listOfNotNull(x.date(), bytes(x.bytes), if (x.readable) "${x.streams.size} ${if (x.streams.size == 1) "stream" else "streams"}" else null).joinToString(DOT),
                    if (x.streams.any { it.videoFiles.isNotEmpty() }) R.drawable.sym_movie else if (x.streams.any { it.sound }) R.drawable.sym_graphic_eq else R.drawable.sym_show_chart,
                    chip = { StatusChip(text, tone) },
                ) { go("session/${x.name}") }
            }
        }
    }
}

@Composable
fun SessionScreen(b: Bridge, name: String, back: () -> Unit) {
    val context = LocalContext.current
    val session by produceState<SavedSession?>(null, name) { b.act { value = recordings().find { it.name == name } }.join() }
    var verified by remember { mutableStateOf<VerifyResult?>(null) }
    var busy by remember { mutableStateOf<String?>(null) }
    var ask by remember { mutableStateOf(false) }
    val x = session ?: return Page { item { Working("Reading the recording") } }

    fun work(what: String, done: String? = null, f: suspend SensBridge.() -> Unit) {
        busy = what
        b.act(done) { try { f() } finally { busy = null } }
    }
    fun share(files: List<File>, type: String) {
        val uris = ArrayList(files.map { FileProvider.getUriForFile(context, "${context.packageName}.files", it) })
        val i = Intent(Intent.ACTION_SEND_MULTIPLE).setType(type).putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        context.startActivity(Intent.createChooser(i, "Share"))
    }
    val exports = remember { File(context.cacheDir, "exports") }
    val saveZip = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/zip")) { uri: Uri? ->
        if (uri != null) work("Saving", "Saved.") {
            context.contentResolver.openOutputStream(uri)?.use { zipDirectory(File(b.recordingsDir, name), it) } ?: error("cannot write there")
        }
    }
    val idle = busy == null

    Page {
        item {
            Section(null) {
                val (text, tone) = x.result()
                StatusChip(text, tone)
                Figures("Started" to (x.date() ?: "–"), "Length" to (x.endedUnixNs?.let { e -> x.startedUnixNs?.let { duration((e - minOf(it, e)) / 1_000_000u) } } ?: "–"), "Size" to bytes(x.bytes), "Streams" to "${x.streams.size}")
                x.notes.forEach { Hint(it) }
                val lost = x.streams.sumOf { it.dropped }
                if (lost > 0u) Problem("$lost readings are missing because they could not be stored")
                verified?.let { v ->
                    if (v.intact) StatusChip("Intact: ${v.filesChecked} files, ${v.recordsChecked} records checked", Tone.GOOD) else StatusChip("Damaged", Tone.BAD)
                    v.problems.forEach { Problem(it) }
                }
                busy?.let { Working(it) }
            }
        }
        item {
            Group("Share", "Exported files are not encrypted.") {
                if (x.readable && x.streams.any { it.unit != null && !it.sound }) ActionItem("Share sensors as CSV", "For spreadsheets and analysis", R.drawable.sym_table_chart, enabled = idle) {
                    work("Preparing the files") {
                        exports.deleteRecursively()
                        val csv = exportCsv(name, exports.path).map(::File)
                        withContext(Dispatchers.Main) { if (csv.isEmpty()) b.messages.tryEmit("This recording has no sensors.") else share(csv, "text/csv") }
                    }
                }
                if (x.streams.any { it.sound && it.records > 0u }) ActionItem("Share sound as WAV", "Plays everywhere", R.drawable.sym_graphic_eq, enabled = idle) {
                    work("Preparing the files") {
                        exports.deleteRecursively()
                        val wav = exportWav(name, null, exports.path)
                        val silent = wav.sumOf { it.filledFrames.toDouble() / it.rateHz.toDouble() }
                        if (silent > 0) b.messages.tryEmit("${number(silent)} s of sound were lost and are silent in the files.")
                        withContext(Dispatchers.Main) { share(wav.map { File(it.path) }, "audio/wav") }
                    }
                }
                if (x.streams.any { it.videoFiles.isNotEmpty() }) ActionItem("Share video as MP4", "Plays everywhere", R.drawable.sym_movie, enabled = idle) {
                    work("Preparing the files") {
                        exports.deleteRecursively()
                        exports.mkdirs()
                        val out = x.streams.flatMap { it.videoFiles }.map { v -> File(exports, "${name}_${File(v).name}").also { exportStandardMp4(File(v), it) } }
                        withContext(Dispatchers.Main) { share(out, "video/mp4") }
                    }
                }
                ActionItem("Save everything as ZIP", "The complete recording with its description", R.drawable.sym_folder_zip, enabled = idle) { saveZip.launch("$name.zip") }
            }
        }
        items(x.streams, { "${it.key.device}-${it.key.stream}" }) { st ->
            Section("${st.deviceName}: ${st.title}") {
                if (st.simulated) Simulated()
                if (st.unit != null) RecordedChart(b, name, st)
                if (st.sound && st.records > 0u) SoundPlayback(b, name, st)
                st.videoFiles.forEach { Playback(File(it)) }
                Fact("Stored", if (st.sound) duration(st.durationMs) else "${st.records}")
                val pieces = if (st.sound) " pieces of 20 ms" else ""
                if (st.missing > 0u) Fact("Lost on the network", "${st.missing}$pieces")
                if (st.dropped > 0u) Fact("Not stored", "${st.dropped}$pieces")
                st.error?.let { Problem(it) }
            }
        }
        item {
            Group("Manage") {
                ActionItem("Check for damage", "Compares every file with its checksum", R.drawable.sym_fact_check, enabled = idle) { work("Checking") { verified = verifyRecording(name) } }
                ActionItem("Delete", "This cannot be undone", R.drawable.sym_delete, danger = true, enabled = idle) { ask = true }
            }
        }
    }
    if (ask) Confirm("Delete $name?", "This cannot be undone.", "Delete", { ask = false }, danger = true) { b.act("Deleted.") { deleteRecording(name) }; back() }
}

@Composable
private fun RecordedChart(b: Bridge, session: String, st: SavedStream) {
    val block by produceState<SampleBlock?>(null, session, st.key) { b.act { value = loadSeries(session, st.key, 1000u) }.join() }
    val d = block ?: return
    val n = d.channels.toInt()
    val rows = remember(d) { List(d.timestampsNs.size) { i -> DoubleArray(n) { d.values[i * n + it] } } }
    LineChart(remember(d) { LongArray(d.timestampsNs.size) { d.timestampsNs[it].toLong() } }, rows, st.channels, unitLabel(st.unit.orEmpty()), live = false, say = if (st.sound) ::level else null)
    if (st.records > d.timestampsNs.size.toULong()) Hint(if (st.sound) "Loudness; shows a selection." else "Shows a selection; short peaks may be invisible. The CSV export has every value.")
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
    if (now != null) SideButton("Stop" + if (files!!.size > 1) ", part ${n + 1} of ${files!!.size}" else "", symbol = R.drawable.sym_stop) { files = null }
    else SideButton("Play sound", symbol = R.drawable.sym_play_arrow, enabled = !preparing) {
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
    }
}

@Composable
private fun Playback(file: File) {
    var open by remember { mutableStateOf(false) }
    if (!open) return SideButton("Play ${file.name}", symbol = R.drawable.sym_play_arrow) { open = true }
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
