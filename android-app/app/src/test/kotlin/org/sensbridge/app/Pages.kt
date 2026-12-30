package org.sensbridge.app

import android.graphics.Bitmap
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.unit.dp
import android.provider.Settings
import androidx.compose.ui.graphics.asAndroidBitmap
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
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.core.app.ApplicationProvider
import org.junit.After
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.sensbridge.core.RecordState
import java.io.File
import java.util.concurrent.TimeUnit

/** Opens the pages of the app on a simulated Android (Robolectric), looks at them and takes pictures. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = TestApp::class, qualifiers = "w411dp-h891dp-xxhdpi")
abstract class Pages {
    @get:Rule val ui = createEmptyComposeRule()
    private val shots = System.getProperty("shots")?.let(::File)
    protected val bridge get() = ApplicationProvider.getApplicationContext<TestApp>().bridge

    @After fun stop() = bridge.shutdownForTest()

    protected fun waitFor(what: String, check: () -> Boolean) {
        val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(30)
        while (!check()) {
            bridge.startError.value?.let { fail("the core did not start: $it") }
            if (System.nanoTime() > end) fail("timed out: $what; ${bridge.state.value.peers} ${bridge.log.value}")
            shadowOf(android.os.Looper.getMainLooper()).idle()
            Thread.sleep(20)
        }
        ui.waitForIdle()
    }

    protected fun shot(name: String) {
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
     * do nothing under Robolectric; ScreensTest runs them. LogicTest checks the colours.
     */
    protected fun checkAccessibility() {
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

    protected fun tap(text: String) {
        val button = hasText(text) and hasClickAction()
        fun visible() = ui.onAllNodes(button).run { fetchSemanticsNodes().indices.firstOrNull { get(it).isDisplayed() } }
        if (visible() == null) ui.onAllNodes(hasScrollAction()).onLast().performScrollToNode(button)
        ui.onAllNodes(button)[visible() ?: fail("not visible: $text").let { 0 }].performClick()
        ui.waitForIdle()
    }

    protected fun tour(look: String) {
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
    protected fun root(tab: String) { tap(tab); if (ui.onAllNodesWithContentDescription("Back").fetchSemanticsNodes().isNotEmpty()) tap(tab) }
    /** A dialog is a window of its own and may be laid out a moment later. */
    protected fun question(title: String) = waitFor(title) { ui.onAllNodesWithText(title).run { fetchSemanticsNodes().isNotEmpty() && onFirst().isDisplayed() } }
    protected fun back() { ui.onNodeWithContentDescription("Back").performClick(); ui.waitForIdle() }
    protected fun reach(text: String) { ui.onAllNodes(hasScrollAction()).onLast().performScrollToNode(hasText(text)); ui.waitForIdle() }
}
