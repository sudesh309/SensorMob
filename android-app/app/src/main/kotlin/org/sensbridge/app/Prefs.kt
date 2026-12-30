package org.sensbridge.app

import android.content.Context
import android.os.Build
import androidx.core.content.edit
import kotlinx.coroutines.flow.MutableStateFlow

/** How to reach a paired device. */
data class Reach(
    val host: String? = null,
    val port: Int = DEFAULT_PORT,
    val bluetooth: String? = null,
    val lowEnergy: Boolean = false,
    val use: Use = Use.AUTOMATIC,
) {
    /** Which of the known ways may be used. */
    enum class Use { AUTOMATIC, WIFI, BLUETOOTH }

    companion object { const val DEFAULT_PORT = 47801 }
}

enum class Appearance { SYSTEM, LIGHT, DARK }

/** User settings. Contains no secrets. */
class Prefs(context: Context) {
    private val p = context.getSharedPreferences("settings", Context.MODE_PRIVATE)

    val appearance = MutableStateFlow(Appearance.entries.find { it.name == p.getString("appearance", null) } ?: Appearance.SYSTEM)
    fun setAppearance(v: Appearance) {
        p.edit { putString("appearance", v.name) }
        appearance.value = v
    }

    var phoneName: String
        get() = p.getString("name", null) ?: Build.MODEL
        set(v) = p.edit { putString("name", v.trim().take(64)) }
    var keepFreeMb: Int
        get() = p.getInt("keepFreeMb", 500)
        set(v) = p.edit { putInt("keepFreeMb", v.coerceIn(KEEP_FREE_MB)) }
    var dropVideoFirst: Boolean
        get() = p.getBoolean("dropVideoFirst", false)
        set(v) = p.edit { putBoolean("dropVideoFirst", v) }
    var lowLatency: Boolean
        get() = p.getBoolean("lowLatency", false)
        set(v) = p.edit { putBoolean("lowLatency", v) }
    /** Lets sensors collect readings for a moment, so that the processor can sleep. */
    var groupReadings: Boolean
        get() = p.getBoolean("groupReadings", false)
        set(v) = p.edit { putBoolean("groupReadings", v) }
    var videoHeight: Int
        get() = p.getInt("videoHeight", 720)
        set(v) = p.edit { putInt("videoHeight", v) }
    var videoFps: Int
        get() = p.getInt("videoFps", 30)
        set(v) = p.edit { putInt("videoFps", v) }
    var videoKbps: Int
        get() = p.getInt("videoKbps", 4000)
        set(v) = p.edit { putInt("videoKbps", v) }

    fun reach(device: String) = Reach(
        p.getString("$device.host", null),
        p.getInt("$device.port", Reach.DEFAULT_PORT),
        p.getString("$device.bt", null),
        p.getBoolean("$device.ble", false),
        Reach.Use.entries.find { it.name == p.getString("$device.use", null) } ?: Reach.Use.AUTOMATIC,
    )

    fun setReach(device: String, r: Reach) = p.edit {
        putString("$device.host", r.host)
        putInt("$device.port", r.port)
        putString("$device.bt", r.bluetooth)
        putBoolean("$device.ble", r.lowEnergy)
        putString("$device.use", r.use.name)
    }

    /** Whether the user wants this device connected when the app starts. */
    fun wanted(device: String) = p.getBoolean("$device.wanted", false)
    fun setWanted(device: String, on: Boolean) = p.edit { putBoolean("$device.wanted", on) }

    fun forget(device: String) = p.edit {
        p.all.keys.filter { it.startsWith("$device.") }.forEach { remove(it) }
    }

    companion object { val KEEP_FREE_MB = 100..100_000 }
}
