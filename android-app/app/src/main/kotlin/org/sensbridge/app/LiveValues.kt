package org.sensbridge.app

import org.sensbridge.core.SampleBlock
import java.util.concurrent.ConcurrentHashMap

/** The most recent readings of one stream, for display only. */
class Series(private val capacity: Int = 600) {
    private val times = LongArray(capacity)
    private val values = arrayOfNulls<DoubleArray>(capacity)
    private var count = 0L

    @Synchronized
    fun add(t: Long, v: DoubleArray) {
        val i = (count % capacity).toInt()
        times[i] = t
        values[i] = v
        count++
    }

    data class Snapshot(val times: LongArray, val values: List<DoubleArray>, val rateHz: Double?) {
        val last get() = values.lastOrNull()
    }

    @Synchronized
    fun snapshot(): Snapshot {
        val n = minOf(count, capacity.toLong()).toInt()
        val at = { k: Int -> ((count - n + k) % capacity).toInt() }
        val t = LongArray(n) { times[at(it)] }
        val span = if (n >= 2) t[n - 1] - t[0] else 0
        return Snapshot(t, List(n) { values[at(it)]!! }, if (span > 0) (n - 1) * 1e9 / span else null)
    }
}

class LiveValues {
    private val all = ConcurrentHashMap<Pair<String, UInt>, Series>()

    fun series(device: String, stream: UInt): Series = all.getOrPut(device to stream) { Series() }

    fun add(device: String, stream: UInt, t: Long, v: DoubleArray) = series(device, stream).add(t, v)

    fun add(device: String, stream: UInt, b: SampleBlock) {
        val s = series(device, stream)
        val n = b.channels.toInt()
        b.timestampsNs.forEachIndexed { i, t -> s.add(t.toLong(), DoubleArray(n) { b.values[i * n + it] }) }
    }

    fun clear(device: String, stream: UInt) { all.remove(device to stream) }

    companion object { const val OWN = "own" }
}
