package org.sensbridge.app.ui

import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.annotation.DrawableRes
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberTopAppBarState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.NavBackStackEntry
import androidx.navigation.NavHostController
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import org.sensbridge.app.Bridge
import org.sensbridge.app.LiveValues
import org.sensbridge.app.R
import org.sensbridge.app.State
import org.sensbridge.core.RecordState
import org.sensbridge.core.RecordingStatus

private data class Tab(val route: String, val label: String, @param:DrawableRes val symbol: Int, @param:DrawableRes val chosen: Int)

private val tabs = listOf(
    Tab("home", "Home", R.drawable.sym_home, R.drawable.sym_home_fill), Tab("devices", "Devices", R.drawable.sym_developer_board, R.drawable.sym_developer_board_fill),
    Tab("live", "Live", R.drawable.sym_show_chart, R.drawable.sym_show_chart),
    Tab("record", "Record", R.drawable.sym_radio_button_checked, R.drawable.sym_radio_button_checked_fill), Tab("settings", "Settings", R.drawable.sym_settings, R.drawable.sym_settings_fill),
)

private val titles = mapOf(
    "home" to "SensBridge", "devices" to "Devices", "find" to "Find a device", "device/{id}" to "Device",
    "sensors" to "Sensors and microphones", "sensor/{device}/{id}" to "Sensor", "live" to "Live", "camera" to "Camera",
    "record" to "Record", "history" to "Recordings", "session/{name}" to "Recording", "settings" to "Settings",
    "security" to "Security and pairing", "diagnostics" to "Diagnostics",
)

/** A page about one thing carries the name of that thing. */
private fun title(e: NavBackStackEntry?, s: State): String {
    val arg = { name: String -> e?.arguments?.getString(name) }
    val route = e?.destination?.route
    return when (route) {
        "device/{id}" -> s.paired.find { it.id == arg("id") }?.name
        "sensor/{device}/{id}" -> (if (arg("device") == LiveValues.OWN) s.own else s.details[arg("device")])?.sensors?.find { "${it.id}" == arg("id") }?.title()
        "session/{name}" -> arg("name")
        else -> null
    } ?: titles[route] ?: "SensBridge"
}

/** The tab that the shown page was reached from. All others lie on top of home. */
private fun NavHostController.tab(): String = tabs.drop(1).firstOrNull { t -> runCatching { getBackStackEntry(t.route) }.isSuccess }?.route ?: "home"

/** A tab keeps its place; a second tap leads to its first page. */
private fun NavHostController.openTab(route: String) {
    if (route == "home" || route == tab()) popBackStack(route, inclusive = false, saveState = route != tab())
    else navigate(route) { popUpTo("home") { saveState = true }; launchSingleTop = true; restoreState = true }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SensBridgeApp(bridge: Bridge) {
    val appearance by bridge.prefs.appearance.collectAsStateWithLifecycle()
    SensBridgeTheme(appearance) {
        val nav = rememberNavController()
        val snack = remember { SnackbarHostState() }
        val back = LocalOnBackPressedDispatcherOwner.current?.onBackPressedDispatcher // the arrow does what Android's own "back" does
        val entry = nav.currentBackStackEntryAsState().value
        val route = entry?.destination?.route
        val s by bridge.state.collectAsStateWithLifecycle()
        val startError by bridge.startError.collectAsStateWithLifecycle()
        LaunchedEffect(bridge) { bridge.messages.collect { snack.showSnackbar(it.take(300)) } }
        // Beside the content where there is room for it: tablets and phones held sideways.
        val wide = LocalWindowInfo.current.containerSize.width / LocalDensity.current.density >= 600
        val tab = entry?.let { nav.tab() } ?: "home"
        val scroll = TopAppBarDefaults.pinnedScrollBehavior(key(entry?.id) { rememberTopAppBarState() }) // each page starts at its top
        val r = s.recording
        // Shrinks before it is cut off: a long name, or a large text setting.
        val titleStyle = if (route == tab) MaterialTheme.typography.headlineSmall else MaterialTheme.typography.titleLarge
        val recordingBar = r?.state == RecordState.RECORDING && route != "home" && route != "record"

        Surface(color = colors.page) {
            Row(Modifier.fillMaxSize()) {
                if (wide) NavigationRail(containerColor = colors.page) {
                    Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(4.dp)) {
                        tabs.forEach { t -> NavigationRailItem(tab == t.route, { nav.openTab(t.route) }, { Symbol(if (tab == t.route) t.chosen else t.symbol) }, label = { Text(t.label) }) }
                    }
                }
                Scaffold(
                    Modifier.weight(1f).nestedScroll(scroll.nestedScrollConnection),
                    topBar = {
                        TopAppBar(
                            title = { Text(title(entry, s), Modifier.semantics { heading() }, maxLines = 1, overflow = TextOverflow.Ellipsis, autoSize = TextAutoSize.StepBased(12.sp, titleStyle.fontSize), style = titleStyle) },
                            navigationIcon = { if (route != null && route != tab) IconButton({ back?.onBackPressed() }) { Symbol(R.drawable.sym_arrow_back, says = "Back") } },
                            colors = TopAppBarDefaults.topAppBarColors(containerColor = colors.page, scrolledContainerColor = MaterialTheme.colorScheme.surfaceContainer),
                            windowInsets = if (wide) WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.End) else TopAppBarDefaults.windowInsets,
                            scrollBehavior = scroll,
                        )
                    },
                    bottomBar = {
                        Column {
                            if (recordingBar) RecordingBar(r, if (wide) Modifier.windowInsetsPadding(WindowInsets.navigationBars.only(WindowInsetsSides.Bottom)) else Modifier, { nav.openTab("record") }) { bridge.stopRecording() }
                            if (!wide) NavigationBar {
                                tabs.forEach { t -> NavigationBarItem(tab == t.route, { nav.openTab(t.route) }, { Symbol(if (tab == t.route) t.chosen else t.symbol) }, label = { TabLabel(t.label) }) }
                            }
                        }
                    },
                    snackbarHost = { SnackbarHost(snack) },
                    containerColor = colors.page,
                    contentWindowInsets = if (wide) WindowInsets.safeDrawing.only(WindowInsetsSides.Vertical + WindowInsetsSides.End) else WindowInsets.safeDrawing,
                ) { inner ->
                    Box(Modifier.padding(inner).consumeWindowInsets(inner).fillMaxSize()) {
                        startError?.let { StartProblem(it, bridge::resetIdentity) } ?: Routes(nav, bridge)
                    }
                }
            }
        }
    }
}

/** Five labels share the width. They grow with the text setting only as far as they fit, as in Android's own bars. */
@Composable
private fun TabLabel(text: String) = LocalDensity.current.let { d ->
    CompositionLocalProvider(LocalDensity provides Density(d.density, d.fontScale.coerceAtMost(1.3f))) { Text(text, maxLines = 1) }
}

/** A running recording stays in sight on every page, with the way to end it. */
@Composable
private fun RecordingBar(r: RecordingStatus, modifier: Modifier, open: () -> Unit, stop: () -> Unit) = Surface(color = MaterialTheme.colorScheme.errorContainer, contentColor = MaterialTheme.colorScheme.onErrorContainer) {
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).clickable(onClickLabel = "Show the recording", role = Role.Button, onClick = open).heightIn(min = 56.dp).padding(start = 20.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Spacer(Modifier.size(12.dp).background(MaterialTheme.colorScheme.error, CircleShape))
            Text("Recording  ${duration(r.elapsedMs)}", style = MaterialTheme.typography.titleSmall.digits())
        }
        TextButton(stop, Modifier.padding(horizontal = 8.dp)) { Text("Stop recording", color = MaterialTheme.colorScheme.onErrorContainer) }
    }
}

@Composable
private fun Routes(nav: NavHostController, b: Bridge) = NavHost(
    nav, "home", enterTransition = { fadeIn(tween(200)) }, exitTransition = { fadeOut(tween(100)) },
) {
    val go: (String) -> Unit = { r -> if (tabs.any { it.route == r }) nav.openTab(r) else nav.navigate(r) }
    composable("home") { HomeScreen(b, go) }
    composable("devices") { DevicesScreen(b, go) }
    composable("find") { FindScreen(b) { nav.popBackStack() } }
    composable("device/{id}") { DeviceScreen(b, it.arguments?.getString("id").orEmpty(), go) { nav.popBackStack() } }
    composable("sensors") { PhoneSensorsScreen(b, go) }
    composable("sensor/{device}/{id}") {
        SensorScreen(b, it.arguments?.getString("device").orEmpty(), it.arguments?.getString("id")?.toUIntOrNull() ?: 0u)
    }
    composable("live") { LiveScreen(b, go) }
    composable("camera") { CameraScreen(b) }
    composable("record") { RecordScreen(b, go) }
    composable("history") { HistoryScreen(b, go) }
    composable("session/{name}") { SessionScreen(b, it.arguments?.getString("name").orEmpty()) { nav.popBackStack() } }
    composable("settings") { SettingsScreen(b, go) }
    composable("security") { SecurityScreen(b) }
    composable("diagnostics") { DiagnosticsScreen(b) }
}

@Composable
private fun StartProblem(error: String, reset: () -> Unit) {
    var ask by remember { mutableStateOf(false) }
    Page {
        item {
            Empty(R.drawable.sym_error, "SensBridge cannot start", "If this phone's identity can no longer be read, it can be replaced. Recordings stay. Every device must then be paired again.") {
                Problem(error)
                MainButton("Create a new identity") { ask = true }
            }
        }
    }
    if (ask) Confirm("Create a new identity?", "All pairings are lost.", "Create", { ask = false }, danger = true, confirm = reset)
}
