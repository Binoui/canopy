package dev.binoui.canopy

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.security.keystore.UserNotAuthenticatedException
import android.util.AtomicFile
import java.io.File
import java.io.IOException
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import uniffi.canopy_android.PlatformSecrets
import uniffi.canopy_android.SecretFailure

internal interface WrappingKeyStore {
    fun getExisting(alias: String): SecretKey?
    fun getOrCreate(alias: String): SecretKey
    fun delete(alias: String)
}

internal interface SecretFileIO {
    fun read(file: File): ByteArray?
    fun write(file: File, bytes: ByteArray)
    fun delete(file: File)
}

private class SystemAndroidKeyStore : WrappingKeyStore {
    override fun getExisting(alias: String): SecretKey? {
        val store = loadStore()
        if (!store.containsAlias(alias)) return null
        return store.getKey(alias, null) as? SecretKey
            ?: throw SecretFailure.Failed("Keystore entry $alias is not a secret key.")
    }

    override fun getOrCreate(alias: String): SecretKey {
        getExisting(alias)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        val spec = KeyGenParameterSpec.Builder(
            alias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setRandomizedEncryptionRequired(true)
            .build()
        generator.init(spec)
        return generator.generateKey()
    }

    override fun delete(alias: String) {
        val store = loadStore()
        if (store.containsAlias(alias)) {
            store.deleteEntry(alias)
        }
    }

    private fun loadStore(): KeyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }

    private companion object {
        const val ANDROID_KEYSTORE = "AndroidKeyStore"
    }
}

private object AtomicSecretFileIO : SecretFileIO {
    override fun read(file: File): ByteArray? {
        if (!file.exists()) return null
        return AtomicFile(file).readFully()
    }

    override fun write(file: File, bytes: ByteArray) {
        file.parentFile?.mkdirs()
        val atomic = AtomicFile(file)
        val stream = atomic.startWrite()
        try {
            stream.write(bytes)
            atomic.finishWrite(stream)
        } catch (error: IOException) {
            atomic.failWrite(stream)
            throw error
        }
    }

    override fun delete(file: File) {
        AtomicFile(file).delete()
    }
}

internal class AndroidVaultKeyStore internal constructor(
    private val secretsDir: File,
    private val keys: WrappingKeyStore,
    private val files: SecretFileIO,
    private val aliasPrefix: String = DEFAULT_SECRET_PREFIX,
) : PlatformSecrets {
    constructor(context: Context, storage: ProfileStorage) : this(
        secretsDir = storage.secrets(context.noBackupFilesDir),
        aliasPrefix = storage.secretPrefix,
        keys = SystemAndroidKeyStore(),
        files = AtomicSecretFileIO,
    )

    private val lock = Any()

    override fun load(name: String): ByteArray? = synchronized(lock) {
        validateSecretName(name)
        val raw = try {
            files.read(fileFor(name))
        } catch (error: IOException) {
            throw SecretFailure.Failed("Could not read wrapped secret: ${error.message}")
        } ?: return null

        if (raw.size < MIN_ENVELOPE_BYTES || raw[0] != ENVELOPE_VERSION) {
            throw SecretFailure.Failed("Wrapped secret envelope for $name is corrupt.")
        }

        val key = try {
            keys.getExisting(aliasFor(name))
        } catch (error: SecretFailure) {
            throw error
        } catch (error: UserNotAuthenticatedException) {
            throw SecretFailure.Unavailable("Keystore is locked: ${error.message}")
        } catch (error: GeneralSecurityException) {
            throw SecretFailure.Failed("Could not open keystore key: ${error.message}")
        } ?: throw SecretFailure.Failed("Keystore key missing for existing secret $name.")

        try {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            val spec = GCMParameterSpec(TAG_BITS, raw, 1, IV_BYTES)
            cipher.init(Cipher.DECRYPT_MODE, key, spec)
            cipher.updateAAD(aadFor(name))
            cipher.doFinal(raw, 1 + IV_BYTES, raw.size - 1 - IV_BYTES)
        } catch (error: UserNotAuthenticatedException) {
            throw SecretFailure.Unavailable("Keystore is locked: ${error.message}")
        } catch (error: GeneralSecurityException) {
            throw SecretFailure.Failed("Could not unwrap secret $name: ${error.message}")
        }
    }

    override fun save(name: String, blob: ByteArray) = synchronized(lock) {
        validateSecretName(name)
        val key = try {
            keys.getOrCreate(aliasFor(name))
        } catch (error: SecretFailure) {
            throw error
        } catch (error: UserNotAuthenticatedException) {
            throw SecretFailure.Unavailable("Keystore is locked: ${error.message}")
        } catch (error: GeneralSecurityException) {
            throw SecretFailure.Failed("Could not prepare keystore key: ${error.message}")
        }

        val envelope = try {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.ENCRYPT_MODE, key)
            cipher.updateAAD(aadFor(name))
            val ciphertext = cipher.doFinal(blob)
            val iv = cipher.iv
            if (iv == null || iv.size != IV_BYTES) {
                throw SecretFailure.Failed("Unexpected GCM IV length: ${iv?.size ?: 0}.")
            }
            ByteArray(1 + IV_BYTES + ciphertext.size).apply {
                this[0] = ENVELOPE_VERSION
                System.arraycopy(iv, 0, this, 1, IV_BYTES)
                System.arraycopy(ciphertext, 0, this, 1 + IV_BYTES, ciphertext.size)
            }
        } catch (error: SecretFailure) {
            throw error
        } catch (error: UserNotAuthenticatedException) {
            throw SecretFailure.Unavailable("Keystore is locked: ${error.message}")
        } catch (error: GeneralSecurityException) {
            throw SecretFailure.Failed("Could not wrap secret $name: ${error.message}")
        }

        try {
            files.write(fileFor(name), envelope)
        } catch (error: IOException) {
            throw SecretFailure.Failed("Could not persist wrapped secret: ${error.message}")
        }
    }

    override fun clear(name: String) = synchronized(lock) {
        validateSecretName(name)
        try {
            files.delete(fileFor(name))
        } catch (error: IOException) {
            throw SecretFailure.Failed("Could not delete wrapped secret: ${error.message}")
        }
        try {
            keys.delete(aliasFor(name))
        } catch (error: GeneralSecurityException) {
            throw SecretFailure.Failed("Could not delete keystore key: ${error.message}")
        }
    }

    private fun fileFor(name: String): File = File(secretsDir, "$name.wrapped")

    private fun aliasFor(name: String): String = "$aliasPrefix$name"

    private companion object {
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val AAD_DOMAIN = "canopy-secrets-v1"
        const val ENVELOPE_VERSION: Byte = 1
        const val IV_BYTES = 12
        const val TAG_BYTES = 16
        const val TAG_BITS = TAG_BYTES * 8
        const val MIN_ENVELOPE_BYTES = 1 + IV_BYTES + TAG_BYTES

        fun aadFor(name: String): ByteArray = "$AAD_DOMAIN\u0000$name".toByteArray(Charsets.UTF_8)

        fun validateSecretName(name: String) {
            if (name.isEmpty() || !name.all { it.isLetterOrDigit() || it in "._-" }) {
                throw SecretFailure.Failed("Invalid secret slot name.")
            }
        }
    }
}
