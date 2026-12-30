package org.sensbridge.app

import android.Manifest.permission
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager.PERMISSION_GRANTED
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.util.Log
import androidx.core.app.ServiceCompat

/**
 * Keeps sensors, microphones, camera, connections and recording running while the app is in
 * the background, and says so in a notification. Holds no state of its own.
 */
class BridgeService : Service() {
    enum class Need(val label: String) {
        RECORDING("recording"), CONNECTION("connections"), SENSORS("sensors"), CAMERA("camera"), MICROPHONE("microphone"), LOCATION("location")
    }

    private var wake: PowerManager.WakeLock? = null
    private var wifi: WifiManager.WifiLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, id: Int): Int {
        if (intent?.action == STOP) {
            (application as App).bridge.stopAll()
            return START_NOT_STICKY
        }
        val needs = intent?.getStringArrayExtra(NEEDS).orEmpty().map(Need::valueOf).toSet()
        val shown = notification(needs)
        try {
            ServiceCompat.startForeground(this, 1, shown, types(needs))
        } catch (e: SecurityException) { // e.g. the camera while in the background
            Log.w(TAG, "foreground service type refused: ${e.message}")
            // Without any startForeground() Android would end the whole app.
            ServiceCompat.startForeground(this, 1, shown, ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
        }
        synchronized(Companion) {
            foreground = true
            if (current.isEmpty()) { // no longer needed before it had even started
                stopSelf()
                return START_NOT_STICKY
            }
        }
        if (wake == null) {
            // Held exactly as long as the service, which the user can stop.
            wake = getSystemService(PowerManager::class.java)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "sensbridge:active").apply { acquire() }
            val mode = if (Build.VERSION.SDK_INT >= 29) WifiManager.WIFI_MODE_FULL_LOW_LATENCY
            else @Suppress("DEPRECATION") WifiManager.WIFI_MODE_FULL_HIGH_PERF
            wifi = applicationContext.getSystemService(WifiManager::class.java).createWifiLock(mode, "sensbridge:active").apply { acquire() }
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        wake?.takeIf { it.isHeld }?.release()
        wifi?.takeIf { it.isHeld }?.release()
        synchronized(Companion) { foreground = false }
    }

    private fun types(needs: Set<Need>): Int {
        var t = ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
        fun has(p: String) = checkSelfPermission(p) == PERMISSION_GRANTED
        if (Need.LOCATION in needs && has(permission.ACCESS_FINE_LOCATION)) t = t or ServiceInfo.FOREGROUND_SERVICE_TYPE_LOCATION
        if (Need.CAMERA in needs && has(permission.CAMERA) && Build.VERSION.SDK_INT >= 30) t = t or ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA
        if (Need.MICROPHONE in needs && has(permission.RECORD_AUDIO) && Build.VERSION.SDK_INT >= 30) t = t or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
        return t
    }

    private fun notification(needs: Set<Need>): Notification {
        getSystemService(NotificationManager::class.java)
            .createNotificationChannel(NotificationChannel(CHANNEL, getString(R.string.channel_active), NotificationManager.IMPORTANCE_LOW))
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val stop = PendingIntent.getService(this, 1, Intent(this, BridgeService::class.java).setAction(STOP), PendingIntent.FLAG_IMMUTABLE)
        val text = needs.sorted().joinToString(", ") { it.label }.replaceFirstChar(Char::uppercase)
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(getString(R.string.app_name))
            .setContentText("$text active")
            .setContentIntent(open)
            .setOngoing(true)
            .addAction(Notification.Action.Builder(null, getString(R.string.stop_all), stop).build())
            .build()
    }

    companion object {
        private const val TAG = "SensBridge"
        private const val CHANNEL = "active"
        private const val STOP = "org.sensbridge.STOP"
        private const val NEEDS = "needs"
        private var current: Set<Need> = setOf()
        /** Stopping the service before it called startForeground() would end the whole app. */
        private var foreground = false

        /** Start, adjust or stop the service. Cheap when nothing changed. */
        fun update(c: Context, needs: Set<Need>): Unit = synchronized(this) {
            if (needs == current) return
            val i = Intent(c, BridgeService::class.java)
            if (needs.isEmpty()) {
                if (foreground) c.stopService(i)
                current = needs
                return
            }
            try {
                c.startForegroundService(i.putExtra(NEEDS, needs.map { it.name }.toTypedArray()))
                current = needs
            } catch (e: IllegalStateException) { // not allowed from the background; retried on the next change
                Log.w(TAG, "service start refused: ${e.message}")
            }
        }
    }
}
