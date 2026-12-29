package org.sensbridge.app

import android.app.Application
import android.hardware.Sensor
import android.util.Range
import android.util.Size
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.sensbridge.app.device.clockOffset
import org.sensbridge.app.device.fpsRange
import org.sensbridge.app.device.layoutOf
import org.sensbridge.app.device.pickSize
import org.sensbridge.app.device.sensorId
import org.sensbridge.app.device.uprightRotation
import org.sensbridge.core.SampleBlock
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.nio.file.Files
import java.util.zip.ZipInputStream

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class)
class LogicTest {
    @Test fun rotationFollowsAndroidsRule() {
        assertEquals(90, uprightRotation(90, 0, front = false))
        assertEquals(0, uprightRotation(90, 90, front = false))
        assertEquals(180, uprightRotation(90, 270, front = false))
        assertEquals(270, uprightRotation(270, 0, front = true))
        assertEquals(0, uprightRotation(270, 90, front = true))
    }

    @Test fun frameClockIsRecognized() {
        val real = 900_000_000_000L
        val mono = 300_000_000_000L // the phone slept for ten minutes
        assertEquals(0, clockOffset(real - 40_000_000, real, mono))
        assertEquals(real - mono, clockOffset(mono - 40_000_000, real, mono))
    }

    @Test fun picksSteadyFrameRateAndNearestSize() {
        val r = listOf(Range(7, 30), Range(30, 30), Range(15, 15), Range(30, 60))
        assertEquals(Range(30, 30), fpsRange(r, 30))
        assertEquals(Range(7, 30), fpsRange(r, 24))
        assertNull(fpsRange(listOf(Range(5, 10)), 30))
        val s = listOf(Size(640, 480), Size(1280, 720), Size(1920, 1080))
        assertEquals(Size(1280, 720), pickSize(s, 480))
        assertEquals(Size(1920, 1080), pickSize(s, 1080))
        assertEquals(Size(640, 480), pickSize(listOf(Size(640, 480)), 720))
    }

    @Test fun sensorIdsAreDistinctAndLeaveTheCameraBitFree() {
        val ids = (1..40).flatMap { t -> (0..15).map { sensorId(t, it) } }
        assertEquals(ids.size, ids.toSet().size)
        assertTrue(ids.all { it < 0x80000000u })
        assertEquals(5, layoutOf(Sensor.TYPE_ROTATION_VECTOR)!!.channels.size)
        assertNull(layoutOf(Sensor.TYPE_HEART_RATE))
    }

    @Test fun liveSeriesKeepsTheNewest() {
        val s = Series(3)
        (1L..5L).forEach { s.add(it * 1_000_000_000, doubleArrayOf(it.toDouble())) }
        val x = s.snapshot()
        assertArrayEquals(longArrayOf(3, 4, 5).map { it * 1_000_000_000 }.toLongArray(), x.times)
        assertEquals(1.0, x.rateHz!!, 1e-9)
        val live = LiveValues()
        live.add("d", 1u, SampleBlock(0u, listOf(1u, 2u), 2u, listOf(1.0, 2.0, 3.0, 4.0)))
        assertArrayEquals(doubleArrayOf(3.0, 4.0), live.series("d", 1u).snapshot().last!!, 0.0)
    }

    @Test fun zipHoldsEveryFile() {
        val d = Files.createTempDirectory("z").resolve("session_1").toFile()
        d.resolve("a/b").mkdirs()
        d.resolve("a/b/c.txt").writeText("hello")
        val out = ByteArrayOutputStream()
        zipDirectory(d, out)
        ZipInputStream(ByteArrayInputStream(out.toByteArray())).use {
            assertEquals("session_1/a/b/c.txt", it.nextEntry.name)
            assertEquals("hello", it.readBytes().decodeToString())
            assertNull(it.nextEntry)
        }
    }
}
