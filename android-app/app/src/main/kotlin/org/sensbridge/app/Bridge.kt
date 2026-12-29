package org.sensbridge.app

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.view.Surface
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.sensbridge.app.device.Bluetooth
import org.sensbridge.app.device.CameraChoice
import org.sensbridge.app.device.CameraStreamer
import org.sensbridge.app.device.PhoneSensors
import org.sensbridge.app.device.SensorSink
import org.sensbridge.app.device.VideoSettings
import org.sensbridge.app.device.VideoSink
import org.sensbridge.app.device.pickSize
import org.sensbridge.app.device.uprightRotation
import org.sensbridge.core.*
import java.io.File
import java.util.concurrent.ConcurrentHashMap

data class State(
    val peers: List<PeerInfo> = listOf(),
    val paired: List<PairedDevice> = listOf(),
    val details: Map<String, DeviceDetails> = mapOf(),
    val own: DeviceDetails? = null,
    val recording: RecordingStatus? = null,
    val camera: Int? = null,
    val cameraError: String? = null,
    /** Received readings that this phone was too slow to show. */
    val notShown: ULong = 0u,
) {
    fun peer(id: String) = peers.find { it.id == id }
    fun connected(id: String) = peer(id)?.state == LinkState.CONNECTED
}

/**
 * The one owner of the Rust core, the phone's sensors and its camera. Lives as
 * long as the process; [BridgeService] keeps the process alive while needed.
 */
class Bridge(private val context: Context) {
    val prefs = Prefs(context)
    val bluetooth = Bluetooth(context)
    val recordingsDir = File(context.filesDir, "recordings")
    val live = LiveValues()
    /** Why the core could not start. The user must decide what to do about it. */
    val startError = MutableStateFlow<String?>(null)
    /** Short texts for the user. */
    val messages = MutableSharedFlow<String>(extraBufferCapacity = 16)
    val log = MutableStateFlow<List<String>>(listOf())

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val mutable = MutableStateFlow(State())
    val state: StateFlow<State> = mutable.asStateFlow()

    private var core: SensBridge? = null
    private val sensors = PhoneSensors(context, FromSensors())
    private val streamer = CameraStreamer(context, FromCamera())
    val cameras: List<CameraChoice> by lazy { runCatching { streamer.cameras() }.getOrDefault(listOf()) }
    private val enabled = ConcurrentHashMap<UInt, Double>()
    private val searching = ConcurrentHashMap<String, Job>()

    init {
        open()
    }

    val isReady get() = core != null

    private fun open() {
        try {
            val c = SensBridge(
                Settings(
                    deviceName = prefs.phoneName,
                    appVersion = BuildConfig.VERSION_NAME,
                    stateDir = File(context.noBackupFilesDir, "state").path,
                    recordingsDir = recordingsDir.path,
                    keepFreeBytes = prefs.keepFreeMb.toULong() * 1_000_000u,
                    dropVideoFirst = prefs.dropVideoFirst,
                ),
                IdentityStore(context).loadOrCreate(),
                FromCore(),
            )
            sensors.describe().forEach { s -> runCatching { c.putSensor(s) }.onFailure { note("sensor ${s.name}: ${it.message}") } }
            c.setTelemetryQos(if (prefs.lowLatency) Qos.LOW_LATENCY else Qos.RELIABLE)
            core = c
        } catch (e: Exception) {
            startError.value = e.message ?: e.toString()
            return
        }
        useWifi()
        scope.launch {
            attempt { core().recoverRecordings() }?.takeIf { it.isNotEmpty() }?.let { say("Repaired after an interruption: ${it.joinToString()}") }
        }
        scope.launch {
            while (true) {
                refresh()
                delay(1000)
            }
        }
    }

    /** Give up the old identity. Every device must be paired again. */
    fun resetIdentity() {
        IdentityStore(context).reset()
        File(context.noBackupFilesDir, "state").deleteRecursively()
        startError.value = null
        open()
    }

    private fun core() = core ?: throw IllegalStateException("The core is not running.")

    /** Boards are on the local network, so prefer Wi-Fi even if it has no internet. */
    private fun useWifi() {
        val cm = context.getSystemService(ConnectivityManager::class.java)
        val request = NetworkRequest.Builder().addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET).build()
        cm.registerNetworkCallback(request, object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(n: Network) { cm.bindProcessToNetwork(n) }
            override fun onLost(n: Network) { if (cm.boundNetworkForProcess == n) cm.bindProcessToNetwork(null) }
        })
    }

    private fun refresh() {
        val c = core ?: return
        val paired = c.pairedDevices()
        val details = paired.mapNotNull { p -> c.deviceDetails(p.id)?.let { p.id to it } }.toMap()
        val peers = c.peers()
        val own = c.ownDetails()
        val rec = c.recordingStatus()
        mutable.update { it.copy(peers = peers, paired = paired, details = details, own = own, recording = rec, notShown = c.displaySkipped()) }
        BridgeService.update(context, serviceNeeds())
    }

    /** Runs [f] in the background and shows its error, if any. */
    fun act(done: String? = null, f: suspend SensBridge.() -> Unit): Job = scope.launch {
        attempt { core().f(); done?.let(::say) }
        refresh()
    }

    private inline fun <T> attempt(f: () -> T): T? = try {
        f()
    } catch (e: Exception) {
        if (e is kotlinx.coroutines.CancellationException) throw e
        say(e.message ?: e.toString())
        null
    }

    private fun say(s: String) {
        messages.tryEmit(s)
        note(s)
    }

    /** For the diagnostics screen. Must not contain readings, codes or keys. */
    private fun note(s: String) = log.update {
        val t = java.time.LocalTime.now().truncatedTo(java.time.temporal.ChronoUnit.SECONDS)
        (it + "$t $s").takeLast(300)
    }

    // ---- devices ----

    fun connect(id: String) = act {
        prefs.setWanted(id, true)
        connect(id, wifi(id), ble(id))
    }

    private fun wifi(id: String) = prefs.reach(id).let { r -> listOfNotNull(r.host?.let { Endpoint(it, r.port.toUShort()) }) }
    private fun ble(id: String) = prefs.reach(id).let { r -> listOfNotNull(r.bluetooth?.let { bluetooth.opener(it, r.lowEnergy) }) }

    fun disconnect(id: String) = act {
        prefs.setWanted(id, false)
        searching.remove(id)?.cancel()
        disconnect(id)
    }

    fun unpair(id: String) = act("Unpaired.") {
        searching.remove(id)?.cancel()
        unpair(id)
        prefs.forget(id)
    }

    /** Called when the app comes to the foreground. */
    fun reconnectWanted() {
        val c = core ?: return
        c.pairedDevices().filter { prefs.wanted(it.id) && state.value.peer(it.id)?.state in setOf(null, LinkState.DISCONNECTED) }.forEach { connect(it.id) }
    }

    /** The router may have given the board another address. */
    private fun searchAgain(id: String) {
        if (searching[id]?.isActive == true) return
        searching[id] = scope.launch {
            while (prefs.wanted(id) && !state.value.connected(id)) {
                val old = prefs.reach(id)
                val found = runCatching { discover(2000u, listOf()) }.getOrDefault(listOf()).find { it.id == id }
                if (found != null && (found.host != old.host || found.port.toInt() != old.port)) {
                    prefs.setReach(id, old.copy(host = found.host, port = found.port.toInt()))
                    attempt { core().connect(id, wifi(id), ble(id)) }
                }
                delay(15_000)
            }
        }
    }

    // ---- sensors ----

    fun enabledRate(sensor: UInt): Double? = enabled[sensor]

    fun enableSensor(sensor: UInt, rateHz: Double?) = act {
        if (sensor == PhoneSensors.LOCATION && rateHz != null) BridgeService.update(context, serviceNeeds() + BridgeService.Need.LOCATION)
        enableSensor(sensor, rateHz)
        if (rateHz == null) enabled.remove(sensor) else enabled[sensor] = rateHz
    }

    // ---- camera ----

    fun startCamera(c: CameraChoice, displayRotation: Int, preview: Surface?) = act {
        val size = pickSize(c.sizes, prefs.videoHeight)
        val v = VideoSettings(size, prefs.videoFps, prefs.videoKbps * 1000, uprightRotation(c.sensorOrientation, displayRotation, c.front))
        BridgeService.update(context, serviceNeeds() + BridgeService.Need.CAMERA)
        stopCameraNow()
        val info = CameraInfo(
            c.number.toUInt(), c.label, c.front, size.width.toUShort(), size.height.toUShort(), v.fps.toUShort(),
            v.bitrate.toUInt(), streamer.hardwareEncoder(v), SensorState.ACTIVE, false,
        )
        putCamera(info)
        try {
            streamer.start(c, v, preview)
        } catch (e: Exception) {
            removeCamera(info.id)
            throw e
        }
        mutable.update { it.copy(camera = c.number, cameraError = null) }
    }

    fun stopCamera() = act { stopCameraNow() }

    private fun stopCameraNow() {
        streamer.stop()
        state.value.camera?.let { n -> runCatching { core().removeCamera(n.toUInt()) } }
        mutable.update { it.copy(camera = null) }
    }

    fun setPreview(s: Surface?) = streamer.setPreview(s)

    /** Everything that may run in the background, off. For the notification's button. */
    fun stopAll() = act {
        if (recordingStatus().state == RecordState.RECORDING) stopRecording()
        stopCameraNow()
        enabled.keys.toList().forEach { enableSensor(it, null) }
        enabled.clear()
        pairedDevices().forEach { prefs.setWanted(it.id, false); disconnect(it.id) }
        searching.values.forEach { it.cancel() }
        waitRecordingFinished(30_000u)
    }

    /** An app never shuts down in an orderly way; only tests start it twice in one process. */
    internal fun shutdownForTest() {
        scope.cancel()
        core?.shutdown()
        core = null
    }

    private fun serviceNeeds(): Set<BridgeService.Need> = buildSet {
        val s = mutable.value
        if (s.peers.any { it.state != LinkState.DISCONNECTED && it.state != LinkState.FAILED } || enabled.isNotEmpty() ||
            s.recording?.state in setOf(RecordState.RECORDING, RecordState.FINALIZING)
        ) add(BridgeService.Need.CONNECTION)
        if (s.camera != null) add(BridgeService.Need.CAMERA)
        if (s.own?.sensors?.any { it.id == PhoneSensors.LOCATION && it.state == SensorState.ACTIVE } == true) add(BridgeService.Need.LOCATION)
    }

    // ---- callbacks; all of them must return quickly and never throw ----

    private inner class FromCore : AppCallbacks {
        override fun onEvent(event: AppEvent) {
            when (event) {
                is AppEvent.KeyframeNeeded -> streamer.requestKeyframe()
                is AppEvent.VideoBitrate -> streamer.setBitrate(event.bps.toInt())
                is AppEvent.RequestFailed -> say("The device refused: ${event.reason} ${event.detail}")
                is AppEvent.Paired -> say("Paired with ${event.name}.")
                is AppEvent.Connection -> {
                    note("${event.device.take(8)}: ${event.state} ${event.transport ?: ""} ${event.detail ?: ""}")
                    if (event.state == LinkState.RECONNECTING || event.state == LinkState.FAILED) searchAgain(event.device)
                }
                is AppEvent.StreamClosed -> note("${event.device.take(8)}: stream ${event.stream} closed, ${event.reason}")
                is AppEvent.DatagramPath -> note("${event.device.take(8)}: UDP ${if (event.up) "in use" else "not available"}")
                else -> Unit
            }
            scope.launch { refresh() }
        }

        override fun onSamples(device: String, stream: UInt, block: SampleBlock) = live.add(device, stream, block)

        // No board sends video yet; recording it does not need this callback.
        override fun onVideo(packet: VideoPacket) = Unit

        override fun setSensorDemand(sensor: UInt, rateHz: Double?): Double = try {
            sensors.demand(sensor, rateHz)
        } catch (e: SensorControlException) {
            throw e
        } catch (e: Exception) {
            throw SensorControlException.Failed(e.message ?: e.toString())
        }
    }

    private inner class FromSensors : SensorSink {
        override fun f32(sensor: UInt, timestampNs: Long, accuracy: Int, values: FloatArray) {
            live.add(LiveValues.OWN, sensor, timestampNs, DoubleArray(values.size) { values[it].toDouble() })
            runCatching { core?.publishF32(sensor, timestampNs.toULong(), accuracy.toByte(), values.asList()) }
        }
        override fun f64(sensor: UInt, timestampNs: Long, accuracy: Int, values: DoubleArray) {
            live.add(LiveValues.OWN, sensor, timestampNs, values)
            runCatching { core?.publishF64(sensor, timestampNs.toULong(), accuracy.toByte(), values.asList()) }
        }
        override fun state(sensor: UInt, state: SensorState, error: String?) {
            // Not on the sensor thread: the core may call back into it.
            scope.launch { runCatching { core?.setSensorState(sensor, state, error) } }
        }
    }

    private inner class FromCamera : VideoSink {
        override fun config(camera: Int, rotation: Int, data: ByteArray) {
            runCatching { core?.publishCodecConfig(camera.toUInt(), rotation.toUShort(), data) }
        }
        override fun frame(camera: Int, timestampNs: Long, keyframe: Boolean, rotation: Int, data: ByteArray) {
            runCatching { core?.publishFrame(camera.toUInt(), timestampNs.toULong(), keyframe, rotation.toUShort(), data) }
        }
        override fun failed(camera: Int, why: String) {
            mutable.update { it.copy(cameraError = why) }
            say(why)
            stopCamera()
        }
    }
}
