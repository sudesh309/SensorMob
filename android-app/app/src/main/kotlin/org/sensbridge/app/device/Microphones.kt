package org.sensbridge.app.device

import android.Manifest.permission.RECORD_AUDIO
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager.PERMISSION_GRANTED
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioRecordingConfiguration
import android.media.AudioTimestamp
import android.media.MediaRecorder.AudioSource
import android.media.MicrophoneInfo
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.Process
import android.os.SystemClock
import org.sensbridge.core.Acquisition
import org.sensbridge.core.ClockSource
import org.sensbridge.core.SensorControlException
import org.sensbridge.core.SensorInfo
import org.sensbridge.core.SensorState
import org.sensbridge.core.SensorType
import org.sensbridge.core.ValueType
import java.util.concurrent.ConcurrentHashMap
import kotlin.math.abs
import kotlin.math.log10
import kotlin.math.sqrt

/** Where sound goes. */
interface MicrophoneSink {
    /**
     * [pcm] is only valid during the call. [firstFrame] is 0 for the first block
     * after a start. False if the block was not accepted.
     */
    fun sound(sensor: UInt, timestampNs: Long, firstFrame: Long, rateHz: Int, channels: Int, pcm: ByteArray): Boolean
    fun state(sensor: UInt, state: SensorState, error: String?)
    /** A microphone was plugged in or is described differently now. Must have taken effect on return. */
    fun listed(info: SensorInfo)
    fun gone(sensor: UInt)
}

/**
 * Every sound input Android lists, each as one microphone. A phone may combine
 * several physical microphones into one input; [facts] names them. Records only
 * while asked to.
 */
class Microphones(private val context: Context, private val sink: MicrophoneSink) {
    private class Input(val device: AudioDeviceInfo, var info: SensorInfo)

    private val audio = context.getSystemService(AudioManager::class.java)
    private val inputs = ConcurrentHashMap<UInt, Input>()
    private val captures = ConcurrentHashMap<UInt, Capture>()
    private val source by lazy {
        // Both leave out automatic level control; only the first promises a flat response.
        if (audio.getProperty(AudioManager.PROPERTY_SUPPORT_AUDIO_SOURCE_UNPROCESSED) == "true") AudioSource.UNPROCESSED else AudioSource.VOICE_RECOGNITION
    }

    val running get() = captures.isNotEmpty()

    /** Lists microphones without starting any. Needs no permission. */
    fun describe(): List<SensorInfo> = scan().values.map { it.info }

    /** Report microphones that are plugged in or out from now on. */
    fun watch() {
        val thread = HandlerThread("microphones").apply { start() }
        audio.registerAudioDeviceCallback(object : AudioDeviceCallback() {
            override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>) = update()
            override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>) = update()
        }, Handler(thread.looper))
    }

    private fun update() {
        val before = inputs.toMap()
        val now = scan()
        fun same(id: UInt) = before[id]?.device?.id == now[id]?.device?.id
        // Plugged out and in again it has the same id here, but what records from it is dead.
        before.keys.filterNot(::same).forEach { if (it !in now) inputs.remove(it); sink.gone(it) }
        now.filterNot { same(it.key) }.values.forEach { sink.listed(it.info) }
    }

    @Synchronized
    private fun scan(): Map<UInt, Input> {
        val used = HashSet<UInt>()
        val names = HashSet<String>()
        val found = LinkedHashMap<UInt, Input>()
        for (d in audio.getDevices(AudioManager.GET_DEVICES_INPUTS).filter { it.type !in NOT_MICROPHONES }.sortedBy { it.address }) {
            val product = d.productName.toString().filterNot(Char::isISOControl)
            val id = microphoneId(d.type, d.address, product, used).also(used::add)
            // What is already known, and perhaps running, stays as it is.
            inputs[id]?.takeIf { it.device.id == d.id }?.let { names += it.info.name; found[id] = it; continue }
            val base = microphoneName(d.type, d.address, product).take(100)
            val name = generateSequence(1) { it + 1 }.map { if (it == 1) base else "$base ($it)" }.first(names::add)
            val rates = soundRates(d.sampleRates.asList()) { bufferSize(it, 1) > 0 }
            val counts = d.channelCounts.asList() + d.channelIndexMasks.map(Int::countOneBits)
            found[id] = Input(d, info(id, name, rates, soundChannels(counts, bufferSize(rates.last(), 2) > 0)))
        }
        inputs.putAll(found)
        return found
    }

    private fun info(id: UInt, name: String, rates: List<Int>, channels: Int) = SensorInfo(
        id = id,
        kind = SensorType.Microphone,
        name = name,
        vendor = null,
        version = null,
        unit = "",
        valueType = ValueType.I16,
        channels = when (channels) { 1 -> listOf("sound"); 2 -> listOf("left", "right"); else -> List(channels) { "${it + 1}" } },
        rangeMin = Short.MIN_VALUE.toDouble(),
        rangeMax = Short.MAX_VALUE.toDouble(),
        resolution = 1.0,
        powerMa = null,
        minRateHz = rates.first().toDouble(),
        maxRateHz = rates.last().toDouble(),
        discreteRatesHz = rates.map(Int::toDouble),
        currentRateHz = null,
        method = Acquisition.ANDROID_AUDIO_RECORD,
        clock = ClockSource.ANDROID_ELAPSED_REALTIME,
        state = SensorState.AVAILABLE,
        error = null,
        simulated = false,
    )

    private fun physical(): List<MicrophoneInfo> = try {
        audio.microphones
    } catch (_: Exception) { // IOException, and RuntimeException on some devices
        listOf()
    }

    /** What is known about the physical microphones behind an input. */
    fun facts(id: UInt): List<Pair<String, String>> = buildList {
        val input = inputs[id] ?: return@buildList
        for (m in physical().filter { it.id == input.device.id }) {
            val place = when (m.location) {
                MicrophoneInfo.LOCATION_MAINBODY -> "in the phone"
                MicrophoneInfo.LOCATION_MAINBODY_MOVABLE -> "in a movable part of the phone"
                MicrophoneInfo.LOCATION_PERIPHERAL -> "in an accessory"
                else -> null
            }
            val more = listOfNotNull(
                m.address.ifBlank { null }, place,
                m.sensitivity.takeIf { it != MicrophoneInfo.SENSITIVITY_UNKNOWN }?.let { "$it dB relative to full scale at 94 dB sound level" },
                m.maxSpl.takeIf { it != MicrophoneInfo.SPL_UNKNOWN }?.let { "up to $it dB" },
            )
            add(m.description.ifBlank { "Microphone" } to more.joinToString().ifEmpty { "no details" })
        }
        val c = captures[id] ?: return@buildList
        val used = runCatching { c.record.activeMicrophones }.getOrDefault(listOf())
        if (used.isNotEmpty()) {
            add("Recording now" to used.joinToString { m -> m.description + m.channelMapping.joinToString("") { " → channel ${it.first + 1}" } })
        }
        if (input.device.type !in HEADSETS) add("Processing by Android" to if (source == AudioSource.UNPROCESSED) "none" else "as for speech recognition")
    }

    /** Start, re-rate or stop (null). Returns the rate in use. */
    @Synchronized
    fun demand(id: UInt, rateHz: Double?): Double {
        captures.remove(id)?.end()
        if (rateHz == null) return 0.0
        val input = inputs[id] ?: throw SensorControlException.Failed("this microphone is not available")
        if (context.checkSelfPermission(RECORD_AUDIO) != PERMISSION_GRANTED) {
            throw SensorControlException.Failed("microphone permission is missing; it can be given in Android's settings for this app")
        }
        val rate = rateHz.toInt()
        useHeadset(input.device, true)
        try {
            val wanted = input.info.channels.size
            // Only one channel is guaranteed to work, whatever Android reports.
            val (record, channels) = listOf(wanted, 2, 1).distinct().filter { it <= wanted }.firstNotNullOfOrNull { n -> open(input.device, rate, n)?.let { it to n } }
                ?: throw SensorControlException.Failed("Android refused to open the microphone")
            if (channels != wanted) {
                input.info = info(id, input.info.name, input.info.discreteRatesHz.map(Double::toInt), channels)
                sink.listed(input.info)
            }
            captures[id] = Capture(id, input.device, record, rate, channels).also { it.begin() }
        } catch (e: Exception) {
            captures.remove(id)
            useHeadset(input.device, false)
            throw e
        }
        return rate.toDouble()
    }

    @SuppressLint("MissingPermission") // checked by the caller
    private fun open(d: AudioDeviceInfo, rate: Int, channels: Int): AudioRecord? {
        val second = rate * channels * BYTES
        val format = AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(rate).apply {
            if (channels <= 2) setChannelMask(mask(channels)) else setChannelIndexMask((1 shl channels) - 1)
        }.build()
        val r = try {
            AudioRecord.Builder().setAudioSource(if (d.type in HEADSETS) AudioSource.MIC else source).setAudioFormat(format)
                .setBufferSizeInBytes((second / 2).coerceAtMost(MAX_BUFFER).coerceAtLeast(bufferSize(rate, channels.coerceAtMost(2)))).build()
        } catch (_: UnsupportedOperationException) {
            return null
        } catch (_: IllegalArgumentException) {
            return null
        }
        if (r.state != AudioRecord.STATE_INITIALIZED) {
            r.release()
            return null
        }
        r.setPreferredDevice(d)
        return r
    }

    /** A Bluetooth headset only sends sound while it is selected for communication. */
    private fun useHeadset(d: AudioDeviceInfo, on: Boolean) {
        if (d.type !in HEADSETS) return
        if (Build.VERSION.SDK_INT < 31) {
            @Suppress("DEPRECATION")
            if (on) audio.startBluetoothSco() else audio.stopBluetoothSco()
        } else if (on) {
            // The output side of the same headset stands for both directions.
            val out = audio.availableCommunicationDevices.let { all -> all.find { it.type == d.type && it.address == d.address } ?: all.find { it.type == d.type } }
            if (out == null || !audio.setCommunicationDevice(out)) throw SensorControlException.Failed("Android does not release the headset's microphone")
        } else audio.clearCommunicationDevice()
    }

    private inner class Capture(
        private val id: UInt, private val device: AudioDeviceInfo, val record: AudioRecord, private val rate: Int, private val channels: Int,
    ) : Thread("microphone") {
        @Volatile private var ending = false
        @Volatile private var silenced = false
        private var lostBefore = 0L
        private var told: Pair<SensorState, String?>? = SensorState.ACTIVE to null
        private val callback = if (Build.VERSION.SDK_INT < 29) null else object : AudioManager.AudioRecordingCallback() {
            override fun onRecordingConfigChanged(configs: List<AudioRecordingConfiguration>) {
                configs.find { it.clientAudioSessionId == record.audioSessionId }?.let { silenced = it.isClientSilenced }
            }
        }

        fun begin() {
            if (Build.VERSION.SDK_INT >= 29) record.registerAudioRecordingCallback(Runnable::run, callback!!)
            try {
                record.startRecording()
            } catch (_: IllegalStateException) { // reported below
            }
            if (record.recordingState != AudioRecord.RECORDSTATE_RECORDING) {
                close()
                throw SensorControlException.Failed("Android did not start the microphone; another app may be using it")
            }
            start()
        }

        /** Returns when no more sound will be delivered. */
        fun end() {
            ending = true
            runCatching { record.stop() } // ends a waiting read()
            if (this != currentThread()) join(2000)
            useHeadset(device, false)
        }

        override fun run() {
            Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
            val frames = rate / BLOCKS_PER_SECOND
            val pcm = ByteArray(frames * channels * BYTES)
            val clock = SoundClock(rate)
            val stamp = AudioTimestamp()
            var blocks = 0
            var origin: Long? = null
            try {
                while (!ending) {
                    var n = 0
                    while (n < pcm.size) {
                        val k = record.read(pcm, n, pcm.size - n)
                        if (ending) return
                        if (k <= 0) return tell(SensorState.FAULTED, "Android stopped delivering sound (error $k)")
                        n += k
                    }
                    val now = SystemClock.elapsedRealtimeNanos()
                    val known = record.getTimestamp(stamp, AudioTimestamp.TIMEBASE_BOOTTIME) == AudioRecord.SUCCESS && abs(now - stamp.nanoTime) < 10_000_000_000
                    val at = clock.next(frames, if (known) stamp.framePosition else null, stamp.nanoTime, now)
                    if (blocks == 0) seeSilenced()
                    if (blocks++ % BLOCKS_PER_SECOND == 5) check(clock)
                    // Android delivers zeros then. That is not what the microphone hears, so it is a gap.
                    if (!silenced && sink.sound(id, at.timeNs, at.frame - (origin ?: at.frame), rate, channels, pcm)) origin = origin ?: at.frame
                }
            } catch (e: RuntimeException) { // would otherwise end the whole app
                tell(SensorState.FAULTED, "recording ended: ${e.message ?: e}")
            } finally {
                close()
            }
        }

        private fun close() {
            if (Build.VERSION.SDK_INT >= 29) record.unregisterAudioRecordingCallback(callback!!)
            record.release()
        }

        /** The callback only reports changes, not how things were at the start. */
        private fun seeSilenced() {
            if (Build.VERSION.SDK_INT >= 29) runCatching { record.activeRecordingConfiguration }.getOrNull()?.let { silenced = it.isClientSilenced }
        }

        private fun check(clock: SoundClock) {
            seeSilenced()
            val other = record.routedDevice?.takeIf { it.id != device.id }
            when {
                silenced -> tell(SensorState.TEMPORARILY_UNAVAILABLE, "Android has silenced it: another app is using the microphone, or access to it is switched off")
                other != null -> tell(SensorState.ACTIVE, "Android records from another microphone instead: ${microphoneName(other.type, other.address, other.productName.toString())}")
                clock.lost > lostBefore -> tell(SensorState.ACTIVE, "the phone is too busy; some sound is being lost")
                !clock.measured -> tell(SensorState.ACTIVE, "this phone does not report when sound was recorded; the times are estimates")
                else -> tell(SensorState.ACTIVE, null)
            }
            lostBefore = clock.lost
        }

        private fun tell(s: SensorState, error: String?) {
            if (told != s to error) sink.state(id, s, error)
            told = s to error
        }
    }

    private fun bufferSize(rate: Int, channels: Int) = AudioRecord.getMinBufferSize(rate, mask(channels), AudioFormat.ENCODING_PCM_16BIT)
    private fun mask(channels: Int) = if (channels == 1) AudioFormat.CHANNEL_IN_MONO else AudioFormat.CHANNEL_IN_STEREO

    companion object {
        const val BLOCKS_PER_SECOND = 50
        private const val BYTES = 2
        private const val MAX_BUFFER = 512 * 1024
        private val HEADSETS = setOf(AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLE_HEADSET)

        /** Ids of microphones have a range of their own. */
        fun isMicrophone(sensor: UInt) = sensor shr 24 == 0x7eu
    }
}

/** Inputs that carry something else than what a microphone hears. */
internal val NOT_MICROPHONES = setOf(
    AudioDeviceInfo.TYPE_TELEPHONY, AudioDeviceInfo.TYPE_FM_TUNER, AudioDeviceInfo.TYPE_TV_TUNER, AudioDeviceInfo.TYPE_REMOTE_SUBMIX,
    AudioDeviceInfo.TYPE_HDMI, AudioDeviceInfo.TYPE_HDMI_ARC, AudioDeviceInfo.TYPE_HDMI_EARC, 28, // echo reference; the constant is not public
)
/** The only one Android guarantees. */
private const val GUARANTEED_RATE = 44_100

/**
 * The same for the same microphone after restarting the phone, unlike
 * `AudioDeviceInfo.id`. USB addresses depend on the order of plugging in, so
 * there the product decides.
 */
internal fun microphoneId(type: Int, address: String, product: String, used: Set<UInt>): UInt {
    val usb = type in setOf(AudioDeviceInfo.TYPE_USB_DEVICE, AudioDeviceInfo.TYPE_USB_HEADSET, AudioDeviceInfo.TYPE_USB_ACCESSORY)
    val hash = (if (usb) product else "$address/$product").hashCode()
    val first = (hash xor (hash ushr 16)) and 0xffff
    return generateSequence(first) { (it + 1) and 0xffff }.map { 0x7e000000u or ((type and 0xff) shl 16).toUInt() or it.toUInt() }.first { it !in used }
}

internal fun microphoneName(type: Int, address: String, product: String): String {
    val kind = when (type) {
        AudioDeviceInfo.TYPE_BUILTIN_MIC -> return "Built-in microphone" + if (address.isBlank()) "" else ", $address"
        AudioDeviceInfo.TYPE_WIRED_HEADSET -> "Headset microphone"
        AudioDeviceInfo.TYPE_USB_DEVICE, AudioDeviceInfo.TYPE_USB_ACCESSORY, AudioDeviceInfo.TYPE_USB_HEADSET -> "USB microphone"
        AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLE_HEADSET -> "Bluetooth microphone"
        AudioDeviceInfo.TYPE_LINE_ANALOG, AudioDeviceInfo.TYPE_LINE_DIGITAL, AudioDeviceInfo.TYPE_AUX_LINE -> "Line input"
        else -> "Sound input of type $type"
    }
    // Without a name of its own an accessory carries that of the phone.
    return if (product.isBlank() || product == Build.MODEL) kind else "$kind, $product"
}

/** An empty list means that Android accepts any rate. */
internal fun soundRates(reported: List<Int>, works: (Int) -> Boolean): List<Int> =
    reported.filter { it in 4_000..192_000 }.distinct().sorted().ifEmpty { listOf(8_000, 16_000, 32_000, 44_100, 48_000).filter(works) }.ifEmpty { listOf(GUARANTEED_RATE) }

/** As many channels as possible: they may belong to different microphones. */
internal fun soundChannels(reported: List<Int>, stereoWorks: Boolean): Int =
    reported.filter { it in 1..8 }.maxOrNull() ?: if (stereoWorks) 2 else 1

/** Gives each block of sound its position and time, and notices lost sound. */
internal class SoundClock(private val rate: Int) {
    data class At(val frame: Long, val timeNs: Long)

    private var read = 0L
    /** Frames that Android discarded. */
    var lost = 0L
        private set
    /** Time of position 0; follows the slightly different speed of the sound clock. */
    private var start: Long? = null
    private var everMeasured = false
    /** Whether the last time came from Android and is not an estimate. */
    var measured = false
        private set

    /**
     * For [frames] frames just read. Android says that its frame [stampFrame]
     * was recorded at [stampNs]; null if it does not know.
     */
    fun next(frames: Int, stampFrame: Long?, stampNs: Long, nowNs: Long): At {
        measured = stampFrame != null
        val time = if (stampFrame != null) stampNs + ns(read - stampFrame) else (start ?: (nowNs - ns(frames.toLong()))) + ns(read + lost)
        // If the app is not fast enough, Android discards sound. Its own count
        // leaves that out, but the time moves on. Many small losses add up here,
        // because only the difference that two clocks can have is forgiven.
        val late = if (everMeasured) time - ns(read + lost) - start!! else 0
        if (late > LOST_NS) lost += late * rate / 1_000_000_000
        val forgiven = ns(frames.toLong()) / 1000
        start = when {
            !everMeasured || late < -LOST_NS -> time - ns(read + lost)
            late > LOST_NS -> start
            else -> start!! + late.coerceIn(-forgiven, forgiven)
        }
        everMeasured = everMeasured || measured
        val at = At(read + lost, time)
        read += frames
        return at
    }

    private fun ns(frames: Long) = frames * 1_000_000_000 / rate

    private companion object {
        /** Reported times waver by a few milliseconds. */
        const val LOST_NS = 30_000_000L
    }
}

/** Level of each channel in dB relative to full scale; at least -120. */
internal fun levels(pcm: ByteArray, channels: Int): DoubleArray {
    val squares = DoubleArray(channels)
    for (i in 0 until pcm.size / 2) {
        val v = (pcm[2 * i].toInt() and 0xff) or (pcm[2 * i + 1].toInt() shl 8)
        squares[i % channels] += v.toDouble() * v
    }
    val frames = maxOf(1, pcm.size / 2 / channels)
    return DoubleArray(channels) { maxOf(-120.0, 20 * log10(sqrt(squares[it] / frames) / 32768)) }
}
