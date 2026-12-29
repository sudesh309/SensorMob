package org.sensbridge.app.device

import android.Manifest.permission
import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.BluetoothSocket
import android.bluetooth.BluetoothStatusCodes
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.content.pm.PackageManager.PERMISSION_GRANTED
import android.os.Build
import android.os.ParcelUuid
import org.sensbridge.core.ByteLink
import org.sensbridge.core.LinkException
import org.sensbridge.core.LinkOpener
import org.sensbridge.core.PacketLinkIo
import org.sensbridge.core.Transport
import java.io.IOException
import java.util.UUID
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ExecutionException
import java.util.concurrent.Semaphore
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException

/*
 * Bluetooth moves bytes only. Authentication and encryption happen in the
 * core, therefore no Bluetooth pairing is asked for.
 * UUIDs and rules: edge-node/common/src/bluetooth.rs
 */
private val RFCOMM = UUID.fromString("7b1f0010-5c2e-4b6a-9d43-2f8e6a1c7d50")
private val SERVICE = UUID.fromString("7b1f0001-5c2e-4b6a-9d43-2f8e6a1c7d50")
private val TO_DEVICE = UUID.fromString("7b1f0002-5c2e-4b6a-9d43-2f8e6a1c7d50")
private val FROM_DEVICE = UUID.fromString("7b1f0003-5c2e-4b6a-9d43-2f8e6a1c7d50")
private val NOTIFY_CONFIG = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")

data class BluetoothPeer(val address: String, val name: String, val advertising: Boolean)

@SuppressLint("MissingPermission") // every entry point checks ready()
class Bluetooth(private val context: Context) {
    private val adapter = context.getSystemService(BluetoothManager::class.java)?.adapter

    val permissions: Array<String> =
        if (Build.VERSION.SDK_INT >= 31) arrayOf(permission.BLUETOOTH_CONNECT, permission.BLUETOOTH_SCAN)
        else arrayOf(permission.ACCESS_FINE_LOCATION)

    fun permitted() = permissions.all { context.checkSelfPermission(it) == PERMISSION_GRANTED }

    /** Null when Bluetooth can be used, else the reason. */
    fun problem(): String? = when {
        adapter == null -> "This phone has no Bluetooth."
        !permitted() -> "The Bluetooth permission is missing."
        !adapter.isEnabled -> "Bluetooth is switched off."
        else -> null
    }

    /** Devices known to Android, then boards advertising nearby. Blocks for [millis]. */
    fun find(millis: Long): List<BluetoothPeer> {
        problem()?.let { throw IOException(it) }
        val found = LinkedHashMap<String, BluetoothPeer>()
        adapter!!.bondedDevices.forEach { found[it.address] = BluetoothPeer(it.address, it.name ?: it.address, false) }
        val scanner = adapter.bluetoothLeScanner ?: return found.values.toList()
        var error = 0
        val cb = object : ScanCallback() {
            override fun onScanResult(type: Int, r: ScanResult) = synchronized(found) {
                found[r.device.address] = BluetoothPeer(r.device.address, r.scanRecord?.deviceName ?: r.device.address, true)
            }
            override fun onScanFailed(code: Int) { error = code }
        }
        val filter = ScanFilter.Builder().setServiceUuid(ParcelUuid(SERVICE)).build()
        scanner.startScan(listOf(filter), ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build(), cb)
        try { Thread.sleep(millis) } finally { scanner.stopScan(cb) }
        if (error != 0) throw IOException("Bluetooth search failed (code $error).")
        return synchronized(found) { found.values.sortedByDescending { it.advertising } }
    }

    fun opener(address: String, lowEnergy: Boolean): LinkOpener = object : LinkOpener {
        override fun transport() = if (lowEnergy) Transport.BLUETOOTH_LE else Transport.BLUETOOTH_CLASSIC
        override fun openBytes(): ByteLink? = if (lowEnergy) null else link { RfcommLink.open(remote(address)) }
        override fun openPackets(): PacketLinkIo? = if (lowEnergy) link { GattLink.open(context, remote(address)) } else null
    }

    private fun remote(address: String): BluetoothDevice {
        problem()?.let { throw IOException(it) }
        // A running scan slows connecting down.
        adapter!!.cancelDiscovery()
        return adapter.getRemoteDevice(address)
    }
}

/** Only [LinkException] may reach the core as an ordinary failure. */
private inline fun <T> link(f: () -> T): T = try {
    f()
} catch (e: IOException) {
    throw LinkException.Failed(e.message ?: "Bluetooth error")
} catch (e: SecurityException) {
    throw LinkException.Failed("Bluetooth permission is missing")
} catch (e: IllegalArgumentException) {
    throw LinkException.Failed("invalid Bluetooth address")
}

@SuppressLint("MissingPermission")
private class RfcommLink(private val s: BluetoothSocket) : ByteLink {
    override fun read(max: UInt): ByteArray = link {
        val b = ByteArray(max.toInt())
        val n = s.inputStream.read(b)
        if (n <= 0) ByteArray(0) else b.copyOf(n)
    }
    override fun write(data: ByteArray) = link { s.outputStream.write(data) }
    override fun disconnect() { runCatching { s.close() } }
    override fun peer(): String = s.remoteDevice.address

    companion object {
        fun open(d: BluetoothDevice): RfcommLink {
            val s = d.createInsecureRfcommSocketToServiceRecord(RFCOMM)
            try {
                s.connect()
            } catch (e: IOException) {
                runCatching { s.close() }
                throw e
            }
            return RfcommLink(s)
        }
    }
}

/** One GATT connection as a packet channel. */
@SuppressLint("MissingPermission")
internal class GattLink private constructor(private val address: String) : BluetoothGattCallback(), PacketLinkIo {
    private lateinit var gatt: BluetoothGatt
    private lateinit var tx: BluetoothGattCharacteristic
    private val ready = CompletableFuture<Unit>()
    private val incoming = ArrayBlockingQueue<ByteArray>(256)
    /** Android accepts one write at a time and reports when the next may follow. */
    private val mayWrite = Semaphore(1)
    @Volatile private var mtu = 23
    @Volatile private var closed = false

    override fun onConnectionStateChange(g: BluetoothGatt, status: Int, state: Int) {
        if (status == BluetoothGatt.GATT_SUCCESS && state == BluetoothProfile.STATE_CONNECTED) {
            g.requestConnectionPriority(BluetoothGatt.CONNECTION_PRIORITY_HIGH)
            if (!g.requestMtu(517)) fail("could not negotiate the packet size")
        } else {
            fail("disconnected (status $status)")
        }
    }

    override fun onMtuChanged(g: BluetoothGatt, mtu: Int, status: Int) {
        if (status == BluetoothGatt.GATT_SUCCESS) this.mtu = mtu
        if (!ready.isDone && !g.discoverServices()) fail("could not list services")
    }

    override fun onServicesDiscovered(g: BluetoothGatt, status: Int) {
        val s = g.getService(SERVICE)
        val rx = s?.getCharacteristic(FROM_DEVICE)
        val config = rx?.getDescriptor(NOTIFY_CONFIG)
        val out = s?.getCharacteristic(TO_DEVICE)
        if (out == null || config == null) return fail("this device does not offer SensBridge")
        tx = out
        val on = BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
        val sent = g.setCharacteristicNotification(rx, true) && if (Build.VERSION.SDK_INT >= 33) {
            g.writeDescriptor(config, on) == BluetoothStatusCodes.SUCCESS
        } else {
            @Suppress("DEPRECATION")
            config.setValue(on) && @Suppress("DEPRECATION") g.writeDescriptor(config)
        }
        if (!sent) fail("could not subscribe")
    }

    override fun onDescriptorWrite(g: BluetoothGatt, d: BluetoothGattDescriptor, status: Int) {
        if (status == BluetoothGatt.GATT_SUCCESS) ready.complete(Unit) else fail("could not subscribe (status $status)")
    }

    override fun onCharacteristicWrite(g: BluetoothGatt, c: BluetoothGattCharacteristic, status: Int) {
        if (status == BluetoothGatt.GATT_SUCCESS) mayWrite.release() else fail("write failed (status $status)")
    }

    override fun onCharacteristicChanged(g: BluetoothGatt, c: BluetoothGattCharacteristic, value: ByteArray) = received(value)

    @Deprecated("used before API 33")
    override fun onCharacteristicChanged(g: BluetoothGatt, c: BluetoothGattCharacteristic) {
        // Newer versions call both.
        if (Build.VERSION.SDK_INT < 33) @Suppress("DEPRECATION") received(c.value.copyOf())
    }

    private fun received(p: ByteArray) {
        // A lost packet would break the encrypted stream; end the link instead.
        if (p.isNotEmpty() && !incoming.offer(p)) fail("received data faster than it could be read")
    }

    private fun fail(why: String) {
        ready.completeExceptionally(IOException(why))
        disconnect()
    }

    override fun maxPacket(): UInt = (mtu - 3).coerceIn(20, 512).toUInt()

    override fun send(packet: ByteArray) = link {
        if (!mayWrite.tryAcquire(10, TimeUnit.SECONDS) || closed) throw IOException("the connection does not accept data")
        val ok = if (Build.VERSION.SDK_INT >= 33) {
            gatt.writeCharacteristic(tx, packet, BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE) == BluetoothStatusCodes.SUCCESS
        } else {
            @Suppress("DEPRECATION")
            run {
                tx.writeType = BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE
                tx.setValue(packet) && gatt.writeCharacteristic(tx)
            }
        }
        if (!ok) throw IOException("write was refused")
    }

    override fun receive(): ByteArray {
        while (true) {
            incoming.poll(250, TimeUnit.MILLISECONDS)?.let { return it }
            if (closed) return ByteArray(0)
        }
    }

    @Synchronized
    override fun disconnect() {
        if (closed) return
        closed = true
        mayWrite.release()
        if (::gatt.isInitialized) {
            gatt.disconnect()
            gatt.close()
        }
    }

    override fun peer() = address

    companion object {
        fun open(context: Context, d: BluetoothDevice): GattLink {
            val l = GattLink(d.address)
            val g = d.connectGatt(context, false, l, BluetoothDevice.TRANSPORT_LE) ?: throw IOException("Bluetooth is not ready")
            synchronized(l) {
                l.gatt = g
                if (l.closed) g.close()
            }
            try {
                l.ready.get(20, TimeUnit.SECONDS)
            } catch (e: TimeoutException) {
                l.disconnect()
                throw IOException("no answer")
            } catch (e: ExecutionException) {
                l.disconnect()
                throw IOException(e.cause?.message)
            }
            return l
        }
    }
}
