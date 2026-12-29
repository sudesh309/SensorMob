package org.sensbridge.app

import android.graphics.Bitmap
import android.hardware.Sensor
import android.hardware.SensorManager
import android.os.SystemClock
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.SensorEventBuilder
import org.robolectric.shadows.ShadowSensor
import org.robolectric.util.ReflectionHelpers
import org.sensbridge.app.device.sensorId
import org.sensbridge.core.LinkState
import org.sensbridge.core.RecordMode
import org.sensbridge.core.RecordState
import java.io.File
import java.net.ServerSocket
import java.nio.file.Files
import java.util.concurrent.TimeUnit

/**
 * The whole app on a simulated Android (Robolectric) with the real Rust core,
 * talking to a real daemon process. Sensors and Keystore are fakes.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = TestApp::class, qualifiers = "w411dp-h891dp-xxhdpi")
class AppTest {
    @get:Rule val ui = createEmptyComposeRule()
    private val shots = System.getProperty("shots")?.let(::File)
    private val bridge get() = ApplicationProvider.getApplicationContext<TestApp>().bridge
    private var daemon: Process? = null
    private val dir = Files.createTempDirectory("sb").toFile()

    @After fun stop() {
        daemon?.destroy()
        daemon?.waitFor(20, TimeUnit.SECONDS)
        bridge.shutdownForTest()
        dir.deleteRecursively()
    }

    private fun waitFor(what: String, check: () -> Boolean) {
        val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(30)
        while (!check()) {
            if (System.nanoTime() > end) fail("timed out: $what; ${bridge.state.value.peers} ${bridge.log.value}")
            shadowOf(android.os.Looper.getMainLooper()).idle()
            Thread.sleep(20)
        }
        ui.waitForIdle()
    }

    private fun shot(name: String) {
        val f = shots ?: return
        f.mkdirs()
        val b = ui.onRoot().captureToImage().asAndroidBitmap()
        File(f, "$name.png").outputStream().use { b.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    private fun tap(text: String) {
        val button = hasText(text) and hasClickAction()
        // Not on the screen yet: it is further down, or a tab outside the list.
        if (ui.onAllNodes(button).fetchSemanticsNodes().isEmpty()) ui.onAllNodes(hasScrollAction()).onFirst().performScrollToNode(button)
        ui.onAllNodes(button).onFirst().performClick()
        ui.waitForIdle()
    }

    private fun startDaemon(port: Int): String {
        val conf = File(dir, "d.toml").apply {
            writeText(
                """
                name = "Test board"
                listen = "127.0.0.1:$port"
                discovery = false
                state_dir = "$dir/state"
                runtime_dir = "$dir/run"
                recordings_dir = "$dir/rec"
                [sources]
                hwmon = false
                iio = false
                simulated = true
                """.trimIndent(),
            )
        }
        val bin = System.getProperty("daemon")!!
        daemon = ProcessBuilder(bin, "--config", conf.path, "run").redirectErrorStream(true).redirectOutput(File(dir, "log")).start()
        waitFor("daemon") { File(dir, "run/admin.sock").exists() }
        val out = ProcessBuilder(bin, "--config", conf.path, "pair").start().inputStream.bufferedReader().readText()
        return Regex("Pairing code: (\\S+)").find(out)!!.groupValues[1]
    }

    @Test fun everyScreenOpens() {
        ActivityScenario.launch(MainActivity::class.java).use {
            waitFor("state") { bridge.state.value.own != null }
            assertNull(bridge.startError.value)
            shot("home")
            tap("Sensors"); ui.onNodeWithText("Test accelerometer").assertIsDisplayed(); shot("sensors")
            tap("Details and rate"); ui.onNodeWithText("Description").assertExists(); shot("sensor")
            tap("Back"); tap("Back")
            tap("Camera"); ui.onNodeWithText("This phone has no camera", substring = true).assertExists()
            tap("Devices"); tap("Find and pair a device"); ui.onNodeWithText("By address").assertExists(); shot("find")
            tap("Record"); ui.onNodeWithText("Start recording").assertIsDisplayed(); shot("record")
            tap("Earlier recordings"); waitFor("list") { ui.onAllNodesWithText("There are no recordings.").fetchSemanticsNodes().isNotEmpty() }
            tap("Settings"); tap("Security and pairing"); ui.onNodeWithText("How connections are protected").assertIsDisplayed(); shot("security")
            tap("Back"); tap("Diagnostics"); ui.onNodeWithText("Events").assertExists(); shot("diagnostics")
        }
    }

    @Test fun recordsAPhoneSensorAndShowsIt() {
        ActivityScenario.launch(MainActivity::class.java).use {
            val id = sensorId(Sensor.TYPE_ACCELEROMETER, 0)
            waitFor("state") { bridge.state.value.own != null }
            assertEquals(RecordState.OFF, bridge.state.value.recording?.state ?: RecordState.OFF)
            bridge.enableSensor(id, 50.0)
            waitFor("sensor on") { bridge.enabledRate(id) == 50.0 }
            feed(20)
            assertTrue("nothing may be stored while off", bridge.recordingsDir.listFiles().isNullOrEmpty())
            tap("Record"); tap("Start recording")
            waitFor("recording") { bridge.state.value.recording?.state == RecordState.RECORDING }
            feed(100)
            waitFor("stored") { bridge.state.value.recording!!.streams.sumOf { it.records } == 100uL }
            shot("recording")
            tap("Stop")
            waitFor("finished") { bridge.state.value.recording?.state == RecordState.OFF }
            feed(20)
            tap("Earlier recordings")
            waitFor("listed") { ui.onAllNodesWithText("Open").fetchSemanticsNodes().isNotEmpty() }
            tap("Open")
            waitFor("opened") { ui.onAllNodesWithText("Check for damage").fetchSemanticsNodes().isNotEmpty() }
            tap("Check for damage")
            waitFor("verified") { ui.onAllNodesWithText("Intact:", substring = true).fetchSemanticsNodes().isNotEmpty() }
            ui.onNodeWithText("100").assertExists()
            shot("session")
        }
    }

    @Test fun pairsWithABoardAndStreamsBothWays() {
        val port = ServerSocket(0).use { it.localPort }
        val code = startDaemon(port)
        ActivityScenario.launch(MainActivity::class.java).use {
            waitFor("state") { bridge.state.value.own != null }
            tap("Devices"); tap("Find and pair a device")
            ui.onNodeWithText("Name or IP address").performTextInput("127.0.0.1")
            ui.onNode(hasText("${Reach.DEFAULT_PORT}")).performTextReplacement("$port")
            tap("Pair")
            ui.onNodeWithText("Code").performTextInput(code)
            shot("pair")
            tap("Pair")
            waitFor("connected") { bridge.state.value.peers.any { it.state == LinkState.CONNECTED } && bridge.state.value.details.values.any { it.sensors.isNotEmpty() } }
            val board = bridge.state.value.paired.single().id
            val remote = bridge.state.value.details[board]!!.sensors.first { it.maxRateHz != null }
            val own = sensorId(Sensor.TYPE_ACCELEROMETER, 0)
            bridge.act { subscribeSensor(board, remote.id, 20.0); sendSensor(board, own, 50.0, true) }
            waitFor("both ways") { bridge.state.value.peer(board)!!.let { it.incoming.isNotEmpty() && it.outgoing.isNotEmpty() } }
            bridge.act { startRecording(RecordMode.BIDIRECTIONAL, listOf(), listOf()) }
            waitFor("samples") { feed(1); bridge.live.series(board, remote.id).snapshot().values.size > 20 }
            tap("Live"); shot("live")
            tap("Devices"); shot("devices"); tap("Details"); shot("device")
            bridge.act { stopRecording() }
            waitFor("finished") { bridge.state.value.recording?.state == RecordState.OFF }
            var devices = 0
            bridge.act { devices = recordings().single().streams.map { it.key.device }.distinct().size }
            waitFor("both devices recorded") { devices == 2 }
            bridge.disconnect(board)
            waitFor("disconnected") { bridge.state.value.peer(board)?.state == LinkState.DISCONNECTED }
        }
    }

    private var t = SystemClock.elapsedRealtimeNanos()
    private fun feed(n: Int) = repeat(n) {
        val m = ApplicationProvider.getApplicationContext<TestApp>().getSystemService(SensorManager::class.java)
        t += 20_000_000
        val e = SensorEventBuilder.newBuilder().setSensor(m.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)!!)
            .setValues(floatArrayOf(0f, kotlin.math.sin(it / 8f), 9.81f)).setTimestamp(t).setAccuracy(3).build()
        shadowOf(m).sendSensorEventToListeners(e)
    }
}

/** Prepares the fakes before the app starts. */
class TestApp : App() {
    override fun onCreate() {
        FakeKeystore.install()
        val m = getSystemService(SensorManager::class.java)
        val s = ShadowSensor.newInstance(Sensor.TYPE_ACCELEROMETER)
        mapOf("mName" to "Test accelerometer", "mVendor" to "Robolectric", "mMaxRange" to 39f, "mResolution" to 0.01f, "mMinDelay" to 5000, "mMaxDelay" to 200_000)
            .forEach { (field, value) -> ReflectionHelpers.setField(s, field, value) }
        shadowOf(m).addSensor(s)
        super.onCreate()
    }
}
