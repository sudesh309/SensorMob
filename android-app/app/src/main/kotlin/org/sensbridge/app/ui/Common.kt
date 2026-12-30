package org.sensbridge.app.ui

import org.sensbridge.app.R
import org.sensbridge.core.DeviceType
import org.sensbridge.core.LinkState
import org.sensbridge.core.PeerInfo
import org.sensbridge.core.SensorInfo
import org.sensbridge.core.SensorState
import org.sensbridge.core.SensorType
import org.sensbridge.core.Transport
import java.util.Locale
import kotlin.math.abs

/** Between facts in one line; commas also occur within them. */
const val DOT = " · "

fun number(v: Double): String = when {
    !v.isFinite() -> "–"
    v != 0.0 && (abs(v) >= 1e6 || abs(v) < 1e-3) -> String.format(Locale.getDefault(), "%.3e", v)
    abs(v) >= 100 -> String.format(Locale.getDefault(), "%.1f", v)
    else -> String.format(Locale.getDefault(), "%.3f", v)
}

fun bytes(b: ULong): String = when {
    b >= 1_000_000_000u -> String.format(Locale.getDefault(), "%.2f GB", b.toDouble() / 1e9)
    b >= 1_000_000u -> String.format(Locale.getDefault(), "%.1f MB", b.toDouble() / 1e6)
    else -> String.format(Locale.getDefault(), "%.1f kB", b.toDouble() / 1e3)
}

fun rate(bps: ULong): String =
    if (bps >= 1_000_000u) String.format(Locale.getDefault(), "%.1f Mbit/s", bps.toDouble() / 1e6) else String.format(Locale.getDefault(), "%.1f kbit/s", bps.toDouble() / 1e3)
fun millis(ns: ULong) = "${number(ns.toDouble() / 1e6)} ms"
/** For figures at a glance: two significant digits are enough. */
fun shortMillis(ns: ULong) = (ns.toDouble() / 1e6).let { "${fixed(it, if (it < 10) 1 else 0)} ms" }
fun duration(ms: ULong): String = (ms / 1000u).toLong().let { "%d:%02d:%02d".format(it / 3600, it / 60 % 60, it % 60) }

fun SensorType.label(): String = when (this) {
    is SensorType.Other -> name.replace('_', ' ')
    else -> this::class.simpleName.orEmpty().replace(Regex("(?<=[a-z])(?=[A-Z])"), " ").lowercase()
}.replaceFirstChar(Char::uppercase)

fun DeviceType.label() = when (this) {
    DeviceType.ANDROID -> "Android"
    DeviceType.RASPBERRY_PI -> "Raspberry Pi"
    DeviceType.ARDUINO_UNO_Q -> "Arduino UNO Q"
    DeviceType.GENERIC_LINUX -> "Linux"
    DeviceType.SIMULATOR -> "Simulator"
}

fun Transport.label() = when (this) {
    Transport.WIFI -> "Wi-Fi"
    Transport.BLUETOOTH_CLASSIC -> "Bluetooth"
    Transport.BLUETOOTH_LE -> "Bluetooth LE"
}

/** Limits chosen for sensor streams: beyond them delays or gaps become noticeable. */
fun PeerInfo.quality(): String = when {
    state != LinkState.CONNECTED -> state.label()
    lossPermille > 50u || (rttNs ?: 0u) > 500_000_000u || queuePermille > 800u -> "Poor"
    lossPermille > 10u || (rttNs ?: 0u) > 150_000_000u || queuePermille > 400u -> "Fair"
    else -> "Good"
}

/** State and quality in one; the word says what the colour says. */
fun PeerInfo?.status(): Pair<String, Tone> = when (this?.state) {
    LinkState.CONNECTED -> when (quality()) { "Good" -> "Connected" to Tone.GOOD; "Fair" -> "Fair connection" to Tone.WARN; else -> "Poor connection" to Tone.BAD }
    LinkState.CONNECTING, LinkState.RECONNECTING -> state.label() to Tone.BUSY
    LinkState.FAILED -> "Connection failed" to Tone.BAD
    LinkState.DISCONNECTED, null -> "Not connected" to Tone.NEUTRAL
}

fun SensorState.tone() = when (this) {
    SensorState.ACTIVE -> Tone.GOOD
    SensorState.FAULTED -> Tone.BAD
    SensorState.TEMPORARILY_UNAVAILABLE -> Tone.WARN
    else -> Tone.NEUTRAL
}

fun percent(permille: UInt) = String.format(Locale.getDefault(), "%.1f %%", permille.toInt() / 10.0)

fun LinkState.label() = when (this) {
    LinkState.DISCONNECTED -> "Not connected"
    LinkState.CONNECTING -> "Connecting"
    LinkState.CONNECTED -> "Connected"
    LinkState.RECONNECTING -> "Reconnecting"
    LinkState.FAILED -> "Failed"
}

fun SensorState.label() = when (this) {
    SensorState.AVAILABLE -> "Available"
    SensorState.ACTIVE -> "Active"
    SensorState.INACTIVE -> "Inactive"
    SensorState.UNSUPPORTED -> "Not supported"
    SensorState.TEMPORARILY_UNAVAILABLE -> "Temporarily unavailable"
    SensorState.FAULTED -> "Faulted"
}

fun DeviceType?.symbol() = if (this == DeviceType.ANDROID) R.drawable.sym_smartphone else R.drawable.sym_developer_board

fun SensorType.symbol() = when (this) {
    SensorType.Microphone -> R.drawable.sym_mic
    SensorType.Accelerometer, SensorType.LinearAcceleration, SensorType.Gravity -> R.drawable.sym_open_with
    SensorType.Gyroscope, SensorType.RotationVector -> R.drawable.sym_3d_rotation
    SensorType.Magnetometer -> R.drawable.sym_explore
    SensorType.Pressure -> R.drawable.sym_speed
    SensorType.AmbientLight -> R.drawable.sym_light_mode
    SensorType.Proximity -> R.drawable.sym_radar
    SensorType.Location -> R.drawable.sym_location_on
    SensorType.Temperature -> R.drawable.sym_thermostat
    SensorType.Humidity -> R.drawable.sym_humidity_percentage
    SensorType.Voltage, SensorType.Current, SensorType.Power -> R.drawable.sym_bolt
    SensorType.Frequency -> R.drawable.sym_graphic_eq
    SensorType.FanSpeed -> R.drawable.sym_mode_fan
    SensorType.DigitalInput -> R.drawable.sym_toggle_on
    SensorType.AnalogInput -> R.drawable.sym_tune
    is SensorType.Other -> R.drawable.sym_sensors
}

/** Where to look for a sensor in a long list. */
fun SensorType.group() = when (this) {
    SensorType.Accelerometer, SensorType.LinearAcceleration, SensorType.Gravity, SensorType.Gyroscope, SensorType.RotationVector -> "Movement"
    SensorType.Magnetometer, SensorType.Location, SensorType.Proximity -> "Position"
    SensorType.Pressure, SensorType.AmbientLight, SensorType.Temperature, SensorType.Humidity -> "Surroundings"
    else -> "Other sensors"
}

/** The core writes units in plain ASCII. */
fun unitLabel(u: String) = when (u) { "degC" -> "°C"; "m/s^2" -> "m/s²"; "uT" -> "µT"; "deg" -> "°"; else -> u }

val SensorInfo.isMicrophone get() = kind == SensorType.Microphone
fun SensorInfo.title() = if (simulated) "$name (simulated)" else name
val SensorInfo.usable get() = state != SensorState.UNSUPPORTED

/** Rates to offer, within what the sensor reports. */
fun SensorInfo.rateChoices(): List<Double> {
    if (discreteRatesHz.isNotEmpty()) return discreteRatesHz
    val max = maxRateHz ?: 10.0
    val steps = listOf(0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 25.0, 50.0, 100.0, 200.0, 400.0)
    return (steps.filter { it >= (minRateHz ?: 0.0) && it < max } + max).distinct()
}
/** For a microphone: enough for speech at a third of the data of 48 kHz. */
fun SensorInfo.defaultRate() = rateChoices().let { r ->
    if (isMicrophone) r.firstOrNull { it >= 16_000 } ?: r.last() else r.lastOrNull { it <= 10 } ?: r.first()
}
fun rateLabel(hz: Double) = if (hz >= 1000) "${short(hz / 1000)} kHz" else "${short(hz)} Hz"
private fun short(v: Double) = String.format(Locale.getDefault(), "%.3f", v).trimEnd('0').trimEnd('.', ',')
