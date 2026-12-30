package org.sensbridge.app.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.NavHostController
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import org.sensbridge.app.Bridge

private data class Tab(val route: String, val label: String, val symbol: String)

private val tabs = listOf(
    Tab("home", "Home", "⌂"), Tab("devices", "Devices", "⇄"), Tab("live", "Live", "∿"),
    Tab("record", "Record", "●"), Tab("settings", "Settings", "⚙"),
)

private val titles = mapOf(
    "home" to "SensBridge", "devices" to "Devices", "find" to "Find devices", "device/{id}" to "Device",
    "sensors" to "Sensors and microphones", "sensor/{device}/{id}" to "Sensor", "live" to "Live", "camera" to "Camera",
    "record" to "Recording", "history" to "Recordings", "session/{name}" to "Recording", "settings" to "Settings",
    "security" to "Security and pairing", "diagnostics" to "Diagnostics",
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SensBridgeApp(bridge: Bridge) = MaterialTheme(
    if (isSystemInDarkTheme()) darkColorScheme(primary = Color(0xFF9CC8F5)) else lightColorScheme(primary = Color(0xFF0B57A4)),
) {
    val nav = rememberNavController()
    val snack = remember { SnackbarHostState() }
    val route = nav.currentBackStackEntryAsState().value?.destination?.route
    val startError by bridge.startError.collectAsStateWithLifecycle()
    LaunchedEffect(bridge) { bridge.messages.collect { snack.showSnackbar(it.take(300)) } }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(titles[route] ?: "SensBridge") },
                navigationIcon = { if (route != null && tabs.none { it.route == route }) TextButton({ nav.popBackStack() }) { Text("Back") } },
            )
        },
        bottomBar = {
            NavigationBar {
                tabs.forEach { t ->
                    NavigationBarItem(
                        selected = route == t.route,
                        onClick = { nav.navigate(t.route) { popUpTo("home") { saveState = true }; launchSingleTop = true; restoreState = true } },
                        icon = { Text(t.symbol, Modifier.clearAndSetSemantics {}, style = MaterialTheme.typography.titleLarge) },
                        label = { Text(t.label) },
                    )
                }
            }
        },
        snackbarHost = { SnackbarHost(snack) },
    ) { inner ->
        Box(Modifier.padding(inner).fillMaxSize()) {
            startError?.let { StartProblem(it, bridge::resetIdentity) } ?: Routes(nav, bridge)
        }
    }
}

@Composable
private fun Routes(nav: NavHostController, b: Bridge) = NavHost(nav, "home") {
    val go: (String) -> Unit = { nav.navigate(it) }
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
private fun StartProblem(error: String, reset: () -> Unit) = Column(Modifier.padding(16.dp), Arrangement.spacedBy(12.dp)) {
    var ask by remember { mutableStateOf(false) }
    Text("SensBridge cannot start", style = MaterialTheme.typography.titleLarge)
    Problem(error)
    Hint("If this phone's identity can no longer be read, it can be replaced. Recordings stay. Every device must then be paired again.")
    Button({ ask = true }) { Text("Create a new identity") }
    if (ask) Confirm("Create a new identity?", "All pairings are lost.", "Create", { ask = false }, reset)
}

@Composable
fun Confirm(title: String, text: String, action: String, dismiss: () -> Unit, confirm: () -> Unit) = AlertDialog(
    onDismissRequest = dismiss,
    title = { Text(title) },
    text = { Text(text) },
    confirmButton = { TextButton({ dismiss(); confirm() }) { Text(action) } },
    dismissButton = { TextButton(dismiss) { Text("Cancel") } },
)
