package dev.binoui.canopy

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.FillPayload
import uniffi.canopy_android.SurfaceLoginState
import uniffi.canopy_android.VaultCsvConflictPolicy
import uniffi.canopy_android.VaultCsvImportOutcome
import uniffi.canopy_android.VaultCsvImportPreview
import uniffi.canopy_android.VaultLoginEntry
import uniffi.canopy_android.VaultSaveDecision
import uniffi.canopy_android.VaultSaveOffer

class PasswordsControllerTest {
    private class TestClipboardPlatform : SecretClipboardPlatform {
        var lastCopied: String? = null
        var lastToken: String? = null
        var cleared: Int = 0

        override fun setSensitiveText(label: String, text: String, ownerToken: String) {
            lastCopied = text
            lastToken = ownerToken
        }

        override fun currentOwnerToken(): String? = lastToken

        override fun clear() {
            cleared++
            lastCopied = null
            lastToken = null
        }

        override fun schedule(delayMs: Long, action: () -> Unit): () -> Unit = {}
    }

    private class FakeVaultBackend : VaultBackend {
        private data class Stored(
            val entry: VaultLoginEntry,
            val password: String,
        )

        private var nextId = 1L
        private var nextUndo = 1uL
        private var nextOffer = 41uL
        private val items = LinkedHashMap<Long, Stored>()
        private val undoBin = LinkedHashMap<ULong, Stored>()
        private val surfaceUrls = LinkedHashMap<ULong, String>()
        val neverSaveSet = LinkedHashSet<String>()
        val droppedSurfaces = mutableListOf<ULong>()
        val answeredSaves = mutableListOf<Triple<ULong, ULong, VaultSaveDecision>>()
        var autofillOn: Boolean = true
        var refreshSurfacesCalls: Int = 0
        var nextPopupOffer: VaultSaveOffer? = null
        var nextSweepStates: List<SurfaceLoginState> = emptyList()

        override fun autofillEnabled(): Boolean = autofillOn

        override fun setAutofillEnabled(enabled: Boolean) {
            autofillOn = enabled
            if (!enabled) {
                surfaceUrls.clear()
            }
        }

        override fun loginFieldsScript(): String = "/* script */"

        override fun entries(query: String): List<VaultLoginEntry> {
            val q = query.trim().lowercase()
            return items.values
                .map { it.entry }
                .filter { q.isEmpty() || it.origin.lowercase().contains(q) || it.username.lowercase().contains(q) }
        }

        override fun revealPassword(id: Long): String =
            items[id]?.password ?: throw IllegalStateException("Not found")

        override fun add(origin: String, username: String, password: String): VaultLoginEntry {
            if (password.isEmpty()) throw IllegalArgumentException("Password cannot be empty.")
            val id = nextId++
            val host = origin.removePrefix("https://").removePrefix("http://").substringBefore("/")
            val entry = VaultLoginEntry(
                id = id,
                origin = origin,
                host = host,
                username = username,
                imported = false,
                source = "canopy",
                lastUsed = 100L,
                changedMs = 100L,
            )
            items[id] = Stored(entry, password)
            return entry
        }

        override fun update(id: Long, origin: String, username: String, password: String?): VaultLoginEntry {
            val existing = items[id] ?: throw IllegalStateException("Not found")
            val host = origin.removePrefix("https://").removePrefix("http://").substringBefore("/")
            val updated = existing.entry.copy(origin = origin, host = host, username = username)
            items[id] = Stored(updated, password ?: existing.password)
            return updated
        }

        override fun delete(id: Long): ULong {
            val removed = items.remove(id) ?: throw IllegalStateException("Not found")
            val token = nextUndo++
            undoBin[token] = removed
            return token
        }

        override fun restore(undoToken: ULong): VaultLoginEntry {
            val restored = undoBin.remove(undoToken) ?: throw IllegalStateException("Undo expired")
            items[restored.entry.id] = restored
            return restored.entry
        }

        override fun neverSaves(): List<String> = neverSaveSet.toList()

        override fun allowSave(origin: String) {
            neverSaveSet.remove(origin)
        }

        override fun exportCsvFd(fd: Int): UInt = items.size.toUInt()

        override fun previewCsvImport(csvBytes: ByteArray): VaultCsvImportPreview =
            VaultCsvImportPreview(
                totalRows = 1u,
                newCount = 1u,
                conflictCount = 0u,
                skippedInvalid = 0u,
            )

        override fun importCsv(
            csvBytes: ByteArray,
            policy: VaultCsvConflictPolicy,
        ): VaultCsvImportOutcome {
            add("https://imported.example", "csv-user", "csv-pass")
            return VaultCsvImportOutcome(
                added = 1u,
                updated = 0u,
                skippedConflicts = 0u,
                skippedInvalid = 0u,
            )
        }

        override fun onNewDocument(surfaceId: ULong): SurfaceLoginState {
            surfaceUrls.remove(surfaceId)
            return SurfaceLoginState(surfaceId, 0uL, emptyList(), null, null)
        }

        override fun onFields(
            surfaceId: ULong,
            committedUrl: String,
            username: Boolean,
            password: Boolean,
            asksPassword: Boolean,
        ): SurfaceLoginState {
            if (!autofillOn) {
                return SurfaceLoginState(surfaceId, 0uL, emptyList(), null, null)
            }
            if (!username && !password) {
                surfaceUrls.remove(surfaceId)
                return SurfaceLoginState(surfaceId, 0uL, emptyList(), null, null)
            }
            surfaceUrls[surfaceId] = committedUrl
            return offerFor(surfaceId, committedUrl)
        }

        private fun offerFor(surfaceId: ULong, committedUrl: String): SurfaceLoginState {
            val matching = items.values.filter { committedUrl.startsWith(it.entry.origin) }
            return SurfaceLoginState(
                surfaceId = surfaceId,
                offerId = if (matching.isNotEmpty()) ++nextOffer else 0uL,
                usernames = matching.map { it.entry.username },
                locked = null,
                saveOffer = null,
            )
        }

        override fun onSent(
            surfaceId: ULong,
            committedUrl: String,
            origin: String,
            username: String,
            password: String,
        ) = Unit

        override fun onPopupScriptClose(surfaceId: ULong): VaultSaveOffer? =
            if (autofillOn) nextPopupOffer else null

        override fun pickLogin(surfaceId: ULong, offerId: ULong, index: UInt): FillPayload {
            val stored = items.values.elementAt(index.toInt())
            return FillPayload(stored.entry.origin, stored.entry.username, stored.password)
        }

        override fun answerSave(
            surfaceId: ULong,
            offerId: ULong,
            decision: VaultSaveDecision,
        ): SurfaceLoginState {
            answeredSaves.add(Triple(surfaceId, offerId, decision))
            if (decision == VaultSaveDecision.NEVER) {
                neverSaveSet.add("https://oauth.example")
            }
            return SurfaceLoginState(surfaceId, 0uL, emptyList(), null, null)
        }

        override fun sweep(): List<SurfaceLoginState> = nextSweepStates

        override fun refreshSurfaces(): List<SurfaceLoginState> {
            refreshSurfacesCalls++
            if (!autofillOn) return emptyList()
            return surfaceUrls.map { (surfaceId, url) -> offerFor(surfaceId, url) }
        }

        override fun dropSurface(surfaceId: ULong) {
            surfaceUrls.remove(surfaceId)
            droppedSurfaces.add(surfaceId)
        }
    }

    private suspend fun awaitUntil(predicate: () -> Boolean) {
        withTimeout(5_000) {
            while (!predicate()) delay(10)
        }
    }

    @Test
    fun crudSearchRevealCopyUndoAndNeverSaveFlow() = runBlocking {
        val backend = FakeVaultBackend()
        backend.neverSaveSet.add("https://skip.example")
        val clipboard = TestClipboardPlatform()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        try {
            val controller = PasswordsController(
                scope = scope,
                worker = Dispatchers.Unconfined,
                openBackend = { backend },
                clipboardPlatform = clipboard,
            )
            awaitUntil { !controller.state.value.loading }

            val added = controller.addPassword("https://example.org", "alice", "hunter2").getOrThrow()
            assertEquals(1, controller.state.value.entries.size)
            assertEquals("alice", added.username)
            assertEquals("hunter2", controller.revealPassword(added.id).getOrThrow())

            controller.copyPassword(added.id).getOrThrow()
            assertEquals("hunter2", clipboard.lastCopied)

            controller.updatePassword(added.id, "https://example.org", "alice@example.org", null).getOrThrow()
            assertEquals("hunter2", controller.revealPassword(added.id).getOrThrow())
            assertEquals("alice@example.org", controller.state.value.entries.single().username)

            controller.searchPasswords("nomatch")
            awaitUntil { controller.state.value.entries.isEmpty() }
            controller.searchPasswords("")
            awaitUntil { controller.state.value.entries.size == 1 }

            val undoToken = controller.deletePassword(added.id).getOrThrow()
            assertTrue(controller.state.value.entries.isEmpty())

            controller.undoDelete(undoToken).getOrThrow()
            assertEquals(1, controller.state.value.entries.size)

            assertEquals(listOf("https://skip.example"), controller.state.value.neverSaves)
            controller.removeNeverSave("https://skip.example").getOrThrow()
            assertTrue(controller.state.value.neverSaves.isEmpty())
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun autofillPickDeliversPayloadAndPopupScriptCloseHandsOffSaveOffer() = runBlocking {
        val backend = FakeVaultBackend()
        backend.add("https://app.example", "bob", "pw-bob")
        val delivered = mutableListOf<Pair<Long, FillPayload>>()
        val clipboard = TestClipboardPlatform()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        try {
            val controller = PasswordsController(
                scope = scope,
                worker = Dispatchers.Unconfined,
                openBackend = { backend },
                clipboardPlatform = clipboard,
                deliverFillOverride = { surfaceId, payload ->
                    delivered.add(surfaceId to payload)
                    true
                },
            )
            awaitUntil { !controller.state.value.loading }

            val mainSurface = controller.allocateSurfaceId()
            controller.handleBridgeFields(
                mainSurface,
                LoginBridgeEvent.Fields(
                    committedUrl = "https://app.example/login",
                    username = true,
                    password = true,
                    asksPassword = true,
                ),
            )
            awaitUntil { controller.surfaces.value[mainSurface]?.usernames == listOf("bob") }

            val offerId = controller.surfaces.value[mainSurface]!!.offerId
            controller.pickLogin(mainSurface, offerId, 0)
            awaitUntil { delivered.size == 1 }
            assertEquals(mainSurface, delivered[0].first)
            assertEquals(FillPayload("https://app.example", "bob", "pw-bob"), delivered[0].second)

            val popupSurface = controller.allocateSurfaceId()
            backend.nextPopupOffer = VaultSaveOffer(
                id = 99uL,
                site = "oauth.example",
                username = "bob",
                update = false,
                keeper = "Canopy",
            )
            controller.handleSurfaceClosed(popupSurface, scriptClosed = true)
            awaitUntil { controller.handedOffSave.value?.surfaceId == popupSurface }
            assertEquals(99uL, controller.handedOffSave.value?.offer?.id)
            assertFalse(backend.droppedSurfaces.contains(popupSurface.toULong()))

            controller.answerSave(popupSurface, 99uL, VaultSaveDecision.NEVER)
            awaitUntil { controller.handedOffSave.value == null }
            assertTrue(backend.droppedSurfaces.contains(popupSurface.toULong()))
            assertTrue(controller.state.value.neverSaves.contains("https://oauth.example"))
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun openFailureSurfacesUnavailableWithoutCrashing() = runBlocking {
        val clipboard = TestClipboardPlatform()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        var attached = 0
        try {
            val controller = PasswordsController(
                scope = scope,
                worker = Dispatchers.Unconfined,
                openBackend = { throw IllegalStateException("Keystore locked") },
                clipboardPlatform = clipboard,
                attachVault = { attached++ },
            )
            awaitUntil { !controller.state.value.loading }
            assertEquals("Keystore locked", controller.state.value.unavailable)
            assertEquals(0, attached)
            assertNotNull(controller.revealPassword(1L).exceptionOrNull())
            assertNull(controller.handedOffSave.value)
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun attachVaultHookRunsOnOpenAndSyncedLoginsRefreshEntriesAndActiveSurfaces() = runBlocking {
        val backend = FakeVaultBackend()
        val clipboard = TestClipboardPlatform()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        val attached = mutableListOf<VaultBackend>()
        try {
            val controller = PasswordsController(
                scope = scope,
                worker = Dispatchers.Unconfined,
                openBackend = { backend },
                clipboardPlatform = clipboard,
                attachVault = { attached.add(it) },
            )
            awaitUntil { !controller.state.value.loading && attached.size == 1 }
            assertEquals(listOf<VaultBackend>(backend), attached)

            val surface = controller.allocateSurfaceId()
            controller.handleBridgeFields(
                surface,
                LoginBridgeEvent.Fields(
                    committedUrl = "https://synced.example/login",
                    username = true,
                    password = true,
                    asksPassword = true,
                ),
            )
            assertNull(controller.surfaces.value[surface])

            val synced = backend.add("https://synced.example", "desk-user", "desk-pass")
            backend.neverSaveSet.add("https://skip-sync.example")
            controller.onSyncedLoginsChanged()

            awaitUntil {
                controller.state.value.entries.map { it.username } == listOf("desk-user") &&
                    controller.state.value.neverSaves == listOf("https://skip-sync.example") &&
                    controller.surfaces.value[surface]?.usernames == listOf("desk-user")
            }

            controller.searchPasswords("desk")
            awaitUntil { controller.state.value.entries.size == 1 }

            backend.delete(synced.id)
            backend.add("https://other.example", "other-user", "other-pass")
            controller.onSyncedLoginsChanged()

            awaitUntil {
                controller.state.value.entries.isEmpty() &&
                    controller.surfaces.value[surface] == null
            }

            controller.searchPasswords("")
            awaitUntil { controller.state.value.entries.map { it.username } == listOf("other-user") }
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun csvImportPreviewAndImportReloadsVaultList() = runBlocking {
        val backend = FakeVaultBackend()
        val clipboard = TestClipboardPlatform()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        try {
            val controller = PasswordsController(
                scope = scope,
                worker = Dispatchers.Unconfined,
                openBackend = { backend },
                clipboardPlatform = clipboard,
            )
            awaitUntil { !controller.state.value.loading }

            val csv = "url,username,password\nhttps://imported.example,csv-user,csv-pass\n".toByteArray()
            val preview = controller.previewCsvImport(csv).getOrThrow()
            assertEquals(1u, preview.newCount)
            assertEquals(0u, preview.conflictCount)

            val outcome = controller.importCsv(csv, VaultCsvConflictPolicy.SKIP).getOrThrow()
            assertEquals(1u, outcome.added)
            assertEquals(listOf("csv-user"), controller.state.value.entries.map { it.username })
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun csvImportRequiresVaultAuthAndRelocksAfterBackground() = runBlocking {
        val backend = FakeVaultBackend()
        val clipboard = TestClipboardPlatform()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        var elapsedMs = 1_000L
        val authRequests = mutableListOf<VaultAuthAction>()
        var nextAuthOutcome: VaultAuthOutcome = VaultAuthOutcome.Cancelled
        val gate = VaultAuthGate(
            authenticator = object : VaultAuthenticator {
                override fun authenticate(
                    action: VaultAuthAction,
                    onOutcome: (VaultAuthOutcome) -> Unit,
                ) {
                    authRequests.add(action)
                    onOutcome(nextAuthOutcome)
                }
            },
            clockMs = { elapsedMs },
            unlockWindowMs = 30_000L,
        )
        try {
            val controller = PasswordsController(
                scope = scope,
                worker = Dispatchers.Unconfined,
                openBackend = { backend },
                clipboardPlatform = clipboard,
            )
            awaitUntil { !controller.state.value.loading }

            val csv = "url,username,password\nhttps://imported.example,csv-user,csv-pass\n".toByteArray()
            var deniedOutcome: VaultAuthOutcome? = null
            var authorizedGen: Long? = null

            authorizeCsvImport(
                gate = gate,
                policy = VaultCsvConflictPolicy.OVERWRITE,
                onDenied = { deniedOutcome = it },
                onAuthorized = { authorizedGen = it },
            )
            assertEquals(VaultAuthOutcome.Cancelled, deniedOutcome)
            assertNull(authorizedGen)
            assertTrue(controller.state.value.entries.isEmpty())
            assertEquals(listOf(VaultAuthAction.ImportCsv), authRequests)

            nextAuthOutcome = VaultAuthOutcome.Authenticated
            gate.authorize(VaultAuthAction.RevealPassword) {}
            assertTrue(gate.isUnlocked())

            gate.onBackground()
            assertFalse(gate.isUnlocked())

            nextAuthOutcome = VaultAuthOutcome.NoDeviceSecurity
            deniedOutcome = null
            authorizeCsvImport(
                gate = gate,
                policy = VaultCsvConflictPolicy.SKIP,
                onDenied = { deniedOutcome = it },
                onAuthorized = { authorizedGen = it },
            )
            assertEquals(VaultAuthOutcome.NoDeviceSecurity, deniedOutcome)
            assertNull(authorizedGen)
            assertTrue(controller.state.value.entries.isEmpty())

            nextAuthOutcome = VaultAuthOutcome.Authenticated
            gate.authorize(VaultAuthAction.RevealPassword) {}
            elapsedMs += 1_000L
            assertTrue(gate.isUnlocked())
            val requestsBeforeOverwrite = authRequests.size

            nextAuthOutcome = VaultAuthOutcome.Cancelled
            deniedOutcome = null
            authorizeCsvImport(
                gate = gate,
                policy = VaultCsvConflictPolicy.OVERWRITE,
                onDenied = { deniedOutcome = it },
                onAuthorized = { authorizedGen = it },
            )
            assertEquals(requestsBeforeOverwrite + 1, authRequests.size)
            assertEquals(VaultAuthAction.ImportCsv, authRequests.last())
            assertEquals(VaultAuthOutcome.Cancelled, deniedOutcome)
            assertNull(authorizedGen)
            assertTrue(controller.state.value.entries.isEmpty())

            nextAuthOutcome = VaultAuthOutcome.Authenticated
            authorizeCsvImport(
                gate = gate,
                policy = VaultCsvConflictPolicy.OVERWRITE,
                onDenied = { error("unexpected denial: $it") },
                onAuthorized = { authorizedGen = it },
            )
            val gen = requireNotNull(authorizedGen)
            assertTrue(gate.isAuthorized(gen))
            val outcome = controller.importCsv(csv, VaultCsvConflictPolicy.OVERWRITE).getOrThrow()
            assertEquals(1u, outcome.added)
            assertEquals(listOf("csv-user"), controller.state.value.entries.map { it.username })
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun autofillToggleDetachesSkipsNewSurfacesPreservesVaultAndReattaches() = runBlocking {
        val backend = FakeVaultBackend()
        backend.add("https://app.example", "alice", "pw-alice")
        val clipboard = TestClipboardPlatform()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        val attached = LinkedHashMap<Long, MutableList<Boolean>>()
        try {
            val controller = PasswordsController(
                scope = scope,
                worker = Dispatchers.Unconfined,
                openBackend = { backend },
                clipboardPlatform = clipboard,
                attachBridgeOverride = { surfaceId, _, _, _ ->
                    val handles = attached.getOrPut(surfaceId) { mutableListOf() }
                    val index = handles.size
                    handles.add(true)
                    object : LoginBridgeHandle {
                        override fun onNewDocument() = Unit
                        override fun fill(origin: String, username: String, password: String): Boolean = true
                        override fun detach() {
                            handles[index] = false
                        }
                    }
                },
            )
            awaitUntil { !controller.state.value.loading }
            assertTrue(controller.state.value.autofillEnabled)

            val mainSurface = controller.allocateSurfaceId()
            controller.registerSurfaceForTest(mainSurface) { "https://app.example/login" }
            assertEquals(listOf(true), attached[mainSurface])

            controller.handleBridgeFields(
                mainSurface,
                LoginBridgeEvent.Fields(
                    committedUrl = "https://app.example/login",
                    username = true,
                    password = true,
                    asksPassword = true,
                ),
            )
            awaitUntil { controller.surfaces.value[mainSurface]?.usernames == listOf("alice") }

            val popupSurface = controller.allocateSurfaceId()
            backend.nextPopupOffer = VaultSaveOffer(
                id = 77uL,
                site = "sso.example",
                username = "alice",
                update = false,
                keeper = "Canopy",
            )
            controller.handleSurfaceClosed(popupSurface, scriptClosed = true)
            awaitUntil { controller.handedOffSave.value?.surfaceId == popupSurface }

            controller.setAutofillEnabled(false)
            awaitUntil { !controller.state.value.autofillEnabled }
            assertFalse(backend.autofillOn)
            assertEquals(listOf(false), attached[mainSurface])
            assertTrue(controller.surfaces.value.isEmpty())
            assertNull(controller.handedOffSave.value)

            val secondSurface = controller.allocateSurfaceId()
            controller.registerSurfaceForTest(secondSurface) { "https://app.example/login" }
            assertNull(attached[secondSurface])

            controller.handleBridgeFields(
                secondSurface,
                LoginBridgeEvent.Fields(
                    committedUrl = "https://app.example/login",
                    username = true,
                    password = true,
                    asksPassword = true,
                ),
            )
            assertTrue(controller.surfaces.value.isEmpty())

            val closedPopup = controller.allocateSurfaceId()
            controller.handleSurfaceClosed(closedPopup, scriptClosed = true)
            awaitUntil { backend.droppedSurfaces.contains(closedPopup.toULong()) }
            assertNull(controller.handedOffSave.value)

            val created = controller.addPassword("https://vault.example", "bob", "pw-bob").getOrThrow()
            assertEquals("pw-bob", controller.revealPassword(created.id).getOrThrow())
            val undo = controller.deletePassword(created.id).getOrThrow()
            controller.undoDelete(undo).getOrThrow()

            val refreshesBeforeSync = backend.refreshSurfacesCalls
            backend.add("https://synced.example", "sync-user", "sync-pw")
            backend.neverSaveSet.add("https://skip.example")
            controller.onSyncedLoginsChanged()
            awaitUntil {
                controller.state.value.entries.any { it.username == "sync-user" } &&
                    controller.state.value.neverSaves == listOf("https://skip.example")
            }
            assertEquals(refreshesBeforeSync, backend.refreshSurfacesCalls)
            assertTrue(controller.surfaces.value.isEmpty())

            controller.setAutofillEnabled(true)
            awaitUntil { controller.state.value.autofillEnabled }
            assertTrue(backend.autofillOn)
            assertEquals(listOf(false, true), attached[mainSurface])
            assertEquals(listOf(true), attached[secondSurface])

            controller.handleBridgeFields(
                secondSurface,
                LoginBridgeEvent.Fields(
                    committedUrl = "https://app.example/login",
                    username = true,
                    password = true,
                    asksPassword = true,
                ),
            )
            awaitUntil { controller.surfaces.value[secondSurface]?.usernames == listOf("alice") }
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun openingWithAutofillDisabledSkipsInitialSurfaceAttachment() = runBlocking {
        val backend = FakeVaultBackend().apply { autofillOn = false }
        val clipboard = TestClipboardPlatform()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        var attachCount = 0
        try {
            val controller = PasswordsController(
                scope = scope,
                worker = Dispatchers.Unconfined,
                openBackend = { backend },
                clipboardPlatform = clipboard,
                attachBridgeOverride = { _, _, _, _ ->
                    attachCount++
                    object : LoginBridgeHandle {
                        override fun onNewDocument() = Unit
                        override fun fill(origin: String, username: String, password: String): Boolean = true
                        override fun detach() = Unit
                    }
                },
            )
            awaitUntil { !controller.state.value.loading }
            assertFalse(controller.state.value.autofillEnabled)

            val surface = controller.allocateSurfaceId()
            controller.registerSurfaceForTest(surface) { "https://app.example/login" }
            assertEquals(0, attachCount)
        } finally {
            scope.cancel()
        }
    }
}
