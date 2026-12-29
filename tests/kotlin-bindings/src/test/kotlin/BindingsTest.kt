import org.sensbridge.core.*
import java.net.InetSocketAddress
import java.net.Socket
import java.nio.file.Files
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.TimeUnit
import kotlin.test.*

/** Runs the generated Kotlin against the real Rust library and a real daemon process. */
class BindingsTest {
    private class App : AppCallbacks {
        val events = CopyOnWriteArrayList<AppEvent>()
        val blocks = CopyOnWriteArrayList<SampleBlock>()
        val demand = CopyOnWriteArrayList<Pair<UInt, Double?>>()
        var failure: Exception? = null
        override fun onEvent(event: AppEvent) { events += event }
        override fun onSamples(device: String, stream: UInt, block: SampleBlock) { blocks += block }
        override fun onVideo(packet: VideoPacket) {}
        override fun setSensorDemand(sensor: UInt, rateHz: Double?): Double {
            failure?.let { throw it }
            demand += sensor to rateHz
            return rateHz ?: 0.0
        }
    }

    private val dir = Files.createTempDirectory("sb").toFile()
    private val app = App()
    private val core = SensBridge(
        Settings("Test phone", "test", "$dir/state", "$dir/rec", 0uL, false), generateIdentity(), app,
    )

    @AfterTest fun end() { core.shutdown(); core.close(); dir.deleteRecursively() }

    private fun sensor() = SensorInfo(
        1u, SensorType.Accelerometer, "test", null, null, "m/s^2", ValueType.F32, listOf("x", "y", "z"),
        null, null, null, null, 1.0, 100.0, listOf(), null, Acquisition.SIMULATED,
        ClockSource.ANDROID_ELAPSED_REALTIME, SensorState.AVAILABLE, null, true,
    )

    private fun waitFor(what: String, check: () -> Boolean) {
        val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(20)
        while (!check()) { if (System.nanoTime() > end) fail("timed out: $what; ${core.peers()}; ${app.events}; ${java.io.File(dir, "d.log").takeIf { it.exists() }?.readText()}"); Thread.sleep(10) }
    }

    @Test fun recordsAndExports() {
        core.putSensor(sensor())
        assertEquals(20.0, core.enableSensor(1u, 20.0))
        assertEquals(1u to 20.0, app.demand.last())
        core.publishF32(1u, 1uL, 3, listOf(1f, 2f, 3f))
        assertTrue(core.recordings().isEmpty())
        val name = core.startRecording(RecordMode.FULL, listOf(), listOf())
        repeat(10) { core.publishF32(1u, 10uL + it.toUInt(), 3, listOf(it.toFloat(), 0f, 0f)) }
        core.stopRecording()
        assertTrue(core.waitRecordingFinished(10_000u))
        val saved = core.recordings().single()
        assertEquals("complete" to 10uL, saved.status to saved.streams.single().records)
        assertTrue(core.verifyRecording(name).intact)
        assertEquals(11, java.io.File(core.exportCsv(name, "$dir/out").single()).readLines().size)
    }

    @Test fun exceptionsCrossTheBorderAsErrors() {
        core.putSensor(sensor())
        app.failure = SensorControlException.Failed("no permission")
        assertContains(assertFailsWith<SensBridgeException> { core.enableSensor(1u, 20.0) }.message!!, "no permission")
        app.failure = IllegalStateException("bug")
        assertFalse("\n" in assertFailsWith<SensBridgeException> { core.enableSensor(1u, 20.0) }.message!!)
        assertFailsWith<SensBridgeException> { core.enableSensor(1u, 20.0) }
        assertFailsWith<SensBridgeException.NotPaired> { core.connect("00".repeat(16), listOf(Endpoint("127.0.0.1", 9u)), listOf()) }
    }

    /** A byte link written in Kotlin, as the app does for RFCOMM. */
    private class KotlinLink(private val s: Socket) : ByteLink {
        override fun read(max: UInt): ByteArray = guard {
            val b = ByteArray(max.toInt())
            val n = s.getInputStream().read(b)
            if (n < 0) ByteArray(0) else b.copyOf(n)
        }
        override fun write(data: ByteArray) = guard { s.getOutputStream().write(data) }
        override fun disconnect() { runCatching { s.close() } }
        override fun peer() = "kotlin"
        private fun <T> guard(f: () -> T): T = try { f() } catch (e: java.io.IOException) { throw LinkException.Failed(e.message ?: "I/O") }
    }
    private class KotlinOpener(private val port: Int) : LinkOpener {
        override fun transport() = Transport.BLUETOOTH_CLASSIC
        override fun openBytes(): ByteLink = KotlinLink(Socket().apply { connect(InetSocketAddress("127.0.0.1", this@KotlinOpener.port), 3000) })
        override fun openPackets(): PacketLinkIo? = null
    }

    @Test fun talksToTheRealDaemonOverWifiAndOverAKotlinLink() {
        val port = java.net.ServerSocket(0).use { it.localPort }
        val conf = java.io.File(dir, "d.toml").apply {
            writeText("""
                listen = "127.0.0.1:$port"
                discovery = false
                state_dir = "$dir/d/state"
                runtime_dir = "$dir/d/run"
                recordings_dir = "$dir/d/rec"
                [sources]
                hwmon = false
                iio = false
                simulated = true
            """.trimIndent())
        }
        val bin = System.getProperty("daemon")
        val daemon = ProcessBuilder(bin, "--config", "$conf", "run").redirectErrorStream(true).redirectOutput(java.io.File(dir, "d.log")).start()
        try {
            waitFor("daemon") { java.io.File("$dir/d/run/admin.sock").exists() }
            val out = ProcessBuilder(bin, "--config", "$conf", "pair", "60").start().inputStream.bufferedReader().readText()
            val code = Regex("Pairing code: (\\S+)").find(out)!!.groupValues[1]
            val wifi = Endpoint("127.0.0.1", port.toUShort())
            assertFailsWith<SensBridgeException.Authentication> { core.pairWifi(wifi, "0000-0000-0000-0000") }
            val id = core.pairWifi(wifi, code)
            for (viaKotlin in listOf(false, true)) {
                core.connect(id, if (viaKotlin) listOf() else listOf(wifi), if (viaKotlin) listOf(KotlinOpener(port)) else listOf())
                waitFor("sensors via kotlin=$viaKotlin") { core.peers().single().state == LinkState.CONNECTED && core.deviceDetails(id)?.sensors?.isNotEmpty() == true }
                assertEquals(if (viaKotlin) Transport.BLUETOOTH_CLASSIC else Transport.WIFI, core.peers().single().transport)
                val s = core.deviceDetails(id)!!.sensors.first()
                assertTrue(s.simulated)
                val before = app.blocks.sumOf { it.timestampsNs.size }
                core.subscribeSensor(id, s.id, 20.0)
                waitFor("samples") { app.blocks.sumOf { it.timestampsNs.size } >= before + 20 }
                core.unsubscribe(id, streamOfSensor(s.id))
                core.disconnect(id)
                waitFor("end") { core.peers().all { it.state == LinkState.DISCONNECTED } }
            }
        } finally {
            daemon.destroy()
            assertTrue(daemon.waitFor(20, TimeUnit.SECONDS))
        }
    }
}
