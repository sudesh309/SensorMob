package org.sensbridge.app.device

import android.Manifest.permission.ACCESS_FINE_LOCATION
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager.PERMISSION_GRANTED
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import org.sensbridge.core.Acquisition
import org.sensbridge.core.ClockSource
import org.sensbridge.core.SensorControlException
import org.sensbridge.core.SensorInfo
import org.sensbridge.core.SensorState
import org.sensbridge.core.SensorType
import org.sensbridge.core.ValueType
import kotlin.math.abs

/** Name, unit and channels of a sensor type whose values Android documents. */
internal data class Layout(val kind: SensorType, val unit: String, val channels: List<String>)

private val XYZ = listOf("x", "y", "z")
private val XYZ_BIAS = XYZ + listOf("bias x", "bias y", "bias z")
private val VALUE = listOf("value")

internal fun layoutOf(type: Int): Layout? = when (type) {
    Sensor.TYPE_ACCELEROMETER -> Layout(SensorType.Accelerometer, "m/s^2", XYZ)
    Sensor.TYPE_GYROSCOPE -> Layout(SensorType.Gyroscope, "rad/s", XYZ)
    Sensor.TYPE_MAGNETIC_FIELD -> Layout(SensorType.Magnetometer, "uT", XYZ)
    Sensor.TYPE_ROTATION_VECTOR -> Layout(SensorType.RotationVector, "", XYZ + listOf("w", "heading accuracy"))
    Sensor.TYPE_GAME_ROTATION_VECTOR -> Layout(SensorType.Other("game_rotation_vector"), "", XYZ + "w")
    Sensor.TYPE_GEOMAGNETIC_ROTATION_VECTOR ->
        Layout(SensorType.Other("geomagnetic_rotation_vector"), "", XYZ + listOf("w", "heading accuracy"))
    Sensor.TYPE_LINEAR_ACCELERATION -> Layout(SensorType.LinearAcceleration, "m/s^2", XYZ)
    Sensor.TYPE_GRAVITY -> Layout(SensorType.Gravity, "m/s^2", XYZ)
    Sensor.TYPE_ACCELEROMETER_UNCALIBRATED -> Layout(SensorType.Other("accelerometer_uncalibrated"), "m/s^2", XYZ_BIAS)
    Sensor.TYPE_GYROSCOPE_UNCALIBRATED -> Layout(SensorType.Other("gyroscope_uncalibrated"), "rad/s", XYZ_BIAS)
    Sensor.TYPE_MAGNETIC_FIELD_UNCALIBRATED -> Layout(SensorType.Other("magnetometer_uncalibrated"), "uT", XYZ_BIAS)
    Sensor.TYPE_PRESSURE -> Layout(SensorType.Pressure, "hPa", VALUE)
    Sensor.TYPE_LIGHT -> Layout(SensorType.AmbientLight, "lx", VALUE)
    Sensor.TYPE_PROXIMITY -> Layout(SensorType.Proximity, "cm", VALUE)
    Sensor.TYPE_AMBIENT_TEMPERATURE -> Layout(SensorType.Temperature, "degC", VALUE)
    Sensor.TYPE_RELATIVE_HUMIDITY -> Layout(SensorType.Humidity, "%", VALUE)
    Sensor.TYPE_HINGE_ANGLE -> Layout(SensorType.Other("hinge_angle"), "deg", VALUE)
    else -> null
}

/** Stable across restarts: the n-th sensor of a type. */
internal fun sensorId(type: Int, n: Int): UInt = (type.toUInt() shl 4) or n.toUInt()

/** Where readings go. */
interface SensorSink {
    fun f32(sensor: UInt, timestampNs: Long, accuracy: Int, values: FloatArray)
    fun f64(sensor: UInt, timestampNs: Long, accuracy: Int, values: DoubleArray)
    fun state(sensor: UInt, state: SensorState, error: String?)
}

/** Everything `SensorManager` offers, plus location. Runs a sensor only while asked to. */
class PhoneSensors(private val context: Context, private val sink: SensorSink) {
    /** How long sensors with their own memory may hold back readings. */
    @Volatile var maxReportLatencyUs = 0
    private val manager = context.getSystemService(SensorManager::class.java)
    private val locations = context.getSystemService(LocationManager::class.java)
    private val thread = HandlerThread("sensors").apply { start() }
    private val handler = Handler(thread.looper)
    private val sensors = LinkedHashMap<UInt, Sensor>()
    private val active = HashMap<UInt, Pair<SensorEventListener, Double>>()
    private var locationListener: LocationListener? = null

    /** Lists sensors without starting any. */
    fun describe(): List<SensorInfo> {
        val out = mutableListOf<SensorInfo>()
        val all = manager.getSensorList(Sensor.TYPE_ALL)
        // Most sensors exist twice; the waking variant only costs battery here.
        val seen = HashMap<Int, Int>()
        for (s in all.filter { !it.isWakeUpSensor || all.none { o -> !o.isWakeUpSensor && o.type == it.type && o.name == it.name } }) {
            val n = seen.merge(s.type, 1, Int::plus)!! - 1
            if (n > 15 || s.type !in 1..0x3ffffff) continue
            val id = sensorId(s.type, n)
            val layout = layoutOf(s.type)
            val problem = when {
                s.reportingMode == Sensor.REPORTING_MODE_ONE_SHOT -> "delivers single events, not a stream"
                layout == null -> "its values are not documented, or need a permission this app does not request"
                else -> null
            }
            if (problem == null) sensors[id] = s
            out += info(id, s, layout, problem)
        }
        if (context.packageManager.hasSystemFeature("android.hardware.location")) out += locationInfo()
        return out
    }

    private fun info(id: UInt, s: Sensor, layout: Layout?, problem: String?): SensorInfo {
        val streaming = s.reportingMode == Sensor.REPORTING_MODE_CONTINUOUS
        fun hz(us: Int) = if (streaming && us > 0) 1e6 / us else null
        return SensorInfo(
            id = id,
            kind = layout?.kind ?: SensorType.Other(s.stringType.takeLast(64).ifEmpty { "type ${s.type}" }),
            name = s.name.filterNot(Char::isISOControl).take(100).ifBlank { "Sensor ${s.type}" },
            vendor = s.vendor.filterNot(Char::isISOControl).take(100).ifBlank { null },
            version = s.version.takeIf { it >= 0 }?.toUInt(),
            unit = layout?.unit ?: "",
            valueType = ValueType.F32,
            channels = layout?.channels ?: VALUE,
            // SensorManager reports only the largest magnitude, not a lower bound.
            rangeMin = null,
            rangeMax = s.maximumRange.toDouble().takeIf { it.isFinite() && it > 0 },
            resolution = s.resolution.toDouble().takeIf { it.isFinite() && it > 0 },
            powerMa = s.power.toDouble().takeIf { it.isFinite() && it >= 0 },
            minRateHz = hz(s.maxDelay),
            maxRateHz = hz(s.minDelay),
            discreteRatesHz = listOf(),
            currentRateHz = null,
            method = Acquisition.ANDROID_SENSOR_MANAGER,
            clock = ClockSource.ANDROID_ELAPSED_REALTIME,
            state = if (problem == null) SensorState.AVAILABLE else SensorState.UNSUPPORTED,
            error = problem,
            simulated = false,
        )
    }

    private fun locationInfo() = SensorInfo(
        LOCATION, SensorType.Location, "Location", null, null, "", ValueType.F64,
        listOf("latitude deg", "longitude deg", "altitude m", "accuracy m", "speed m/s"),
        null, null, null, null, 0.1, 1.0, listOf(), null, Acquisition.ANDROID_LOCATION,
        ClockSource.ANDROID_ELAPSED_REALTIME, SensorState.AVAILABLE, null, false,
    )

    /**
     * Start, re-rate or stop (null). Returns the requested rate, since Android
     * does not report the real one, or 0 for sensors that report changes only.
     */
    fun demand(id: UInt, rateHz: Double?): Double = synchronized(active) {
        if (id == LOCATION) return demandLocation(rateHz)
        active.remove(id)?.let { manager.unregisterListener(it.first) }
        if (rateHz == null) return 0.0
        val s = sensors[id] ?: throw SensorControlException.Failed("unknown sensor")
        val listener = Listener(id, layoutOf(s.type)!!.channels.size)
        val period = (1e6 / rateHz).toLong().coerceIn(1, 3_600_000_000 / 2).toInt()
        val ok = try {
            manager.registerListener(listener, s, period, if (s.fifoMaxEventCount > 0) maxReportLatencyUs else 0, handler)
        } catch (e: SecurityException) {
            throw SensorControlException.Failed("not permitted: ${e.message}")
        }
        if (!ok) throw SensorControlException.Failed("Android refused to start the sensor")
        active[id] = listener to rateHz
        if (s.reportingMode == Sensor.REPORTING_MODE_CONTINUOUS) rateHz else 0.0
    }

    /** Register running sensors again so that changed settings apply. */
    fun restart() = synchronized(active) {
        active.toMap().forEach { (id, v) ->
            try {
                demand(id, v.second)
            } catch (e: SensorControlException) {
                sink.state(id, SensorState.FAULTED, e.message)
            }
        }
    }

    private inner class Listener(private val id: UInt, private val channels: Int) : SensorEventListener {
        private var checked = false

        override fun onSensorChanged(e: SensorEvent) {
            if (!checked) {
                checked = true
                // Some devices violate the documented time base. Say so; do not "fix" it.
                if (abs(SystemClock.elapsedRealtimeNanos() - e.timestamp) > 10_000_000_000) {
                    sink.state(id, SensorState.ACTIVE, "timestamps do not follow the system clock")
                }
            }
            if (e.values.size < channels) {
                sink.state(id, SensorState.FAULTED, "delivers ${e.values.size} instead of $channels values")
                return
            }
            sink.f32(id, e.timestamp, e.accuracy, e.values.copyOf(channels))
        }

        override fun onAccuracyChanged(s: Sensor, accuracy: Int) = Unit
    }

    @SuppressLint("MissingPermission") // checked first
    private fun demandLocation(rateHz: Double?): Double {
        locationListener?.let(locations::removeUpdates)
        locationListener = null
        if (rateHz == null) return 0.0
        if (context.checkSelfPermission(ACCESS_FINE_LOCATION) != PERMISSION_GRANTED) {
            throw SensorControlException.Failed("location permission is missing")
        }
        val provider = LocationManager.GPS_PROVIDER
        if (provider !in locations.allProviders) throw SensorControlException.Failed("no GPS receiver")
        val l = object : LocationListener {
            override fun onLocationChanged(l: Location) = sink.f64(
                LOCATION, l.elapsedRealtimeNanos, UNKNOWN_ACCURACY,
                doubleArrayOf(
                    l.latitude, l.longitude,
                    if (l.hasAltitude()) l.altitude else Double.NaN,
                    if (l.hasAccuracy()) l.accuracy.toDouble() else Double.NaN,
                    if (l.hasSpeed()) l.speed.toDouble() else Double.NaN,
                ),
            )
            override fun onProviderEnabled(p: String) = sink.state(LOCATION, SensorState.ACTIVE, null)
            override fun onProviderDisabled(p: String) =
                sink.state(LOCATION, SensorState.TEMPORARILY_UNAVAILABLE, "location is switched off")
            @Deprecated("required before API 30")
            override fun onStatusChanged(p: String?, status: Int, extras: Bundle?) = Unit
        }
        locations.requestLocationUpdates(provider, (1000 / rateHz).toLong(), 0f, l, thread.looper)
        locationListener = l
        return rateHz
    }

    companion object {
        val LOCATION: UInt = 0x7f000001u
        /** `ACCURACY_UNKNOWN` of the protocol. */
        const val UNKNOWN_ACCURACY = -128
    }
}
