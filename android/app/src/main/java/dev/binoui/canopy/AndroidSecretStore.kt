package dev.binoui.canopy

import android.content.Context
import android.os.Build
import android.provider.Settings
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.security.GeneralSecurityException
import java.security.InvalidAlgorithmParameterException
import java.security.KeyStore
import java.security.KeyStoreException
import java.security.NoSuchProviderException
import java.security.ProviderException
import java.security.UnrecoverableKeyException
import java.util.UUID
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import uniffi.canopy_android.SecretStoreException
import uniffi.canopy_android.SyncSecretStore

internal data class EncryptedVault(
    val iv: ByteArray,
    val ciphertext: ByteArray,
)

internal interface VaultCipher {
    fun encrypt(plaintext: ByteArray): EncryptedVault
    fun decrypt(iv: ByteArray, ciphertext: ByteArray): ByteArray
}

internal class KeystoreVaultCipher(
    private val keyAlias: String = KEY_ALIAS,
) : VaultCipher {
    override fun encrypt(plaintext: ByteArray): EncryptedVault = mapCryptoErrors {
        val key = loadOrCreateKey()
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key)
        val iv = cipher.iv
        if (iv == null || iv.size != GCM_IV_BYTES) {
            throw SecretStoreException.Failed("Android Keystore returned an invalid GCM IV.")
        }
        EncryptedVault(iv = iv, ciphertext = cipher.doFinal(plaintext))
    }

    override fun decrypt(iv: ByteArray, ciphertext: ByteArray): ByteArray = mapCryptoErrors {
        val key = loadKey()
            ?: throw SecretStoreException.Unavailable("Android Keystore key is missing.")
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(GCM_TAG_BITS, iv))
        cipher.doFinal(ciphertext)
    }

    private fun loadKeyStore(): KeyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }

    private fun loadKey(): SecretKey? {
        val keyStore = loadKeyStore()
        val entry = keyStore.getEntry(keyAlias, null) as? KeyStore.SecretKeyEntry ?: return null
        return entry.secretKey
    }

    private fun loadOrCreateKey(): SecretKey {
        loadKey()?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        val spec = KeyGenParameterSpec.Builder(
            keyAlias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(AES_KEY_BITS)
            .setRandomizedEncryptionRequired(true)
            .build()
        generator.init(spec)
        return generator.generateKey()
    }

    private inline fun <T> mapCryptoErrors(block: () -> T): T = try {
        block()
    } catch (error: SecretStoreException) {
        throw error
    } catch (error: KeyPermanentlyInvalidatedException) {
        throw SecretStoreException.Unavailable(error.message ?: "Android Keystore key was invalidated.")
    } catch (error: UnrecoverableKeyException) {
        throw SecretStoreException.Unavailable(error.message ?: "Android Keystore key could not be recovered.")
    } catch (error: KeyStoreException) {
        throw SecretStoreException.Unavailable(error.message ?: "Android Keystore is unavailable.")
    } catch (error: NoSuchProviderException) {
        throw SecretStoreException.Unavailable(error.message ?: "Android Keystore provider is unavailable.")
    } catch (error: ProviderException) {
        throw SecretStoreException.Unavailable(error.message ?: "Android Keystore provider failed.")
    } catch (error: InvalidAlgorithmParameterException) {
        throw SecretStoreException.Unavailable(error.message ?: "Android Keystore could not configure AES-GCM.")
    } catch (error: AEADBadTagException) {
        throw SecretStoreException.Failed("Sync vault failed authentication and could not be decrypted.")
    } catch (error: GeneralSecurityException) {
        throw SecretStoreException.Failed(error.message ?: "Sync vault encryption failed.")
    }

    private companion object {
        const val ANDROID_KEYSTORE = "AndroidKeyStore"
        const val KEY_ALIAS = "canopy_sync_vault_v1"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val AES_KEY_BITS = 256
        const val GCM_IV_BYTES = 12
        const val GCM_TAG_BITS = 128
    }
}

internal class AndroidSecretStore(
    private val filesDir: File,
    private val cipher: VaultCipher = KeystoreVaultCipher(),
) : SyncSecretStore {
    private val lock = Any()
    private val vaultFile = File(filesDir, VAULT_FILE_NAME)
    private val tempFile = File(filesDir, "$VAULT_FILE_NAME.tmp")

    override fun load(): ByteArray? = synchronized(lock) {
        if (!vaultFile.exists()) return null
        val encoded = try {
            vaultFile.readBytes()
        } catch (error: IOException) {
            throw SecretStoreException.Failed("Could not read sync vault: ${error.message}")
        }
        val (iv, ciphertext) = decodeEnvelope(encoded)
        cipher.decrypt(iv, ciphertext)
    }

    override fun save(blob: ByteArray) = synchronized(lock) {
        val encrypted = cipher.encrypt(blob)
        val encoded = encodeEnvelope(encrypted)
        try {
            if (!filesDir.exists() && !filesDir.mkdirs()) {
                throw IOException("Could not create vault directory")
            }
            FileOutputStream(tempFile).use { stream ->
                stream.write(encoded)
                stream.fd.sync()
            }
            if (!tempFile.renameTo(vaultFile)) {
                if (vaultFile.exists() && !vaultFile.delete()) {
                    throw IOException("Could not replace existing sync vault")
                }
                if (!tempFile.renameTo(vaultFile)) {
                    throw IOException("Could not move sync vault into place")
                }
            }
        } catch (error: IOException) {
            tempFile.delete()
            throw SecretStoreException.Failed("Could not save sync vault: ${error.message}")
        }
    }

    override fun clear() = synchronized(lock) {
        tempFile.delete()
        if (vaultFile.exists() && !vaultFile.delete()) {
            throw SecretStoreException.Failed("Could not remove sync vault.")
        }
    }

    private fun encodeEnvelope(encrypted: EncryptedVault): ByteArray {
        val iv = encrypted.iv
        val ciphertext = encrypted.ciphertext
        if (iv.isEmpty() || iv.size > MAX_IV_BYTES) {
            throw SecretStoreException.Failed("Invalid sync vault IV length: ${iv.size}")
        }
        val out = ByteArray(2 + iv.size + ciphertext.size)
        out[0] = ENVELOPE_VERSION
        out[1] = iv.size.toByte()
        iv.copyInto(out, destinationOffset = 2)
        ciphertext.copyInto(out, destinationOffset = 2 + iv.size)
        return out
    }

    private fun decodeEnvelope(bytes: ByteArray): Pair<ByteArray, ByteArray> {
        if (bytes.size < 2) {
            throw SecretStoreException.Failed("Sync vault file is truncated.")
        }
        val version = bytes[0]
        if (version != ENVELOPE_VERSION) {
            throw SecretStoreException.Failed("Unsupported sync vault version: $version")
        }
        val ivLen = bytes[1].toInt() and 0xFF
        if (ivLen != EXPECTED_IV_BYTES || bytes.size < 2 + ivLen + MIN_GCM_TAG_BYTES) {
            throw SecretStoreException.Failed("Sync vault file is corrupt.")
        }
        val iv = bytes.copyOfRange(2, 2 + ivLen)
        val ciphertext = bytes.copyOfRange(2 + ivLen, bytes.size)
        return iv to ciphertext
    }

    internal companion object {
        const val VAULT_FILE_NAME = "sync-vault.enc"
        private const val ENVELOPE_VERSION: Byte = 1
        private const val EXPECTED_IV_BYTES = 12
        private const val MAX_IV_BYTES = 255
        private const val MIN_GCM_TAG_BYTES = 16
    }
}

internal fun resolveAndroidDeviceName(model: String? = Build.MODEL): String =
    model?.trim()?.takeIf { it.isNotEmpty() } ?: "Android phone"

internal fun resolveAndroidInstallationId(context: Context): String? {
    val androidId = runCatching {
        Settings.Secure.getString(context.contentResolver, Settings.Secure.ANDROID_ID)
    }.getOrNull()?.trim()?.takeIf { it.isNotEmpty() }
    if (androidId != null) return androidId

    val fallbackFile = File(context.noBackupFilesDir, "sync-installation-id")
    runCatching {
        if (fallbackFile.exists()) {
            fallbackFile.readText().trim().takeIf { it.isNotEmpty() }?.let { return it }
        }
        val generated = UUID.randomUUID().toString()
        fallbackFile.parentFile?.mkdirs()
        fallbackFile.writeText(generated)
        return generated
    }
    return null
}
