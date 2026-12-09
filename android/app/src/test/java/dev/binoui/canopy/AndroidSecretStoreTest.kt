package dev.binoui.canopy

import java.io.File
import java.nio.file.Files
import java.security.SecureRandom
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import uniffi.canopy_android.SecretStoreException

class AndroidSecretStoreTest {
    private lateinit var tempDir: File

    @Before
    fun setUp() {
        tempDir = Files.createTempDirectory("canopy-vault-test").toFile()
    }

    @After
    fun tearDown() {
        tempDir.deleteRecursively()
    }

    private class JcaAesGcmCipher(
        private val key: SecretKey = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey(),
        private val random: SecureRandom = SecureRandom(),
    ) : VaultCipher {
        override fun encrypt(plaintext: ByteArray): EncryptedVault {
            val iv = ByteArray(12).also(random::nextBytes)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.ENCRYPT_MODE, key, GCMParameterSpec(128, iv))
            return EncryptedVault(iv = iv, ciphertext = cipher.doFinal(plaintext))
        }

        override fun decrypt(iv: ByteArray, ciphertext: ByteArray): ByteArray = try {
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, iv))
            cipher.doFinal(ciphertext)
        } catch (_: AEADBadTagException) {
            throw SecretStoreException.Failed("Sync vault failed authentication.")
        }
    }

    @Test
    fun roundTripsEncryptedVaultAndClearsCleanly() {
        val store = AndroidSecretStore(tempDir, JcaAesGcmCipher())
        assertNull(store.load())

        val secret = "vault-blob-contents-12345".encodeToByteArray()
        store.save(secret)

        val vaultFile = File(tempDir, AndroidSecretStore.VAULT_FILE_NAME)
        assertTrue(vaultFile.exists())
        val rawFirst = vaultFile.readBytes()
        assertFalse(rawFirst.decodeToString().contains("vault-blob-contents"))
        assertArrayEquals(secret, store.load())

        store.save(secret)
        val rawSecond = vaultFile.readBytes()
        assertFalse("Fresh random IV changes ciphertext", rawFirst.contentEquals(rawSecond))
        assertArrayEquals(secret, store.load())

        store.clear()
        assertFalse(vaultFile.exists())
        assertNull(store.load())
        store.clear()
    }

    @Test
    fun tamperedOrTruncatedVaultThrowsFailed() {
        val store = AndroidSecretStore(tempDir, JcaAesGcmCipher())
        store.save("super-secret-key".encodeToByteArray())
        val vaultFile = File(tempDir, AndroidSecretStore.VAULT_FILE_NAME)

        val bytes = vaultFile.readBytes()
        bytes[bytes.lastIndex] = (bytes[bytes.lastIndex].toInt() xor 0xFF).toByte()
        vaultFile.writeBytes(bytes)
        try {
            store.load()
            fail("Expected SecretStoreException.Failed on tampered ciphertext")
        } catch (_: SecretStoreException.Failed) {
        }

        vaultFile.writeBytes(byteArrayOf(99, 12, 0))
        try {
            store.load()
            fail("Expected SecretStoreException.Failed on unsupported version")
        } catch (_: SecretStoreException.Failed) {
        }
    }

    @Test
    fun unavailableCipherMapsToUnavailableAndPreservesExistingVault() {
        val goodCipher = JcaAesGcmCipher()
        val store = AndroidSecretStore(tempDir, goodCipher)
        val original = "existing-vault".encodeToByteArray()
        store.save(original)

        val unavailableCipher = object : VaultCipher {
            override fun encrypt(plaintext: ByteArray): EncryptedVault {
                throw SecretStoreException.Unavailable("Keystore locked")
            }

            override fun decrypt(iv: ByteArray, ciphertext: ByteArray): ByteArray {
                throw SecretStoreException.Unavailable("Keystore locked")
            }
        }
        val lockedStore = AndroidSecretStore(tempDir, unavailableCipher)
        try {
            lockedStore.load()
            fail("Expected Unavailable")
        } catch (err: SecretStoreException.Unavailable) {
            assertEquals("Keystore locked", err.reason)
        }
        try {
            lockedStore.save("replacement".encodeToByteArray())
            fail("Expected Unavailable")
        } catch (err: SecretStoreException.Unavailable) {
            assertEquals("Keystore locked", err.reason)
        }

        assertArrayEquals(original, store.load())
        assertFalse(File(tempDir, "${AndroidSecretStore.VAULT_FILE_NAME}.tmp").exists())
    }

    @Test
    fun resolveDeviceNameFallsBackWhenBlank() {
        assertEquals("Pixel 8", resolveAndroidDeviceName("  Pixel 8  "))
        assertEquals("Android phone", resolveAndroidDeviceName("   "))
        assertEquals("Android phone", resolveAndroidDeviceName(null))
    }
}
