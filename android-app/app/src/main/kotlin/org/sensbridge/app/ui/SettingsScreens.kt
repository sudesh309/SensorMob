package org.sensbridge.app.ui

import android.os.Build
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.sensbridge.app.Appearance
import org.sensbridge.app.Bridge
import org.sensbridge.app.BuildConfig
import org.sensbridge.app.Prefs
import org.sensbridge.app.R
import org.sensbridge.core.Qos
import java.text.DateFormat
import java.util.Date

@Composable
fun SettingsScreen(b: Bridge, go: (String) -> Unit) {
    val p = b.prefs
    val appearance by p.appearance.collectAsStateWithLifecycle()
    var name by rememberSaveable { mutableStateOf(p.phoneName) }
    var free by rememberSaveable { mutableStateOf("${p.keepFreeMb}") }
    var low by remember { mutableStateOf(p.lowLatency) }
    var group by remember { mutableStateOf(p.groupReadings) }
    var drop by remember { mutableStateOf(p.dropVideoFirst) }
    Page {
        item {
            Section("Appearance") {
                Choices(null, Appearance.entries, appearance, { when (it) { Appearance.SYSTEM -> "As the phone"; Appearance.LIGHT -> "Light"; Appearance.DARK -> "Dark" } }, choose = p::setAppearance)
            }
        }
        item {
            Section("This phone") {
                OutlinedTextField(
                    name, { name = it.take(64); if (name.isNotBlank()) p.phoneName = name }, Modifier.fillMaxWidth(), label = { Text("Name of this phone") }, singleLine = true, isError = name.isBlank(),
                    supportingText = { Text(if (name.isBlank()) "Needs at least one character; \"${p.phoneName}\" stays" else "Used for devices paired after the next start of the app") },
                )
            }
        }
        item {
            Group("Sensors") {
                SwitchItem("Lowest delay", "Lost readings are not repeated, only counted", R.drawable.sym_timer, low) {
                    low = it
                    p.lowLatency = it
                    b.act { setTelemetryQos(if (it) Qos.LOW_LATENCY else Qos.RELIABLE) }
                }
                SwitchItem("Group readings to save battery", "Shown and sent up to half a second later. Only sensors with their own memory can do this.", R.drawable.sym_schedule, group) {
                    group = it
                    b.setGrouping(it)
                }
            }
        }
        item {
            Group("Recording", "Applies after the next start of the app. Recording is always off when the app starts.") {
                Item("Storage to keep free", symbol = R.drawable.sym_save, below = {
                    val n = free.toIntOrNull()
                    val ok = n != null && n in Prefs.KEEP_FREE_MB
                    OutlinedTextField(
                        free, { free = it.filter(Char::isDigit).take(6); free.toIntOrNull()?.takeIf { v -> v in Prefs.KEEP_FREE_MB }?.let { v -> p.keepFreeMb = v } }, Modifier.fillMaxWidth(),
                        label = { Text("MB") }, singleLine = true, isError = !ok, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        supportingText = { Text(if (ok) "The recording ends before less than this is left" else "From ${Prefs.KEEP_FREE_MB.first} to ${Prefs.KEEP_FREE_MB.last}; ${p.keepFreeMb} stays") },
                    )
                })
                SwitchItem("When storage runs low, give up video first", "Otherwise the whole recording ends", R.drawable.sym_movie, drop) { drop = it; p.dropVideoFirst = it }
            }
        }
        item {
            Group("About") {
                LinkItem("Security and pairing", "How connections are protected, paired devices", R.drawable.sym_shield) { go("security") }
                LinkItem("Diagnostics", "Connection figures and events", R.drawable.sym_monitor_heart) { go("diagnostics") }
                Item("Version", BuildConfig.VERSION_NAME, R.drawable.sym_info)
            }
        }
    }
}

private fun identity(id: String) = id.chunked(4).joinToString(" ")

@Composable
fun SecurityScreen(b: Bridge) {
    val s by b.state.collectAsStateWithLifecycle()
    var remove by remember { mutableStateOf<String?>(null) }
    Page {
        item {
            Group("How connections are protected") {
                Item("Only paired devices", "Pairing uses a one-time code and stores the other side's key. Afterwards only that device is accepted.", R.drawable.sym_link)
                Item("Encrypted on the way", "Everything sent is encrypted, over Wi-Fi and Bluetooth.", R.drawable.sym_shield)
                Item("You decide what runs", "Devices cannot switch on this phone's sensors, microphones, camera or recording.", R.drawable.sym_smartphone)
                Item("Recordings", "Protected by Android's storage encryption, not separately by this app.", R.drawable.sym_folder_open)
            }
        }
        item {
            Section("This phone") {
                Hint("Identity")
                SelectionContainer { Text(s.own?.id?.let(::identity) ?: "not reported", fontFamily = FontFamily.Monospace) }
                Hint("Compare it with \"sensbridge-pi status\" on the device if in doubt.")
            }
        }
        items(s.paired, { it.id }) { p ->
            Group(p.name) {
                Item("Paired ${DateFormat.getDateInstance().format(Date(p.pairedAtUnix.toLong() * 1000))}", "Identity ${identity(p.id)}", s.details[p.id]?.kind.symbol())
                ActionItem("Unpair", symbol = R.drawable.sym_delete, danger = true) { remove = p.id }
            }
        }
    }
    remove?.let { id -> Confirm("Unpair?", "The device must be paired again before it can connect.", "Unpair", { remove = null }, danger = true) { b.unpair(id) } }
}

@Composable
fun DiagnosticsScreen(b: Bridge) {
    val s by b.state.collectAsStateWithLifecycle()
    val log by b.log.collectAsStateWithLifecycle()
    Page {
        items(s.peers, { it.id }) { p ->
            Section(p.name) {
                Fact("Status", p.state.label())
                Fact("Connection", listOfNotNull(p.transport?.label(), p.address).joinToString(", ").ifEmpty { "none" })
                Fact("UDP", if (p.udp) "in use" else "not in use")
                Fact("Connected for", p.connectedMs?.let(::duration))
                Fact("Round trip", p.rttNs?.let(::millis))
                Fact("Delay of readings", p.latencyNs?.let { "${millis(it)} ± ${p.latencyUncertaintyNs?.let(::millis) ?: "?"}" })
                Fact("Clock difference", p.clock?.let { "${number(it.offsetNs / 1e6)} ms ± ${millis(it.uncertaintyNs)}" })
                Fact("Clock drift", p.clock?.driftPpm?.let { "${number(it)} ppm" })
                Fact("Sending", rate(p.txBps))
                Fact("Receiving", rate(p.rxBps))
                Fact("Loss", percent(p.lossPermille))
                Fact("Send queue", "${percent(p.queuePermille)} full")
                Fact("Dropped before sending", "${p.sendDropped}")
                Fact("Rejected packets", "${p.rejectedDatagrams}")
                p.incoming.forEach { Fact("Stream ${it.stream}", "${it.received} received, ${it.missing} lost") }
            }
        }
        item {
            Section("This phone") {
                Fact("Model", "${Build.MANUFACTURER} ${Build.MODEL}")
                Fact("Android", "${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT})")
                Fact("Received but not shown", "${s.notShown}")
                Fact("Bluetooth", b.bluetooth.problem() ?: "ready")
            }
        }
        item {
            Section("Events") {
                if (log.isEmpty()) Hint("None since the start.") else SelectionContainer { Text(log.asReversed().joinToString("\n"), style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace) }
            }
        }
    }
}
