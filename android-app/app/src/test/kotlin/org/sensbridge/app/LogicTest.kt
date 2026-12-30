package org.sensbridge.app

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.text.AnnotatedString
import org.sensbridge.app.ui.CODE_LENGTH
import org.sensbridge.app.ui.codeGroups
import org.sensbridge.app.ui.darkColors
import org.sensbridge.app.ui.darkScheme
import org.sensbridge.app.ui.decimals
import org.sensbridge.app.ui.fixed
import org.sensbridge.app.ui.lightColors
import org.sensbridge.app.ui.lightScheme
import org.sensbridge.app.ui.mayStart
import org.sensbridge.app.ui.ticks
import org.sensbridge.core.RecordingStatus
import org.sensbridge.core.RecordState
import android.app.Application
import android.hardware.Sensor
import android.media.AudioDeviceInfo
import android.util.Range
import android.util.Size
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.sensbridge.app.device.Microphones
import org.sensbridge.app.device.PhoneSensors
import org.sensbridge.app.device.SoundClock
import org.sensbridge.app.device.clockOffset
import org.sensbridge.app.device.fpsRange
import org.sensbridge.app.device.layoutOf
import org.sensbridge.app.device.levels
import org.sensbridge.app.device.microphoneId
import org.sensbridge.app.device.microphoneName
import org.sensbridge.app.device.pickSize
import org.sensbridge.app.device.sensorId
import org.sensbridge.app.device.soundChannels
import org.sensbridge.app.device.soundRates
import org.sensbridge.app.device.uprightRotation
import org.sensbridge.core.SampleBlock
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.nio.file.Files
import java.util.Locale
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

    @Test fun microphoneIdsAreStableAndDistinct() {
        val mic = AudioDeviceInfo.TYPE_BUILTIN_MIC
        val bottom = microphoneId(mic, "bottom", "Phone", setOf())
        assertEquals(bottom, microphoneId(mic, "bottom", "Phone", setOf()))
        assertNotEquals(bottom, microphoneId(mic, "back", "Phone", setOf()))
        assertNotEquals("two that cannot be told apart", bottom, microphoneId(mic, "bottom", "Phone", setOf(bottom)))
        val usb = AudioDeviceInfo.TYPE_USB_DEVICE
        assertEquals("another socket", microphoneId(usb, "card=1;device=0", "Mic", setOf()), microphoneId(usb, "card=2;device=0", "Mic", setOf()))
        assertTrue(listOf(bottom, microphoneId(255, "", "", setOf())).all { Microphones.isMicrophone(it) && it < 0x7f000000u })
        assertFalse(Microphones.isMicrophone(PhoneSensors.LOCATION) || Microphones.isMicrophone(sensorId(Sensor.TYPE_ACCELEROMETER, 0)))
    }

    @Test fun microphonesAreNamedAndUsedAsAndroidReports() {
        assertEquals("Built-in microphone, bottom", microphoneName(AudioDeviceInfo.TYPE_BUILTIN_MIC, "bottom", "Pixel"))
        assertEquals("USB microphone, Blue Yeti", microphoneName(AudioDeviceInfo.TYPE_USB_DEVICE, "card=1", "Blue Yeti"))
        assertEquals(listOf(16_000, 48_000), soundRates(listOf(48_000, 16_000, 48_000, 384_000)) { true })
        assertEquals("not restricted", listOf(8_000, 16_000), soundRates(listOf()) { it < 20_000 })
        assertEquals("guaranteed by Android", listOf(44_100), soundRates(listOf()) { false })
        assertEquals(4, soundChannels(listOf(1, 2, 4, 16), false))
        assertEquals(2, soundChannels(listOf(), true))
        assertEquals(1, soundChannels(listOf(), false))
    }

    @Test fun soundClockFindsLostSound() {
        val c = SoundClock(48_000)
        val ms = 1_000_000L
        // Android knows the time of an earlier frame; it wavers a little.
        assertEquals(SoundClock.At(0, 1000 * ms), c.next(960, 0, 1000 * ms, 1030 * ms))
        assertEquals(SoundClock.At(960, 1023 * ms), c.next(960, 480, 1013 * ms, 1050 * ms))
        assertTrue(c.measured)
        // 100 ms were discarded.
        val gap = c.next(960, 1920, 1140 * ms, 1170 * ms)
        assertEquals(1920 + 4800.0, gap.frame.toDouble(), 2.0)
        assertEquals(1140 * ms, gap.timeNs)
        assertEquals("not counted again", gap.frame + 960, c.next(960, 1920, 1140 * ms, 1190 * ms).frame)
        // While Android does not know the time, it is estimated evenly.
        val guess = c.next(960, null, 0, 1300 * ms)
        assertEquals(1180.0, guess.timeNs / 1e6, 0.1)
        assertFalse(c.measured)
        assertEquals("lost meanwhile", guess.frame + 960 + 4800, c.next(960, 4800, 1300 * ms, 1330 * ms).frame.toDouble(), 5.0)
    }

    private fun assertEquals(why: String, a: Long, b: Double, delta: Double) = assertEquals(why, a.toDouble(), b, delta)

    @Test fun soundClockAddsUpSmallLossesButNotTheSpeedOfTheClock() {
        // Ten minutes. The sound clock is 200 ppm slow, and times waver by 5 ms.
        fun play(lossMs: (Int) -> Int): SoundClock.At {
            val c = SoundClock(48_000)
            var t = 0.0
            var last: SoundClock.At? = null
            for (i in 0 until 30_000) {
                t += lossMs(i)
                last = c.next(960, i * 960L, (1e12 + (t + i % 7 - 3) * 1e6).toLong(), 0)
                t += 20 * 1.0002
            }
            return last!!
        }
        assertEquals("nothing was lost", 29_999 * 960L, play { 0 }.frame)
        // 8 ms every second, each too small to be told from wavering.
        val at = play { if (it % 50 == 25) 8 else 0 }
        val notCounted = at.timeNs / 1e9 - 1000 - 600 * 0.0002 - at.frame / 48_000.0
        assertTrue("$notCounted s", notCounted in -0.03..0.6) // 1 ms per second is taken for the clocks' difference
    }

    @Test fun soundClockStartsWithoutTimes() {
        val c = SoundClock(48_000)
        val ms = 1_000_000L
        assertEquals("the first block ended now", SoundClock.At(0, 980 * ms), c.next(960, null, 0, 1000 * ms))
        assertEquals(SoundClock.At(960, 1000 * ms), c.next(960, null, 0, 1025 * ms))
        assertEquals("the first real time is no loss", SoundClock.At(1920, 900 * ms), c.next(960, 1920, 900 * ms, 1040 * ms))
    }

    @Test fun levelIsRelativeToFullScale() {
        val half = byteArrayOf(0, 0x40)
        val stereo = ByteArray(400) { if (it % 4 < 2) half[it % 4] else 0 }
        val l = levels(stereo, 2)
        assertEquals(-6.02, l[0], 0.01)
        assertEquals("silence has a floor", -120.0, l[1], 0.0)
        assertEquals(0.0, levels(byteArrayOf(0, 0x80.toByte()), 1)[0], 0.0)
    }

    /** WCAG 2.2, level AA: 4.5 for text, 3 for symbols and controls. */
    @Test fun everyTextHasEnoughContrast() {
        fun ratio(a: Color, b: Color): Double { val (x, y) = listOf(a, b).map { it.luminance() + 0.05 }.sortedDescending(); return x / y }
        for ((name, m, c) in listOf(Triple("light", lightScheme, lightColors), Triple("dark", darkScheme, darkColors))) {
            val text = listOf(
                m.onSurface to c.page, m.onSurface to c.card, m.onSurfaceVariant to c.page, m.onSurfaceVariant to c.card, m.primary to c.page, m.primary to c.card, m.error to c.page, m.error to c.card,
                m.onSurfaceVariant to m.surfaceContainer, m.onSurfaceVariant to m.surfaceContainerHigh, m.onPrimary to m.primary, m.onPrimaryContainer to m.primaryContainer,
                m.onSecondaryContainer to m.secondaryContainer, m.onError to m.error, m.onErrorContainer to m.errorContainer, m.inverseOnSurface to m.inverseSurface,
                c.onGoodContainer to c.goodContainer, c.onWarnContainer to c.warnContainer,
            )
            text.forEachIndexed { i, (a, b) -> assertTrue("$name, pair $i: ${ratio(a, b)}", ratio(a, b) >= 4.5) }
            assertTrue("$name, outline", ratio(m.outline, c.card) >= 3 && ratio(m.outline, c.page) >= 3)
        }
    }

    @Test fun aRecordingMayStartAfterAFailedOne() {
        val status = { s: RecordState -> RecordingStatus(s, null, null, 0u, 0u, 0u, null, 0u, false, null, listOf()) }
        assertEquals(listOf(RecordState.OFF, RecordState.FAILED), RecordState.entries.filter { status(it).mayStart() })
        assertFalse("not known yet", (null as RecordingStatus?).mayStart())
    }

    @Test fun chartScalesAreRound() {
        assertEquals(listOf(-10.0, -5.0, 0.0, 5.0, 10.0), ticks(-9.81, 9.81))
        assertEquals(listOf(0.0, 5.0, 10.0), ticks(0.0, 9.81))
        assertEquals("on the border", listOf(0.0, 0.5, 1.0), ticks(0.0, 1.0))
        for ((low, high) in listOf(0.0 to 0.0, 1013.2 to 1013.2, -3.0 to -3.0, 1e-7 to 2e-7, 48.137154 to 48.137161, -1e9 to 1e9)) {
            val t = ticks(low, high)
            assertTrue("$low to $high: $t", t.size in 2..8 && t.first() <= low + 1e-9 && t.last() >= high - 1e-9)
        }
        Locale.setDefault(Locale.US)
        assertEquals("9.81", fixed(9.8066, decimals(5.0, 2)))
        assertEquals("no minus before nothing", "0.00", fixed(-0.0001, 2))
        assertEquals("–", fixed(Double.NaN, 2))
        assertEquals("1013", fixed(1013.2, decimals(100.0, 2)))
    }

    @Test fun theCodeIsShownInGroups() {
        for (n in 0..CODE_LENGTH) {
            val code = "ABCDEFGHJKMNPQRS".take(n)
            val t = codeGroups.filter(AnnotatedString(code))
            assertEquals(code.chunked(4).joinToString("-"), t.text.text)
            for (i in 0..n) {
                val at = t.offsetMapping.originalToTransformed(i)
                assertTrue(at in 0..t.text.length)
                assertEquals("cursor $i of $n", i, t.offsetMapping.transformedToOriginal(at))
            }
            for (i in 0..t.text.length) assertTrue(t.offsetMapping.transformedToOriginal(i) in 0..n)
        }
    }
}
