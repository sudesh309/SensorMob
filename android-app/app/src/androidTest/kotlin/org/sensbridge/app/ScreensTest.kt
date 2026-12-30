package org.sensbridge.app

import android.graphics.Bitmap
import android.util.Log
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.accessibility.disableAccessibilityChecks
import androidx.compose.ui.test.junit4.accessibility.enableAccessibilityChecks
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.tryPerformAccessibilityChecks
import androidx.test.platform.app.InstrumentationRegistry
import com.google.android.apps.common.testing.accessibility.framework.AccessibilityCheckResult.AccessibilityCheckResultType
import com.google.android.apps.common.testing.accessibility.framework.checks.TextContrastCheck
import com.google.android.apps.common.testing.accessibility.framework.integrations.espresso.AccessibilityValidator
import com.google.android.apps.common.testing.accessibility.framework.uielement.ViewHierarchyElement
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import java.io.File
import java.util.Locale

/** Google's accessibility checks on every page, with real rendering. Faults go to the log at once, pictures to the app's cache. */
class ScreensTest {
    @get:Rule val ui = createAndroidComposeRule<MainActivity>()
    private val bridge get() = (ui.activity.application as App).bridge
    private val faults = sortedSetOf<String>()
    private var page = ""
    private var checked = 0

    private fun tap(text: String) {
        val b = hasText(text) and hasClickAction()
        if (ui.onAllNodes(b).fetchSemanticsNodes().isEmpty()) ui.onAllNodes(hasScrollAction()).onLast().performScrollToNode(b)
        ui.onAllNodes(b).onFirst().performClick()
        ui.waitForIdle()
    }

    private fun switchedOff(e: ViewHierarchyElement?): Boolean = e != null && (e.isEnabled == false || switchedOff(e.parentView))

    private val validator = AccessibilityValidator().setRunChecksFromRootView(true).setCaptureScreenshots(true).setThrowExceptionFor(null).addCheckListener { _, results ->
        checked++
        results.filter { it.type == AccessibilityCheckResultType.ERROR || it.type == AccessibilityCheckResultType.WARNING }
            // WCAG asks no contrast of what is switched off; the label itself does not know that its button is.
            .filterNot { r -> r.sourceCheckClass == TextContrastCheck::class.java && switchedOff(r.element) }
            .map { "$page: ${it.type} ${it.sourceCheckClass.simpleName}: ${it.getMessage(Locale.ENGLISH)} [${it.element?.text ?: it.element?.contentDescription ?: it.element?.className} ${it.element?.boundsInScreen}]" }
            .forEach { if (faults.add(it)) Log.w("Accessibility", it) }
    }

    private fun check(name: String) {
        page = name
        ui.enableAccessibilityChecks(validator)
        ui.onAllNodes(isRoot()).onLast().tryPerformAccessibilityChecks()
        ui.disableAccessibilityChecks() // else every tap checks the whole page again
        val dir = File(ui.activity.cacheDir, "pages").apply { mkdirs() }
        File(dir, "$name.png").outputStream().use { InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()?.compress(Bitmap.CompressFormat.PNG, 100, it) } // none on images made for automated tests
    }

    private fun back() { ui.onNodeWithContentDescription("Back").performClick(); ui.waitForIdle() }
    /** The second tap on a tab leads to its first page. */
    private fun root(tab: String) { tap(tab); if (ui.onAllNodesWithContentDescription("Back").fetchSemanticsNodes().isNotEmpty()) tap(tab) }

    @Test fun everyPageIsAccessible() {
        ui.waitUntil(120_000) { bridge.state.value.own != null }
        for (look in listOf(Appearance.LIGHT, Appearance.DARK)) {
            bridge.prefs.setAppearance(look)
            val l = look.name.lowercase()
            root("Home"); check("$l-home")
            tap("Sensors and microphones"); check("$l-sensors")
            val microphone = bridge.state.value.own!!.sensors.firstOrNull { it.name.startsWith("Built-in microphone") }
            if (microphone != null) { tap(microphone.name); check("$l-microphone"); back() }
            back(); tap("Camera"); check("$l-camera")
            root("Devices"); check("$l-devices"); tap("Add a device"); check("$l-find")
            root("Live"); check("$l-live")
            root("Record"); check("$l-record"); tap("Earlier recordings"); check("$l-history")
            root("Settings"); check("$l-settings"); tap("Security and pairing"); check("$l-security"); back(); tap("Diagnostics"); check("$l-diagnostics")
        }
        bridge.prefs.setAppearance(Appearance.SYSTEM)
        assertTrue("the checks did not run", checked >= 22)
        assertEquals(faults.joinToString("\n"), 0, faults.size)
    }
}
