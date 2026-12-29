package org.sensbridge.app

import android.content.Context
import android.os.Build
import androidx.core.content.edit

/** How to reach a paired device. */
data class Reach(
    val host: String? = null,
    val port: Int = DEFAULT_PORT,
    val bluetooth: String? = null,
    val lowEnergy: Boolean = false,
) {
    companion object { const val DEFAULT_PORT = 47801 }
}

/** User settings. Contains no secrets. */
class Prefs(context: Context) {
    private val p = context.getSharedPreferences("settings", Context.MODE_PRIVATE)

    var phoneName: String
        get() = p.getString("name", null) ?: Build.MODEL
        set(v) = p.edit { putString("name", v.trim().take(64)) }
    var keepFreeMb: Int
        get() = p.getInt("keepFreeMb", 500)
        set(v) = p.edit { putInt("keepFreeMb", v.coerceIn(100, 100_000)) }
    var dropVideoFirst: Boolean
        get() = p.getBoolean("dropVideoFirst", false)
        set(v) = p.edit { putBoolean("dropVideoFirst", v) }
    var lowLatency: Boolean
        get() = p.getBoolean("lowLatency", false)
        set(v) = p.edit { putBoolean("lowLatency", v) }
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
    )

    fun setReach(device: String, r: Reach) = p.edit {
        putString("$device.host", r.host)
        putInt("$device.port", r.port)
        putString("$device.bt", r.bluetooth)
        putBoolean("$device.ble", r.lowEnergy)
    }

    /** Whether the user wants this device connected when the app starts. */
    fun wanted(device: String) = p.getBoolean("$device.wanted", false)
    fun setWanted(device: String, on: Boolean) = p.edit { putBoolean("$device.wanted", on) }

    fun forget(device: String) = p.edit {
        p.all.keys.filter { it.startsWith("$device.") }.forEach { remove(it) }
    }
}
