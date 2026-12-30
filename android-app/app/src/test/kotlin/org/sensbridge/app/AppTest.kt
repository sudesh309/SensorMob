package org.sensbridge.app

import android.graphics.Bitmap
import android.Manifest.permission
import android.content.pm.PackageManager
import android.hardware.Sensor
import android.hardware.SensorManager
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.unit.dp
import android.provider.Settings
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.isDisplayed
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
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
import org.robolectric.shadows.AudioDeviceInfoBuilder
import org.robolectric.shadows.SensorEventBuilder
import org.robolectric.shadows.ShadowAudioRecord
import org.robolectric.shadows.ShadowSensor
import org.robolectric.util.ReflectionHelpers
import org.sensbridge.app.device.Microphones
import org.sensbridge.app.device.sensorId
import org.sensbridge.core.LinkState
import org.sensbridge.core.RecordMode
import org.sensbridge.core.RecordState
import org.sensbridge.core.SensorState
import java.io.File
import java.net.ServerSocket
import java.nio.file.Files
import java.util.concurrent.TimeUnit

/**
 * The whole app on a simulated Android (Robolectric) with the real Rust core,
 * talking to a real daemon process. Sensors, microphones and Keystore are fakes.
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
            bridge.startError.value?.let { fail("the core did not start: $it") }
            if (System.nanoTime() > end) fail("timed out: $what; ${bridge.state.value.peers} ${bridge.log.value}")
            shadowOf(android.os.Looper.getMainLooper()).idle()
            Thread.sleep(20)
        }
        ui.waitForIdle()
    }

    private fun shot(name: String) {
        val dialog = ui.onAllNodes(isDialog()).fetchSemanticsNodes().isNotEmpty()
        val root = if (dialog) ui.onAllNodes(isRoot() and hasAnyDescendant(isDialog())).onLast() else ui.onAllNodes(isRoot()).onLast()
        checkAccessibility()
        if (dialog) return // Robolectric cannot take pictures of dialogs
        val f = shots ?: return
        f.mkdirs()
        val b = root.captureToImage().asAndroidBitmap()
        File(f, "$name.png").outputStream().use { b.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    /**
     * Everything to touch needs a name for a screen reader and 48 dp for a finger. Compose widens
     * what is smaller, so the fault to look for is that two of them overlap. Google's own checks
     * do nothing under Robolectric; OnDeviceTest runs them. LogicTest checks the colours.
     */
    private fun checkAccessibility() {
        // What is scrolled out of view, in whole or in part, has no true size now.
        val all = ui.onAllNodes(hasClickAction() or isToggleable() or isSelectable()).fetchSemanticsNodes().filter { n ->
            n.boundsInWindow.width >= n.size.width - 1 && n.boundsInWindow.height >= n.size.height - 1
        }.map { n ->
            val c = n.config
            val name = (c.getOrNull(SemanticsProperties.ContentDescription).orEmpty() + c.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text }).joinToString(" ")
            assertTrue("no name: $n", name.isNotBlank())
            Triple(name, n.root, n.touchBoundsInRoot.deflate(1f))
        }
        for ((i, a) in all.withIndex()) for (b in all.drop(i + 1)) {
            assertFalse("\"${a.first}\" and \"${b.first}\" are too close to touch: ${a.third}, ${b.third}", a.second == b.second && a.third.overlaps(b.third))
        }
    }

    private fun tap(text: String) {
        val button = hasText(text) and hasClickAction()
        fun visible() = ui.onAllNodes(button).run { fetchSemanticsNodes().indices.firstOrNull { get(it).isDisplayed() } }
        if (visible() == null) ui.onAllNodes(hasScrollAction()).onLast().performScrollToNode(button)
        ui.onAllNodes(button)[visible() ?: fail("not visible: $text").let { 0 }].performClick()
        ui.waitForIdle()
    }

    private fun openRecording() {
        waitFor("listed") { ui.onAllNodesWithText("Complete").fetchSemanticsNodes().isNotEmpty() }; shot("history")
        tap(bridge.lastRecording.value!!.session)
        waitFor("opened") { ui.onAllNodesWithText("Save everything as ZIP").fetchSemanticsNodes().isNotEmpty() }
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
            tour("light")
            // The setting of the app counts, whatever the phone says.
            bridge.prefs.setAppearance(Appearance.DARK); ui.waitForIdle()
            tour("dark")
        }
    }

    /** The largest text that Android offers; nothing may be cut off or out of reach. */
    @Test @Config(fontScale = 2f) fun everyScreenOpensWithLargeText() = ActivityScenario.launch(MainActivity::class.java).use {
        waitFor("state") { bridge.state.value.own != null }
        tour("large")
    }

    @Test @Config(sdk = [28]) fun everyScreenOpensOnTheOldestAndroid() = ActivityScenario.launch(MainActivity::class.java).use {
        waitFor("state") { bridge.state.value.own != null }
        tour("oldest")
    }

    @Test @Config(qualifiers = "w891dp-h411dp-land-xxhdpi") fun everyScreenOpensSideways() = ActivityScenario.launch(MainActivity::class.java).use {
        waitFor("state") { bridge.state.value.own != null }
        tour("wide")
    }

    private fun tour(look: String) {
        root("Home"); shot("$look-home")
        tap("Sensors and microphones"); reach("Built-in microphone, back"); shot("$look-sensors")
        tap("Built-in microphone, back"); reach("Physical microphones"); shot("$look-microphone"); back()
        tap("Test accelerometer"); shot("$look-sensor"); reach("Technical details"); back(); back()
        tap("Camera"); reach("No camera"); shot("$look-camera")
        root("Devices"); shot("$look-devices"); tap("Add a device"); shot("$look-find"); reach("By address")
        tap("Live"); shot("$look-live")
        root("Record"); shot("$look-record")
        tap("Start recording"); question("Nothing is running"); shot("$look-dialog"); tap("Cancel")
        assertEquals(RecordState.OFF, bridge.state.value.recording!!.state)
        tap("Earlier recordings"); waitFor("list") { ui.onAllNodesWithText("No recordings yet").fetchSemanticsNodes().isNotEmpty() }; shot("$look-history")
        tap("Settings"); shot("$look-settings"); tap("Security and pairing"); reach("How connections are protected"); shot("$look-security")
        back(); tap("Diagnostics"); reach("Events"); shot("$look-diagnostics")
        // A second tap on a tab leads to its first page.
        tap("Settings"); reach("Appearance")
    }

    /** Tabs keep their place; the second tap leads to the first page. */
    private fun root(tab: String) { tap(tab); if (ui.onAllNodesWithContentDescription("Back").fetchSemanticsNodes().isNotEmpty()) tap(tab) }
    /** A dialog is a window of its own and may be laid out a moment later. */
    private fun question(title: String) = waitFor(title) { ui.onAllNodesWithText(title).run { fetchSemanticsNodes().isNotEmpty() && onFirst().isDisplayed() } }
    private fun back() { ui.onNodeWithContentDescription("Back").performClick(); ui.waitForIdle() }
    private fun reach(text: String) { ui.onAllNodes(hasScrollAction()).onLast().performScrollToNode(hasText(text)); ui.waitForIdle() }

    /** Otherwise "no complaints" could mean that nothing is checked. */
    @Test fun theAccessibilityChecksFindFaults() = ActivityScenario.launch(ComponentActivity::class.java).use { scenario ->
        for ((fault, content) in mapOf<String, @Composable () -> Unit>(
            "no name" to { Box(Modifier.size(48.dp).clickable {}) }, "too close" to { Row { Box(Modifier.size(20.dp).clickable {}) { Text("a") }; Box(Modifier.size(20.dp).clickable {}) { Text("b") } } },
        )) {
            scenario.onActivity { it.setContent(content = content) }
            ui.waitForIdle()
            val e = assertThrows(AssertionError::class.java) { checkAccessibility() }
            assertTrue(e.message, fault in e.message!!)
        }
    }

    @Test fun aRunningRecordingStaysInSight() = ActivityScenario.launch(MainActivity::class.java).use {
        waitFor("state") { bridge.state.value.own != null }
        bridge.enableSensor(sensorId(Sensor.TYPE_ACCELEROMETER, 0), 50.0)
        waitFor("sensor shown as active") { bridge.state.value.own!!.sensors.any { it.state == SensorState.ACTIVE } }
        tap("Start recording") // right on the home page
        waitFor("recording") { bridge.state.value.recording?.state == RecordState.RECORDING }
        tap("Settings"); ui.onNodeWithText("Recording  0:", substring = true).assertIsDisplayed(); shot("recording-bar")
        tap("Stop recording")
        waitFor("result") { bridge.lastRecording.value != null }
        waitFor("bar gone") { ui.onAllNodesWithText("Recording  0:", substring = true).fetchSemanticsNodes().isEmpty() }
        ui.mainClock.advanceTimeBy(10_000) // the message goes
        tap("Home"); tap("Stop everything"); question("Stop everything?")
        ui.onAllNodesWithText("Stop everything").onLast().performClick()
        waitFor("sensor off") { bridge.state.value.own!!.sensors.none { it.state == SensorState.ACTIVE } }
    }

    @Test fun recordsAPhoneSensorAndShowsIt() {
        ActivityScenario.launch(MainActivity::class.java).use {
            val id = sensorId(Sensor.TYPE_ACCELEROMETER, 0)
            waitFor("state") { bridge.state.value.own != null }
            assertEquals(RecordState.OFF, bridge.state.value.recording?.state ?: RecordState.OFF)
            bridge.enableSensor(id, 50.0)
            waitFor("sensor on") { bridge.enabledRate(id) == 50.0 }
            feed(20)
            tap("Record")
            assertTrue("nothing may be stored while off", bridge.recordingsDir.listFiles().isNullOrEmpty())
            waitFor("sensor shown as active") { bridge.state.value.own!!.sensors.any { it.state == SensorState.ACTIVE } }
            tap("Start recording")
            waitFor("recording") { bridge.state.value.recording?.state == RecordState.RECORDING }
            feed(100)
            waitFor("stored") { bridge.state.value.recording!!.streams.sumOf { it.records } == 100uL }
            shot("recording")
            tap("Stop recording")
            waitFor("result") { bridge.lastRecording.value != null }
            assertEquals(true, bridge.lastRecording.value!!.intact)
            assertEquals("recording must not switch off the sensor", 50.0, bridge.enabledRate(id)!!, 0.0)
            feed(20)
            shot("recorded")
            tap("Earlier recordings")
            openRecording(); shot("session")
            reach("100"); shot("session-chart")
            tap("Check for damage")
            ui.onAllNodes(hasScrollAction()).onLast().performScrollToIndex(0)
            waitFor("verified") { ui.onAllNodesWithText("Intact:", substring = true).fetchSemanticsNodes().isNotEmpty() }
        }
    }

    @Test fun pairsWithABoardAndStreamsBothWays() {
        val port = ServerSocket(0).use { it.localPort }
        val code = startDaemon(port)
        ActivityScenario.launch(MainActivity::class.java).use {
            waitFor("state") { bridge.state.value.own != null }
            tap("Devices"); tap("Add a device")
            reach("Name or IP address")
            ui.onNodeWithText("Name or IP address").performTextInput("127.0.0.1")
            ui.onNode(hasText("${Reach.DEFAULT_PORT}")).performTextReplacement("$port")
            tap("Pair")
            reach("Code"); ui.onNodeWithText("Code").performTextInput(code.lowercase())
            ui.onNodeWithText(code).assertExists() // in groups of four, as on the board
            shot("pair")
            it.recreate() // the phone is turned; the chosen device stays, the typed code does not
            ui.waitForIdle()
            reach("Pair with 127.0.0.1"); reach("Code"); ui.onNodeWithText("0 of 16 characters").assertExists()
            ui.onNodeWithText("Code").performTextInput(code)
            tap("Pair")
            waitFor("connected") { bridge.state.value.peers.any { it.state == LinkState.CONNECTED } && bridge.state.value.details.values.any { it.sensors.isNotEmpty() } }
            val board = bridge.state.value.paired.single().id
            val remote = bridge.state.value.details[board]!!.sensors.first { it.maxRateHz != null }
            val own = sensorId(Sensor.TYPE_ACCELEROMETER, 0)
            bridge.act { subscribeSensor(board, remote.id, 20.0); sendSensor(board, own, 50.0, true) }
            waitFor("both ways") { bridge.state.value.peer(board)!!.let { it.incoming.isNotEmpty() && it.outgoing.isNotEmpty() } }
            bridge.startRecording(RecordMode.BIDIRECTIONAL, listOf(), listOf())
            waitFor("samples") { feed(1); bridge.live.series(board, remote.id).snapshot().values.size > 20 }
            waitFor("statistics") { bridge.state.value.peer(board)!!.latencyNs != null }
            ui.mainClock.advanceTimeBy(10_000) // the message goes
            tap("Home"); ui.onNodeWithText("Connected").assertExists(); ui.onNodeWithText("Wi-Fi · 1 sent · 1 received").assertExists(); shot("dashboard")
            tap("Live"); shot("live")
            tap("Devices"); shot("devices"); tap("Test board"); shot("device"); reach("Sent from this phone"); shot("device-sent")
            assertEquals(Reach.Use.AUTOMATIC, bridge.prefs.reach(board).use)
            tap("Wi-Fi only")
            assertEquals(Reach.Use.WIFI, bridge.prefs.reach(board).use)
            waitFor("still connected") { bridge.state.value.connected(board) }
            bridge.stopRecording()
            waitFor("finished") { bridge.lastRecording.value != null }
            var devices = 0
            bridge.act { devices = recordings().single().streams.map { it.key.device }.distinct().size }
            waitFor("both devices recorded") { devices == 2 }
            bridge.disconnect(board)
            waitFor("disconnected") { bridge.state.value.peer(board)?.state == LinkState.DISCONNECTED }
        }
    }

    @Test fun onlyTheChosenDeviceIsRecorded() {
        ActivityScenario.launch(MainActivity::class.java).use {
            waitFor("state") { bridge.state.value.own != null }
            val id = sensorId(Sensor.TYPE_ACCELEROMETER, 0)
            bridge.enableSensor(id, 50.0)
            waitFor("sensor on") { bridge.enabledRate(id) != null }
            for ((device, expected) in listOf("00".repeat(16) to 0L, bridge.state.value.own!!.id to 10L)) {
                bridge.startRecording(RecordMode.FULL, listOf(device), listOf())
                waitFor("recording") { bridge.state.value.recording?.state == RecordState.RECORDING }
                feed(10)
                bridge.stopRecording()
                waitFor("result") { bridge.lastRecording.value != null }
                var records = -1L
                val name = bridge.lastRecording.value!!.session
                bridge.act { records = recordings().single { it.name == name }.streams.sumOf { it.records }.toLong() }
                waitFor("list") { records >= 0 }
                assertEquals(expected, records)
            }
        }
    }

    private fun microphones() = bridge.state.value.own!!.sensors.filter { Microphones.isMicrophone(it.id) }
    private fun allowMicrophone() = shadowOf(ApplicationProvider.getApplicationContext<TestApp>()).grantPermissions(permission.RECORD_AUDIO)

    @Test fun microphonesAreFoundAlsoWhenPluggedInLater() {
        waitFor("state") { bridge.state.value.own != null }
        assertEquals("nothing that is not a microphone", listOf("Built-in microphone, back", "Built-in microphone, bottom"), microphones().map { it.name })
        assertTrue(microphones().all { it.state == SensorState.AVAILABLE })
        val back = microphones().first().id
        bridge.enableSensor(back, 16_000.0)
        waitFor("refusal") { bridge.log.value.any { "microphone permission is missing" in it } }
        assertNull(bridge.enabledRate(back))

        val audio = ApplicationProvider.getApplicationContext<TestApp>().getSystemService(AudioManager::class.java)
        val usb = microphone("DEVICE_IN_USB_DEVICE", 7, "card=1;device=0", "Studio")
        shadowOf(audio).addInputDevice(usb, true)
        waitFor("plugged in") { microphones().size == 3 }
        val id = microphones().single { it.name == "USB microphone, Studio" }.id
        allowMicrophone()
        bridge.enableSensor(id, 48_000.0)
        waitFor("sound") { bridge.live.series(LiveValues.OWN, id).snapshot().values.size > 3 }
        // In another socket Android gives it another number; here it stays the same microphone.
        val again = microphone("DEVICE_IN_USB_DEVICE", 8, "card=2;device=0", "Studio")
        shadowOf(audio).setInputDevices(audio.getDevices(AudioManager.GET_DEVICES_INPUTS).filter { it.id != 7 })
        shadowOf(audio).addInputDevice(again, true)
        waitFor("the old recording ended") { !bridge.microphones.running && microphones().any { it.id == id && it.state == SensorState.AVAILABLE } }
        bridge.enableSensor(id, 48_000.0)
        waitFor("runs again") { bridge.microphones.running && bridge.enabledRate(id) == 48_000.0 }
        shadowOf(audio).removeInputDevice(again, true)
        waitFor("unplugged") { microphones().size == 2 && !bridge.microphones.running }
        assertNull(bridge.enabledRate(id))
    }

    @Test fun allMicrophonesAreSentAndRecorded() {
        allowMicrophone()
        val port = ServerSocket(0).use { it.localPort }
        val code = startDaemon(port)
        ActivityScenario.launch(MainActivity::class.java).use {
            waitFor("state") { bridge.state.value.own != null }
            bridge.pair(PairTarget.Wifi("127.0.0.1", port, "Test board"), code)
            waitFor("connected") { bridge.state.value.peers.any { it.state == LinkState.CONNECTED } }
            val board = bridge.state.value.paired.single().id
            val ids = microphones().map { it.id }
            bridge.startRecording(RecordMode.FULL, listOf(), listOf())
            waitFor("recording") { bridge.state.value.recording?.state == RecordState.RECORDING }
            ids.forEach { id -> bridge.act { sendSensor(board, id, 16_000.0, true) } }
            val short = bridge.state.value.own!!.id.take(8)
            waitFor("sound of all on the board") { ids.all { File(dir, "run/sound-$short-$it.sock").exists() } }
            waitFor("a second of sound") { bridge.state.value.recording!!.streams.let { s -> s.size == ids.size && s.all { it.records >= 50uL } } }
            assertTrue(microphones().all { it.state == SensorState.ACTIVE && it.currentRateHz == 16_000.0 })
            ui.mainClock.advanceTimeBy(10_000)
            tap("Live"); shot("live-sound")
            tap("Devices"); tap("Test board"); reach("Built-in microphone, back"); shot("device-sound")
            // Runs because it is sent: the switch says so, and off is off.
            tap("Home"); tap("Sensors and microphones"); reach("On · 16 kHz · sent to Test board"); shot("sensors-sound")
            val switch = ui.onNodeWithContentDescription("Built-in microphone, back")
            switch.assertIsOn().performClick()
            waitFor("not sent any more") { bridge.state.value.peer(board)!!.outgoing.size == 1 && microphones().count { it.state == SensorState.ACTIVE } == 1 }
            switch.assertIsOff()
            bridge.disconnect(board)
            waitFor("off with the connection") { !bridge.microphones.running }
            bridge.stopRecording()
            waitFor("result") { bridge.lastRecording.value != null }
            assertEquals(true, bridge.lastRecording.value!!.intact)

            var wav: List<File>? = null
            bridge.act { wav = exportWav(recordings().single().name, null, File(dir, "wav").path).map { File(it.path) } }
            waitFor("export") { wav != null }
            assertEquals(ids.size, wav!!.size)
            for (f in wav!!) {
                val pcm = f.readBytes().drop(44).chunked(2) { (lo, hi) -> (lo.toInt() and 0xff) or (hi.toInt() shl 8) }
                assertTrue(pcm.size >= 32_000)
                val wrong = pcm.indices.firstOrNull { pcm[it] != FakeSound.value(it) }
                assertNull("every value in order; ${wrong?.let { "$it of ${pcm.size}: ${pcm.subList(it, minOf(it + 4, pcm.size))} instead of ${FakeSound.value(it)}" }}", wrong)
            }
            tap("Record"); tap("Earlier recordings")
            openRecording(); reach("Share sound as WAV"); reach("Play sound"); shot("session-sound")
        }
    }

    /** After a second refusal Android answers without asking. A tap must not just do nothing. */
    @Test fun aRefusedMicrophoneLeadsToTheSettings() = ActivityScenario.launch(MainActivity::class.java).use { scenario ->
        waitFor("state") { bridge.state.value.own != null }
        tap("Sensors and microphones")
        ui.onNodeWithContentDescription("Built-in microphone, back").performClick()
        scenario.onActivity { a ->
            val asked = shadowOf(a).lastRequestedPermission
            assertTrue(permission.RECORD_AUDIO in asked.requestedPermissions)
            @Suppress("DEPRECATION") a.onRequestPermissionsResult(asked.requestCode, asked.requestedPermissions, IntArray(asked.requestedPermissions.size) { PackageManager.PERMISSION_DENIED })
        }
        question("Allow the microphone"); shot("refused")
        tap("Open settings")
        assertEquals(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, shadowOf(ApplicationProvider.getApplicationContext<TestApp>()).nextStartedActivity.action)
        assertFalse(bridge.microphones.running)
    }

    /** Android ends the whole app if a service is stopped before it went to the foreground. */
    @Test fun theServiceIsNeverStoppedBeforeItRuns() {
        val app = ApplicationProvider.getApplicationContext<TestApp>()
        waitFor("start") { bridge.state.value.own != null }
        val shadow = shadowOf(app)
        BridgeService.update(app, setOf(BridgeService.Need.CONNECTION))
        BridgeService.update(app, setOf())
        val start = shadow.nextStartedService
        assertNotNull(start)
        assertNull("stopped too early", shadow.nextStoppedService)
        val service = org.robolectric.Robolectric.buildService(BridgeService::class.java, start).create().startCommand(0, 1)
        assertNotNull(shadowOf(service.get()).lastForegroundNotification)
        assertTrue(shadowOf(service.get()).isStoppedBySelf)
        service.destroy()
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

/** SIMULATED microphone: interleaved values that show their position. */
class FakeSound(private val r: AudioRecord) : ShadowAudioRecord.AudioRecordSource {
    private var n = 0
    override fun readInByteArray(data: ByteArray, offset: Int, size: Int, blocking: Boolean): Int {
        Thread.sleep(size * 1000L / (r.sampleRate * r.channelCount * 2))
        for (i in 0 until size / 2) {
            val v = value(n++)
            data[offset + 2 * i] = v.toByte()
            data[offset + 2 * i + 1] = (v shr 8).toByte()
        }
        return size
    }
    companion object { fun value(i: Int) = i * 7 % 30_011 - 15_000 }
}

/** [type] is the name in Android's internal `AudioSystem`: the builder knows outputs only. */
fun microphone(type: String, id: Int, address: String, product: String): AudioDeviceInfo = AudioDeviceInfoBuilder.newBuilder().build().also {
    val port = ReflectionHelpers.getField<Any>(it, "mPort")
    ReflectionHelpers.setField(port, "mType", ReflectionHelpers.getStaticField<Int>(Class.forName("android.media.AudioSystem"), type))
    ReflectionHelpers.setField(port, "mAddress", address)
    ReflectionHelpers.setField(port, "mName", product)
    ReflectionHelpers.setField(port, "mSamplingRates", intArrayOf(16_000, 48_000))
    ReflectionHelpers.setField(port, "mChannelMasks", intArrayOf(AudioFormat.CHANNEL_IN_MONO, AudioFormat.CHANNEL_IN_STEREO))
    ReflectionHelpers.setField(port, "mChannelIndexMasks", intArrayOf())
    val handle = ReflectionHelpers.callConstructor(Class.forName("android.media.AudioHandle"), ReflectionHelpers.ClassParameter.from(Int::class.java, id))
    ReflectionHelpers.setField(port, "mHandle", handle)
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
        shadowOf(getSystemService(AudioManager::class.java)).setInputDevices(
            listOf(
                microphone("DEVICE_IN_BUILTIN_MIC", 1, "bottom", ""), microphone("DEVICE_IN_BUILTIN_MIC", 2, "back", ""),
                microphone("DEVICE_IN_FM_TUNER", 3, "", ""), microphone("DEVICE_IN_TELEPHONY_RX", 4, "", ""),
            ),
        )
        // Asked again for every read.
        val sounds = java.util.concurrent.ConcurrentHashMap<AudioRecord, FakeSound>()
        ShadowAudioRecord.setSourceProvider { sounds.getOrPut(it) { FakeSound(it) } }
        super.onCreate()
    }
}
