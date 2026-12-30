package org.sensbridge.app.ui

import android.os.Build
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import org.sensbridge.app.Bridge
import org.sensbridge.app.BuildConfig
import org.sensbridge.core.Qos
import java.text.DateFormat
import java.util.Date

@Composable
fun SettingsScreen(b: Bridge, go: (String) -> Unit) {
    val p = b.prefs
    var name by rememberSaveable { mutableStateOf(p.phoneName) }
    var free by rememberSaveable { mutableStateOf("${p.keepFreeMb}") }
    var low by remember { mutableStateOf(p.lowLatency) }
    var group by remember { mutableStateOf(p.groupReadings) }
    var drop by remember { mutableStateOf(p.dropVideoFirst) }
    Page {
        item {
            Section("Connection") {
                OutlinedTextField(name, { name = it.take(64); if (name.isNotBlank()) p.phoneName = name }, Modifier.fillMaxWidth(), label = { Text("Name of this phone") }, singleLine = true)
                Hint("Used for devices paired after the next start of the app.")
                Toggle("Lowest delay for sensors", "Lost readings are not repeated, only counted", low) {
                    low = it
                    p.lowLatency = it
                    b.act { setTelemetryQos(if (it) Qos.LOW_LATENCY else Qos.RELIABLE) }
                }
            }
        }
        item {
            Section("Phone sensors") {
                Toggle("Group readings to save battery", "Shown and sent up to half a second later. Only sensors with their own memory can do this.", group) {
                    group = it
                    b.setGrouping(it)
                }
            }
        }
        item {
            Section("Recording") {
                OutlinedTextField(
                    free, { free = it.filter(Char::isDigit).take(6); free.toIntOrNull()?.let { n -> p.keepFreeMb = n } },
                    label = { Text("Storage to keep free, MB") }, singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                )
                Toggle("When storage runs low, give up video first", "Otherwise the whole recording ends", drop) { drop = it; p.dropVideoFirst = it }
                Hint("Applies after the next start of the app. Recording is always off when the app starts.")
            }
        }
        item {
            Section("More") {
                TextButton({ go("security") }) { Text("Security and pairing") }
                TextButton({ go("diagnostics") }) { Text("Diagnostics") }
                Fact("Version", BuildConfig.VERSION_NAME)
            }
        }
    }
}

@Composable
fun SecurityScreen(b: Bridge) {
    val s by b.state.collectAsStateWithLifecycle()
    var remove by remember { mutableStateOf<String?>(null) }
    Page {
        item {
            Section("How connections are protected") {
                Text("Pairing uses a one-time code and stores the other side's key. Afterwards only that device is accepted, and everything sent is encrypted, over Wi-Fi and Bluetooth.")
                Text("Devices cannot switch on this phone's sensors, microphones, camera or recording.")
                Text("Recordings on this phone are protected by Android's storage encryption, not separately by this app.")
            }
        }
        item {
            Section("This phone") {
                Fact("Identity", null.takeIf { s.own == null } ?: s.own?.id?.chunked(4)?.joinToString(" "))
                Hint("Compare it with \"sensbridge-pi status\" on the device if in doubt.")
            }
        }
        items(s.paired, { it.id }) { p ->
            Section(p.name) {
                Fact("Identity", p.id.chunked(4).joinToString(" "))
                Fact("Paired", DateFormat.getDateInstance().format(Date(p.pairedAtUnix.toLong() * 1000)))
                TextButton({ remove = p.id }) { Text("Unpair") }
            }
        }
    }
    remove?.let { id -> Confirm("Unpair?", "The device must be paired again before it can connect.", "Unpair", { remove = null }) { b.unpair(id) } }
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
                Fact("Loss", "${number(p.lossPermille.toInt() / 10.0)} %")
                Fact("Send queue", "${number(p.queuePermille.toInt() / 10.0)} % full")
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
                if (log.isEmpty()) Hint("None since the start.")
                log.asReversed().forEach { Text(it, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace) }
            }
        }
    }
}
