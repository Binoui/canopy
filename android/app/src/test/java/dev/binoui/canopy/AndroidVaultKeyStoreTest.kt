package dev.binoui.canopy

import java.io.File
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import uniffi.canopy_android.LocalProfile
import uniffi.canopy_android.SecretFailure

class AndroidVaultKeyStoreTest {
    @get:Rule
    val tempFolder = TemporaryFolder()

    private class MemoryKeyStore : WrappingKeyStore {
        val entries = mutableMapOf<String, SecretKey>()
        var createCount = 0

        override fun getExisting(alias: String): SecretKey? = entries[alias]

        override fun getOrCreate(alias: String): SecretKey = entries.getOrPut(alias) {
            createCount++
            KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()
        }

        override fun delete(alias: String) {
            entries.remove(alias)
        }
    }

    private object PlainFileIO : SecretFileIO {
        override fun read(file: File): ByteArray? = if (file.exists()) file.readBytes() else null

        override fun write(file: File, bytes: ByteArray) {
            file.parentFile?.mkdirs()
            file.writeBytes(bytes)
        }

        override fun delete(file: File) {
            file.delete()
        }
    }

    @Test
    fun clearingOneProfilesLoginSlotPreservesTheOtherProfilesKeyAndFile() {
        val keys = MemoryKeyStore()
        fun store(id: String): AndroidVaultKeyStore {
            val storage = ProfileStorage(LocalProfile(id, "User", 0u, tempFolder.root.path))
            return AndroidVaultKeyStore(storage.secrets(tempFolder.root), keys, PlainFileIO, storage.secretPrefix)
        }
        val personal = store("default")
        val work = store("01ARZ3NDEKTSV4RRFFQ69G5FAV")
        personal.save("logins", byteArrayOf(1))
        assertNull(work.load("logins"))
        work.save("logins", byteArrayOf(2))
        assertArrayEquals(byteArrayOf(1), personal.load("logins"))
        assertArrayEquals(byteArrayOf(2), work.load("logins"))
        work.clear("logins")
        assertNull(work.load("logins"))
        assertArrayEquals(byteArrayOf(1), personal.load("logins"))
    }

    @Test
    fun roundTripsAndIsolatesNamedSlots() {
        val keys = MemoryKeyStore()
        val dir = tempFolder.newFolder("secrets")
        val store = AndroidVaultKeyStore(dir, keys, PlainFileIO)

        assertNull(store.load("logins"))
        assertEquals(0, keys.createCount)

        val loginsKey = ByteArray(32) { (it + 1).toByte() }
        val syncBlob = "sync-vault-blob".toByteArray(Charsets.UTF_8)
        store.save("logins", loginsKey)
        store.save("sync", syncBlob)

        assertArrayEquals(loginsKey, store.load("logins"))
        assertArrayEquals(syncBlob, store.load("sync"))
        assertTrue(File(dir, "logins.wrapped").exists())
        assertTrue(File(dir, "sync.wrapped").exists())
        assertEquals(1, File(dir, "logins.wrapped").readBytes()[0].toInt())

        store.clear("logins")
        assertNull(store.load("logins"))
        assertFalse(File(dir, "logins.wrapped").exists())
        assertArrayEquals(syncBlob, store.load("sync"))
    }

    @Test
    fun missingAliasOrTamperedEnvelopeFailsWithoutMintingNewKey() {
        val keys = MemoryKeyStore()
        val dir = tempFolder.newFolder("secrets")
        val store = AndroidVaultKeyStore(dir, keys, PlainFileIO)

        val secret = ByteArray(32) { 0x42 }
        store.save("logins", secret)
        assertEquals(1, keys.createCount)

        val originalKey = keys.entries.remove("dev.binoui.canopy.secrets.v1.logins")!!
        try {
            store.load("logins")
            fail("expected SecretFailure.Failed when keystore alias is missing")
        } catch (_: SecretFailure.Failed) {
        }
        assertEquals(1, keys.createCount)
        assertFalse(keys.entries.containsKey("dev.binoui.canopy.secrets.v1.logins"))

        keys.entries["dev.binoui.canopy.secrets.v1.logins"] = originalKey
        assertArrayEquals(secret, store.load("logins"))

        val wrapped = File(dir, "logins.wrapped").readBytes()
        File(dir, "sync.wrapped").writeBytes(wrapped)
        keys.entries["dev.binoui.canopy.secrets.v1.sync"] = originalKey
        try {
            store.load("sync")
            fail("expected SecretFailure.Failed on AAD mismatch")
        } catch (_: SecretFailure.Failed) {
        }

        val tampered = wrapped.copyOf()
        tampered[tampered.lastIndex] = (tampered[tampered.lastIndex].toInt() xor 0xFF).toByte()
        File(dir, "logins.wrapped").writeBytes(tampered)
        try {
            store.load("logins")
            fail("expected SecretFailure.Failed on tampered ciphertext")
        } catch (_: SecretFailure.Failed) {
        }

        File(dir, "logins.wrapped").writeBytes(byteArrayOf(2, 0, 0))
        try {
            store.load("logins")
            fail("expected SecretFailure.Failed on corrupt envelope")
        } catch (_: SecretFailure.Failed) {
        }
    }

    @Test
    fun rejectsUnsafeSlotNames() {
        val store = AndroidVaultKeyStore(tempFolder.newFolder("secrets"), MemoryKeyStore(), PlainFileIO)
        for (bad in listOf("", "../escape", "a/b", "has space")) {
            try {
                store.load(bad)
                fail("expected rejection for $bad")
            } catch (_: SecretFailure.Failed) {
            }
        }
    }
}
