package org.sensbridge.app

import android.Manifest.permission
import android.hardware.Sensor
import android.media.MediaExtractor
import android.media.MediaFormat
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.After
import org.junit.Assert.*
import org.junit.Assume.assumeNotNull
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.JUnit4
import org.sensbridge.app.device.exportStandardMp4
import org.sensbridge.app.device.sensorId
import org.sensbridge.core.Endpoint
import org.sensbridge.core.LinkState
import org.sensbridge.core.RecordMode
import org.sensbridge.core.RecordState
import org.sensbridge.core.SavedSession
import org.sensbridge.core.VerifyResult
import java.io.File
import java.util.concurrent.TimeUnit

/**
 * What only Android itself can show: its Keystore, camera, encoder and muxer.
 * On an emulator the sensors and the camera picture are simulated by it.
 *
 * With the arguments host, port and code it also pairs with a running daemon:
 *   adb shell am instrument -w -e host 10.0.2.2 -e port 47801 -e code XXXX ...
 */
@RunWith(JUnit4::class)
class OnDeviceTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val app = instrumentation.targetContext.applicationContext as App
    private val bridge get() = app.bridge
    private val accelerometer = sensorId(Sensor.TYPE_ACCELEROMETER, 0)

    private fun waitFor(what: String, seconds: Long = 90, check: () -> Boolean) {
        val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(seconds)
        while (!check()) {
            if (System.nanoTime() > end) fail("timed out: $what; ${bridge.state.value.recording} ${bridge.state.value.cameraError} ${bridge.log.value}")
            Thread.sleep(100)
        }
    }

    private fun <T : Any> ask(f: suspend org.sensbridge.core.SensBridge.() -> T): T {
        var r: T? = null
        bridge.act { r = f() }
        waitFor("answer") { r != null }
        return r!!
    }

    private fun record(mode: RecordMode, until: () -> Boolean): SavedSession {
        val before = ask { recordings() }.map { it.name }.toSet()
        bridge.act { startRecording(mode, listOf(), listOf()) }
        waitFor("recording") { bridge.state.value.recording?.state == RecordState.RECORDING }
        waitFor("enough data", check = until)
        bridge.act { stopRecording() }
        waitFor("finished") { bridge.state.value.recording?.state == RecordState.OFF }
        return ask { recordings() }.single { it.name !in before }
    }

    private fun stored() = bridge.state.value.recording?.streams?.sumOf { it.records } ?: 0u

    @After fun off() {
        bridge.stopAll()
        waitFor("everything off") { bridge.state.value.camera == null && bridge.state.value.recording?.state == RecordState.OFF }
    }

    @Test fun identityIsKeptInTheKeystore() {
        assertNull(bridge.startError.value)
        val file = app.noBackupFilesDir.walk().single { it.name.startsWith("identity") && it.isFile }
        val first = IdentityStore(app).loadOrCreate()
        assertArrayEquals(first, IdentityStore(app).loadOrCreate())
        val stored = file.readBytes()
        assertFalse("the key must not be readable in the file", stored.asList().windowed(16).any { it == first.asList().subList(0, 16) })
    }

    @Test fun recordsTheAccelerometer() {
        waitFor("sensors") { bridge.state.value.own != null }
        assumeTrue(bridge.state.value.own!!.sensors.any { it.id == accelerometer })
        ActivityScenario.launch(MainActivity::class.java).use {
            bridge.enableSensor(accelerometer, 50.0)
            waitFor("sensor on") { bridge.enabledRate(accelerometer) != null }
            val s = record(RecordMode.SENSOR_ONLY) { stored() >= 100u }
            val v: VerifyResult = ask { verifyRecording(s.name) }
            assertTrue(v.problems.toString(), v.intact)
            assertEquals(0uL, s.streams.single().dropped)
            report("accelerometer: ${s.streams.single().records} records, live rate ${bridge.live.series(LiveValues.OWN, accelerometer).snapshot().rateHz} Hz")
        }
    }

    @Test fun recordsTheCameraAndExportsAnMp4() {
        instrumentation.uiAutomation.grantRuntimePermission(app.packageName, permission.CAMERA)
        val camera = bridge.cameras.firstOrNull()
        assumeNotNull(camera)
        ActivityScenario.launch(MainActivity::class.java).use {
            bridge.prefs.videoHeight = 480
            bridge.startCamera(camera!!, 0, null)
            waitFor("camera") { bridge.state.value.camera != null }
            val s = record(RecordMode.CAMERA_ONLY) { stored() >= 30u }
            val v: VerifyResult = ask { verifyRecording(s.name) }
            assertTrue(v.problems.toString(), v.intact)
            val video = s.streams.single().videoFiles.map(::File)
            assertTrue("Android must read our own file", samplesIn(video.first()) > 0)
            val out = File(app.cacheDir, "test.mp4")
            val frames = exportStandardMp4(video.first(), out)
            assertEquals(frames, samplesIn(out))
            report("camera ${camera.label} ${camera.sizes}: ${s.streams.single().records} frames, exported $frames, ${out.length()} bytes")
        }
    }

    @Test fun talksToADaemonBothWays() {
        val a = InstrumentationRegistry.getArguments()
        val host = a.getString("host")
        assumeNotNull(host)
        val port = a.getString("port")!!.toInt()
        ActivityScenario.launch(MainActivity::class.java).use {
            val id = ask { pairWifi(Endpoint(host!!, port.toUShort()), a.getString("code")!!) }
            bridge.prefs.setReach(id, Reach(host, port))
            bridge.connect(id)
            waitFor("connected") { bridge.state.value.peer(id)?.state == LinkState.CONNECTED && bridge.state.value.details[id]?.sensors?.isNotEmpty() == true }
            val remote = bridge.state.value.details[id]!!.sensors.first { it.maxRateHz != null }
            bridge.act { subscribeSensor(id, remote.id, 20.0); sendSensor(id, accelerometer, 50.0, true) }
            waitFor("both ways") { bridge.state.value.peer(id)!!.let { it.incoming.isNotEmpty() && it.outgoing.isNotEmpty() } }
            val s = record(RecordMode.BIDIRECTIONAL) { bridge.state.value.recording!!.streams.let { it.size == 2 && it.all { x -> x.records >= 50u } } }
            assertTrue(ask { verifyRecording(s.name) }.intact)
            val p = bridge.state.value.peer(id)!!
            report("daemon: ${s.streams.map { "${it.title} ${it.records}" }}, udp ${p.udp}, rtt ${p.rttNs} ns, missing ${p.incoming.map { it.missing }}")
        }
    }

    private fun samplesIn(f: File): Int = MediaExtractor().run {
        setDataSource(f.path)
        assertEquals(MediaFormat.MIMETYPE_VIDEO_AVC, getTrackFormat(0).getString(MediaFormat.KEY_MIME))
        selectTrack(0)
        var n = 0
        while (sampleTime >= 0) { n++; advance() }
        release()
        n
    }

    private fun report(s: String) = android.util.Log.i("OnDeviceTest", s).let { }
}
