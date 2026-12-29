package org.sensbridge.app.device

import android.Manifest.permission.CAMERA
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager.PERMISSION_GRANTED
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.hardware.camera2.params.OutputConfiguration
import android.hardware.camera2.params.SessionConfiguration
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.util.Range
import android.util.Size
import android.view.Surface
import kotlin.math.abs

data class CameraChoice(
    val number: Int,
    val cameraId: String,
    val front: Boolean,
    val sizes: List<Size>,
    val fpsRanges: List<Range<Int>>,
    val sensorOrientation: Int,
    val realtimeClock: Boolean,
) {
    val label get() = "${if (front) "Front" else "Back"} camera $cameraId"
}

data class VideoSettings(val size: Size, val fps: Int, val bitrate: Int, val rotation: Int)

interface VideoSink {
    fun config(camera: Int, rotation: Int, data: ByteArray)
    fun frame(camera: Int, timestampNs: Long, keyframe: Boolean, rotation: Int, data: ByteArray)
    /** The stream has ended by itself. */
    fun failed(camera: Int, why: String)
}

private const val AVC = MediaFormat.MIMETYPE_VIDEO_AVC

/** Camera2 feeding an H.264 encoder through a surface: no copies, no conversion. */
class CameraStreamer(private val context: Context, private val sink: VideoSink) {
    private val manager = context.getSystemService(CameraManager::class.java)
    private val executorThread = HandlerThread("camera").apply { start() }
    private val handler = Handler(executorThread.looper)
    private var run: Run? = null

    fun cameras(): List<CameraChoice> = manager.cameraIdList.mapIndexedNotNull { n, id ->
        val c = manager.getCameraCharacteristics(id)
        val sizes = c[CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP]?.getOutputSizes(MediaCodec::class.java)
        val fps = c[CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES]
        if (sizes.isNullOrEmpty() || fps.isNullOrEmpty()) return@mapIndexedNotNull null
        CameraChoice(
            n, id, c[CameraCharacteristics.LENS_FACING] == CameraCharacteristics.LENS_FACING_FRONT,
            sizes.toList(), fps.toList(), c[CameraCharacteristics.SENSOR_ORIENTATION] ?: 0,
            c[CameraCharacteristics.SENSOR_INFO_TIMESTAMP_SOURCE] == CameraCharacteristics.SENSOR_INFO_TIMESTAMP_SOURCE_REALTIME,
        )
    }

    /** Whether the encoder Android would pick runs in hardware; null before API 29, which cannot tell. */
    fun hardwareEncoder(v: VideoSettings): Boolean? {
        val name = MediaCodecList(MediaCodecList.REGULAR_CODECS).findEncoderForFormat(format(v)) ?: return false
        val info = MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.first { it.name == name }
        return if (Build.VERSION.SDK_INT >= 29) info.isHardwareAccelerated else null
    }

    fun start(c: CameraChoice, v: VideoSettings, preview: Surface?) {
        stop()
        if (context.checkSelfPermission(CAMERA) != PERMISSION_GRANTED) throw SecurityException("The camera permission is missing.")
        run = Run(c, v, preview).also { it.open() }
    }

    /** Returns once camera and encoder are released. */
    fun stop() {
        run?.close()
        run = null
    }

    /** The preview may come and go; streaming continues. */
    fun setPreview(s: Surface?) { run?.setPreview(s) }
    fun requestKeyframe() { run?.parameter(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0) }
    fun setBitrate(bps: Int) { run?.parameter(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, bps) }

    private fun format(v: VideoSettings) = MediaFormat.createVideoFormat(AVC, v.size.width, v.size.height).apply {
        setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
        setInteger(MediaFormat.KEY_BIT_RATE, v.bitrate)
        setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 2)
        // The frame rate is set after choosing the encoder, see findEncoderForFormat.
    }

    private inner class Run(val c: CameraChoice, val v: VideoSettings, private var preview: Surface?) {
        private val encoder: MediaCodec
        private val input: Surface
        private var device: CameraDevice? = null
        private var session: CameraCaptureSession? = null
        private var toRealtime: Long? = null
        @Volatile private var closed = false

        init {
            val name = MediaCodecList(MediaCodecList.REGULAR_CODECS).findEncoderForFormat(format(v))
                ?: throw IllegalStateException("No H.264 encoder for ${v.size.width}x${v.size.height}.")
            encoder = MediaCodec.createByCodecName(name)
            try {
                encoder.setCallback(Encoded(), handler)
                val f = format(v).apply {
                    setInteger(MediaFormat.KEY_FRAME_RATE, v.fps)
                    setInteger(MediaFormat.KEY_PRIORITY, 0)
                    // Reordered frames would add latency and break timestamps.
                    if (Build.VERSION.SDK_INT >= 29) setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
                    val caps = encoder.codecInfo.getCapabilitiesForType(AVC).encoderCapabilities
                    if (caps?.isBitrateModeSupported(MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR) == true) {
                        setInteger(MediaFormat.KEY_BITRATE_MODE, MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR)
                    }
                }
                encoder.configure(f, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                input = encoder.createInputSurface()
                encoder.start()
            } catch (e: Exception) {
                encoder.release()
                throw e
            }
        }

        @SuppressLint("MissingPermission") // checked in start()
        fun open() = try {
            manager.openCamera(c.cameraId, object : CameraDevice.StateCallback() {
                override fun onOpened(d: CameraDevice) {
                    if (closed) return d.close()
                    device = d
                    configure()
                }
                override fun onDisconnected(d: CameraDevice) = fail(d, "Another app took the camera.")
                override fun onError(d: CameraDevice, code: Int) = fail(d, "Camera error $code.")
            }, handler)
        } catch (e: Exception) {
            close()
            throw e
        }

        private fun fail(d: CameraDevice?, why: String) {
            d?.close()
            if (!closed) sink.failed(c.number, why)
        }

        fun setPreview(s: Surface?) {
            handler.post {
                if (preview === s || closed) return@post
                preview = s
                if (device != null) configure()
            }
        }

        private fun configure() {
            val d = device ?: return
            val outputs = listOfNotNull(input, preview?.takeIf { it.isValid })
            val configs = outputs.map { s ->
                OutputConfiguration(s).apply {
                    // Otherwise Android may hand the encoder another clock.
                    if (Build.VERSION.SDK_INT >= 33 && s === input && c.realtimeClock) {
                        timestampBase = OutputConfiguration.TIMESTAMP_BASE_REALTIME
                    }
                }
            }
            val callback = object : CameraCaptureSession.StateCallback() {
                override fun onConfigured(s: CameraCaptureSession) {
                    if (closed) return
                    session = s
                    try {
                        val r = d.createCaptureRequest(CameraDevice.TEMPLATE_RECORD)
                        outputs.forEach(r::addTarget)
                        fpsRange(c.fpsRanges, v.fps)?.let { r[CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE] = it }
                        r[CaptureRequest.CONTROL_AF_MODE] = CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO
                        s.setRepeatingRequest(r.build(), null, handler)
                    } catch (e: Exception) { // closed or reconfigured meanwhile
                        if (session === s) fail(d, "The camera did not start: ${e.message}")
                    }
                }
                override fun onConfigureFailed(s: CameraCaptureSession) = fail(d, "The camera does not support these settings.")
            }
            session = null
            try {
                d.createCaptureSession(SessionConfiguration(SessionConfiguration.SESSION_REGULAR, configs, handler::post, callback))
            } catch (e: Exception) {
                fail(d, "The camera could not be set up: ${e.message}")
            }
        }

        fun parameter(key: String, value: Int) {
            handler.post { if (!closed) runCatching { encoder.setParameters(Bundle().apply { putInt(key, value) }) } }
        }

        private inner class Encoded : MediaCodec.Callback() {
            override fun onInputBufferAvailable(m: MediaCodec, i: Int) = Unit
            override fun onOutputFormatChanged(m: MediaCodec, f: MediaFormat) = Unit
            override fun onError(m: MediaCodec, e: MediaCodec.CodecException) = fail(device, "The encoder failed: ${e.message}")
            override fun onOutputBufferAvailable(m: MediaCodec, i: Int, b: MediaCodec.BufferInfo) {
                if (closed) return
                val data = ByteArray(b.size)
                m.getOutputBuffer(i)!!.apply { position(b.offset) }.get(data)
                m.releaseOutputBuffer(i, false)
                if (b.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) {
                    sink.config(c.number, v.rotation, data)
                } else if (b.size > 0) {
                    val key = b.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0
                    sink.frame(c.number, realtime(b.presentationTimeUs * 1000), key, v.rotation, data)
                }
            }
        }

        /**
         * Cameras stamp frames with one of two clocks of the phone. Both run
         * equally while the phone is awake, as it is now, so the difference is
         * measured once and frames get `elapsedRealtimeNanos` like all sensors.
         */
        private fun realtime(t: Long): Long {
            val offset = toRealtime ?: run {
                val real = SystemClock.elapsedRealtimeNanos()
                clockOffset(t, real, System.nanoTime()).also { toRealtime = it }
            }
            return t + offset
        }

        fun close() {
            val done = java.util.concurrent.CountDownLatch(1)
            handler.post {
                closed = true
                runCatching { session?.close() }
                runCatching { device?.close() }
                runCatching { encoder.stop() }
                encoder.release()
                input.release()
                done.countDown()
            }
            done.await(5, java.util.concurrent.TimeUnit.SECONDS)
        }
    }
}

/** 0 if [frame] already is on the realtime clock, else what to add to the monotonic one. */
internal fun clockOffset(frame: Long, realtime: Long, monotonic: Long): Long =
    if (abs(realtime - frame) <= abs(monotonic - frame)) 0 else realtime - monotonic

/** The steadiest range that contains the wanted rate. */
internal fun fpsRange(all: List<Range<Int>>, fps: Int): Range<Int>? =
    all.filter { it.upper == fps }.maxByOrNull { it.lower } ?: all.filter { fps in it.lower..it.upper }.minByOrNull { it.upper }

/** The supported 16:9 size nearest to the wanted height, or the nearest of any shape. */
internal fun pickSize(all: List<Size>, height: Int): Size {
    val wide = all.filter { it.width * 9 == it.height * 16 || it == Size(1920, 1088) }
    return wide.ifEmpty { all }.minBy { abs(it.height - height) }
}

/** Clockwise turn that puts the picture upright. [display] is the turn of the screen in degrees. */
internal fun uprightRotation(sensor: Int, display: Int, front: Boolean): Int =
    if (front) (sensor + display) % 360 else (sensor - display + 360) % 360
