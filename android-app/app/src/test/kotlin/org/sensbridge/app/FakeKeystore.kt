package org.sensbridge.app

import android.security.keystore.KeyGenParameterSpec
import java.io.InputStream
import java.io.OutputStream
import java.security.Key
import java.security.KeyStoreSpi
import java.security.Provider
import java.security.SecureRandom
import java.security.Security
import java.security.cert.Certificate
import java.security.spec.AlgorithmParameterSpec
import java.util.Collections
import java.util.Date
import javax.crypto.KeyGenerator
import javax.crypto.KeyGeneratorSpi
import javax.crypto.SecretKey

/** Robolectric has no Android Keystore. Keeps keys in memory; for tests only. */
object FakeKeystore {
    val keys = HashMap<String, Key>()

    fun install() {
        if (Security.getProvider("AndroidKeyStore") == null) Security.addProvider(object : Provider("AndroidKeyStore", 1.0, "test") {
            init {
                put("KeyStore.AndroidKeyStore", Store::class.java.name)
                put("KeyGenerator.AES", Generator::class.java.name)
            }
        })
    }

    class Generator : KeyGeneratorSpi() {
        private lateinit var alias: String
        override fun engineInit(r: SecureRandom?) = Unit
        override fun engineInit(size: Int, r: SecureRandom?) = Unit
        override fun engineInit(p: AlgorithmParameterSpec?, r: SecureRandom?) { alias = (p as KeyGenParameterSpec).keystoreAlias }
        override fun engineGenerateKey(): SecretKey =
            KeyGenerator.getInstance("AES", "SunJCE").run { init(256); generateKey() }.also { keys[alias] = it }
    }

    class Store : KeyStoreSpi() {
        override fun engineGetKey(a: String, p: CharArray?): Key? = keys[a]
        override fun engineLoad(s: InputStream?, p: CharArray?) = Unit
        override fun engineContainsAlias(a: String) = a in keys
        override fun engineIsKeyEntry(a: String) = a in keys
        override fun engineSize() = keys.size
        override fun engineAliases() = Collections.enumeration(keys.keys)
        override fun engineDeleteEntry(a: String) { keys.remove(a) }
        override fun engineGetCertificateChain(a: String): Array<Certificate>? = null
        override fun engineGetCertificate(a: String): Certificate? = null
        override fun engineGetCreationDate(a: String): Date? = null
        override fun engineSetKeyEntry(a: String, k: Key, p: CharArray?, c: Array<Certificate>?) { keys[a] = k }
        override fun engineSetKeyEntry(a: String, k: ByteArray, c: Array<Certificate>?) = throw UnsupportedOperationException()
        override fun engineSetCertificateEntry(a: String, c: Certificate) = throw UnsupportedOperationException()
        override fun engineIsCertificateEntry(a: String) = false
        override fun engineGetCertificateAlias(c: Certificate): String? = null
        override fun engineStore(s: OutputStream?, p: CharArray?) = Unit
    }
}
