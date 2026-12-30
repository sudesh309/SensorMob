package org.sensbridge.app

import androidx.test.core.app.ActivityScenario
import org.junit.Test
import org.robolectric.annotation.Config

/**
 * A class of its own, for a process of its own: Robolectric loads the app once per version of
 * Android, but all copies share one Rust core, which then calls back into the wrong copy.
 */
@Config(sdk = [28])
class OldestAndroidTest : Pages() {
    @Test fun everyScreenOpens() = ActivityScenario.launch(MainActivity::class.java).use {
        waitFor("state") { bridge.state.value.own != null }
        tour("oldest")
    }
}
