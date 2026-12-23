package dev.binoui.canopy

import java.io.File
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.LocalProfile
import uniffi.canopy_android.ProfileList

class ProfilesTest {
    private val personal = LocalProfile("default", "Personal", 0x116633u, "/files")
    private val work = LocalProfile("01ARZ3NDEKTSV4RRFFQ69G5FAV", "Work", 0x333333u, "/files/profiles/work")
    private val profiles = ProfileList(listOf(personal, work), work.id, false)

    @Test
    fun aSlowShutdownOnlyHoldsItsOwnProfileAndDetachesBeforeTheNextOneOpens() = runBlocking {
        val closing = ClosingProfiles(this)
        val saved = CompletableDeferred<Unit>()
        var attached = true
        closing.close(personal.id) {
            attached = false
            saved.await()
        }
        assertFalse(attached)
        closing.checkReady(work.id)
        assertTrue(runCatching { closing.checkReady(personal.id) }.isFailure)
        saved.complete(Unit)
        kotlinx.coroutines.yield()
        closing.checkReady(personal.id)
    }

    @Test
    fun startupWaitsForChoiceWhenRequestedOrWhenTheActiveProfileCannotOpen() {
        assertEquals(work, profiles.startupTarget(multiProfile = true))
        assertNull(profiles.copy(askOnStartup = true).startupTarget(multiProfile = true))
        assertNull(profiles.startupTarget(multiProfile = false))
        assertNull(profiles.copy(activeId = "missing").startupTarget(multiProfile = true))
        assertFalse(work.canOpen(multiProfile = false))
        assertTrue(personal.canOpen(multiProfile = false))
        assertEquals(personal, profiles.copy(activeId = personal.id).startupTarget(multiProfile = false))
    }

    @Test
    fun incomingLinksWaitForAttachmentAndReachOnlyTheChosenBrowserOnce() {
        val personalLinks = mutableListOf<String>()
        val workLinks = mutableListOf<String>()
        var destination: MutableList<String>? = null
        val links = ProfileLinks { url -> destination?.add(url) == true }

        links.receive("https://startup.example")
        links.flush()
        destination = workLinks
        links.flush()
        links.flush()
        links.receive("https://already-open.example")
        destination = null
        links.receive("https://switching.example")
        destination = personalLinks
        links.flush()

        assertEquals(listOf("https://startup.example", "https://already-open.example"), workLinks)
        assertEquals(listOf("https://switching.example"), personalLinks)
    }

    @Test
    fun personalKeepsItsOriginalFilesWebViewAndKeys() {
        val storage = ProfileStorage(personal.copy(name = "Perso"))
        assertEquals(File("/files"), storage.directory)
        assertNull(storage.namespace)
        assertEquals(File("/noBackup/secrets"), storage.secrets(File("/noBackup")))
        assertEquals("canopy_sync_vault_v1", storage.syncKey)
        assertEquals("dev.binoui.canopy.secrets.v1.", storage.secretPrefix)
    }

    @Test
    fun identityFollowsTheStableIdAfterRename() {
        val original = ProfileStorage(work)
        val renamed = ProfileStorage(work.copy(name = "Office"))
        val other = ProfileStorage(work.copy(id = "01ARZ3NDEKTSV4RRFFQ69G5FAW", dataDir = "/files/profiles/other"))
        assertEquals(work.id, original.namespace)
        assertEquals(File(work.dataDir), original.directory)
        assertEquals(original.namespace, renamed.namespace)
        assertEquals(original.syncKey, renamed.syncKey)
        assertEquals(original.secretPrefix, renamed.secretPrefix)
        assertEquals(original.secrets(File("/noBackup")), renamed.secrets(File("/noBackup")))
        for (different in listOf(other, ProfileStorage(personal))) {
            assertNotEquals(different.namespace, original.namespace)
            assertNotEquals(different.syncKey, original.syncKey)
            assertNotEquals(different.secretPrefix, original.secretPrefix)
            assertNotEquals(different.secrets(File("/noBackup")), original.secrets(File("/noBackup")))
        }
    }
}
