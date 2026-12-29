package org.sensbridge.app

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import org.sensbridge.core.generateIdentity
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The phone's identity key, encrypted with a key that never leaves the Android
 * Keystore. The Keystore cannot hold the identity itself: Noise needs X25519
 * operations it does not offer on all supported versions.
 */
class IdentityStore(context: Context) {
    private val file = File(context.noBackupFilesDir, "identity.bin")

    /** Throws if an existing identity cannot be read; it is never replaced silently. */
    fun loadOrCreate(): ByteArray = if (file.exists()) load() else create()

    /** All devices must be paired again afterwards. */
    fun reset() {
        file.delete()
    }

    private fun load(): ByteArray {
        val b = file.readBytes()
        require(b.size > IV + 1 && b[0] == FORMAT) { "identity file is damaged" }
        val c = Cipher.getInstance(CIPHER)
        c.init(Cipher.DECRYPT_MODE, key() ?: error("the Keystore key is gone"), GCMParameterSpec(128, b, 1, IV))
        return c.doFinal(b, 1 + IV, b.size - 1 - IV)
    }

    private fun create(): ByteArray {
        val identity = generateIdentity()
        val c = Cipher.getInstance(CIPHER)
        c.init(Cipher.ENCRYPT_MODE, key() ?: newKey())
        check(c.iv.size == IV)
        val tmp = File(file.path + ".tmp")
        tmp.outputStream().use {
            it.write(byteArrayOf(FORMAT) + c.iv + c.doFinal(identity))
            it.fd.sync()
        }
        check(tmp.renameTo(file)) { "cannot store the identity" }
        return identity
    }

    private fun key() = KeyStore.getInstance(STORE).apply { load(null) }.getKey(ALIAS, null) as SecretKey?

    private fun newKey(): SecretKey = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE).run {
        init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        generateKey()
    }

    private companion object {
        const val STORE = "AndroidKeyStore"
        const val ALIAS = "sensbridge-identity"
        const val CIPHER = "AES/GCM/NoPadding"
        const val FORMAT: Byte = 1
        const val IV = 12
    }
}
