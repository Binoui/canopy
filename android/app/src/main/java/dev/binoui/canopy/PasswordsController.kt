package dev.binoui.canopy

import android.app.Application
import android.os.ParcelFileDescriptor
import android.webkit.WebView
import androidx.annotation.MainThread
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.canopy_android.FillPayload
import uniffi.canopy_android.MobileVault
import uniffi.canopy_android.SurfaceLoginState
import uniffi.canopy_android.VaultCsvConflictPolicy
import uniffi.canopy_android.VaultCsvImportOutcome
import uniffi.canopy_android.VaultCsvImportPreview
import uniffi.canopy_android.VaultLoginEntry
import uniffi.canopy_android.VaultSaveDecision
import uniffi.canopy_android.VaultSaveOffer

internal data class PasswordsUiState(
    val entries: List<VaultLoginEntry> = emptyList(),
    val neverSaves: List<String> = emptyList(),
    val query: String = "",
    val autofillEnabled: Boolean = true,
    val loading: Boolean = true,
    val unavailable: String? = null,
    val error: String? = null,
)

internal interface LoginBridgeHandle {
    fun onNewDocument()
    fun fill(origin: String, username: String, password: String): Boolean
    fun detach()
}

internal data class HandedOffSaveOffer(
    val surfaceId: Long,
    val offer: VaultSaveOffer,
)

internal interface VaultBackend {
    val mobileVault: MobileVault? get() = null
    fun autofillEnabled(): Boolean
    fun setAutofillEnabled(enabled: Boolean)
    fun loginFieldsScript(): String
    fun entries(query: String): List<VaultLoginEntry>
    fun revealPassword(id: Long): String
    fun add(origin: String, username: String, password: String): VaultLoginEntry
    fun update(id: Long, origin: String, username: String, password: String?): VaultLoginEntry
    fun delete(id: Long): ULong
    fun restore(undoToken: ULong): VaultLoginEntry
    fun neverSaves(): List<String>
    fun allowSave(origin: String)
    fun exportCsvFd(fd: Int): UInt
    fun previewCsvImport(csvBytes: ByteArray): VaultCsvImportPreview
    fun importCsv(csvBytes: ByteArray, policy: VaultCsvConflictPolicy): VaultCsvImportOutcome
    fun onNewDocument(surfaceId: ULong): SurfaceLoginState
    fun onFields(
        surfaceId: ULong,
        committedUrl: String,
        username: Boolean,
        password: Boolean,
        asksPassword: Boolean,
    ): SurfaceLoginState
    fun onSent(
        surfaceId: ULong,
        committedUrl: String,
        origin: String,
        username: String,
        password: String,
    )
    fun onPopupScriptClose(surfaceId: ULong): VaultSaveOffer?
    fun pickLogin(surfaceId: ULong, offerId: ULong, index: UInt): FillPayload
    fun answerSave(surfaceId: ULong, offerId: ULong, decision: VaultSaveDecision): SurfaceLoginState
    fun sweep(): List<SurfaceLoginState>
    fun refreshSurfaces(): List<SurfaceLoginState>
    fun dropSurface(surfaceId: ULong)
}

private class MobileVaultBackend(private val vault: MobileVault) : VaultBackend {
    override val mobileVault: MobileVault get() = vault
    override fun autofillEnabled(): Boolean = vault.autofillEnabled()
    override fun setAutofillEnabled(enabled: Boolean) = vault.setAutofillEnabled(enabled)
    override fun loginFieldsScript(): String = vault.loginFieldsScript()
    override fun entries(query: String): List<VaultLoginEntry> = vault.entries(query)
    override fun revealPassword(id: Long): String = vault.revealPassword(id)
    override fun add(origin: String, username: String, password: String): VaultLoginEntry =
        vault.add(origin, username, password)
    override fun update(id: Long, origin: String, username: String, password: String?): VaultLoginEntry =
        vault.update(id, origin, username, password)
    override fun delete(id: Long): ULong = vault.delete(id)
    override fun restore(undoToken: ULong): VaultLoginEntry = vault.restore(undoToken)
    override fun neverSaves(): List<String> = vault.neverSaves()
    override fun allowSave(origin: String) = vault.allowSave(origin)
    override fun exportCsvFd(fd: Int): UInt = vault.exportCsvFd(fd)
    override fun previewCsvImport(csvBytes: ByteArray): VaultCsvImportPreview =
        vault.previewCsvImport(csvBytes)
    override fun importCsv(
        csvBytes: ByteArray,
        policy: VaultCsvConflictPolicy,
    ): VaultCsvImportOutcome = vault.importCsv(csvBytes, policy)
    override fun onNewDocument(surfaceId: ULong): SurfaceLoginState = vault.onNewDocument(surfaceId)
    override fun onFields(
        surfaceId: ULong,
        committedUrl: String,
        username: Boolean,
        password: Boolean,
        asksPassword: Boolean,
    ): SurfaceLoginState = vault.onFields(surfaceId, committedUrl, username, password, asksPassword)
    override fun onSent(
        surfaceId: ULong,
        committedUrl: String,
        origin: String,
        username: String,
        password: String,
    ) = vault.onSent(surfaceId, committedUrl, origin, username, password)
    override fun onPopupScriptClose(surfaceId: ULong): VaultSaveOffer? = vault.onPopupScriptClose(surfaceId)
    override fun pickLogin(surfaceId: ULong, offerId: ULong, index: UInt): FillPayload =
        vault.pickLogin(surfaceId, offerId, index)
    override fun answerSave(surfaceId: ULong, offerId: ULong, decision: VaultSaveDecision): SurfaceLoginState =
        vault.answerSave(surfaceId, offerId, decision)
    override fun sweep(): List<SurfaceLoginState> = vault.sweep()
    override fun refreshSurfaces(): List<SurfaceLoginState> = vault.refreshSurfaces()
    override fun dropSurface(surfaceId: ULong) = vault.dropSurface(surfaceId)
}

internal interface LoginSurfaceRegistry {
    fun allocateSurfaceId(): Long
    fun registerSurface(surfaceId: Long, webView: WebView, committedUrl: () -> String?)
    fun onNewDocument(surfaceId: Long)
    fun unregisterSurface(surfaceId: Long, webView: WebView, scriptClosed: Boolean = false)
}

internal class PasswordsController internal constructor(
    private val scope: CoroutineScope,
    private val worker: CoroutineDispatcher,
    private val openBackend: () -> VaultBackend,
    clipboardPlatform: SecretClipboardPlatform,
    private val clockMs: () -> Long = System::currentTimeMillis,
    private val deliverFillOverride: ((Long, FillPayload) -> Boolean)? = null,
    private val attachBridgeOverride: (
        (
            Long,
            () -> String?,
            (LoginBridgeEvent.Fields) -> Unit,
            (LoginBridgeEvent.Sent) -> Unit,
        ) -> LoginBridgeHandle
    )? = null,
    private val attachVault: ((VaultBackend) -> Unit)? = null,
) : LoginSurfaceRegistry {
    private data class OpenedVault(
        val backend: VaultBackend,
        val script: String,
        val entries: List<VaultLoginEntry>,
        val neverSaves: List<String>,
        val autofillEnabled: Boolean,
    )

    private data class SurfaceRegistration(
        val surfaceId: Long,
        val webView: WebView?,
        val committedUrl: () -> String?,
        var handle: LoginBridgeHandle? = null,
    )

    private val surfaceIds = AtomicLong(0L)
    private val ready = CompletableDeferred<VaultBackend?>()
    private var nativeVault: MobileVault? = null
    private val registrations = LinkedHashMap<Long, SurfaceRegistration>()
    private val activeSurfaces = LinkedHashSet<Long>()
    private val sweepDeadlines = HashMap<Long, Long>()
    private val currentState = MutableStateFlow(PasswordsUiState())
    private val currentSurfaces = MutableStateFlow<Map<Long, SurfaceLoginState>>(emptyMap())
    private val currentHandedOffSave = MutableStateFlow<HandedOffSaveOffer?>(null)
    private var bridge: WebViewLoginBridge? = null
    private var sweepJob: Job? = null
    private var foreground = false
    private var searchGeneration = 0L
    private var autofillGeneration = 0L
    private val secretClipboard = SecretClipboard(
        platform = clipboardPlatform,
        isForeground = { foreground },
    )

    val state: StateFlow<PasswordsUiState> = currentState.asStateFlow()
    val surfaces: StateFlow<Map<Long, SurfaceLoginState>> = currentSurfaces.asStateFlow()
    val handedOffSave: StateFlow<HandedOffSaveOffer?> = currentHandedOffSave.asStateFlow()

    constructor(
        application: Application,
        storage: ProfileStorage,
        scope: CoroutineScope,
        worker: CoroutineDispatcher,
        attachVault: ((MobileVault) -> Unit)? = null,
    ) : this(
        scope = scope,
        worker = worker,
        openBackend = {
            val vault = MobileVault.open(
                storage.directory.absolutePath,
                AndroidVaultKeyStore(application, storage),
            )
            MobileVaultBackend(vault)
        },
        clipboardPlatform = AndroidSecretClipboardPlatform(application),
        attachVault = attachVault?.let { hook ->
            { backend -> backend.mobileVault?.let(hook) }
        },
    )

    init {
        scope.launch {
            val opened = try {
                withContext(worker) {
                    val backend = openBackend()
                    nativeVault = backend.mobileVault
                    val script = backend.loginFieldsScript()
                    val entries = backend.entries("")
                    val neverSaves = backend.neverSaves()
                    val autofillEnabled = backend.autofillEnabled()
                    OpenedVault(backend, script, entries, neverSaves, autofillEnabled)
                }
            } catch (error: Exception) {
                currentState.value = PasswordsUiState(
                    loading = false,
                    unavailable = error.message ?: "Could not open Passwords vault.",
                )
                ready.complete(null)
                return@launch
            }

            bridge = WebViewLoginBridge(opened.script)
            ready.complete(opened.backend)
            currentState.update {
                it.copy(
                    entries = opened.entries,
                    neverSaves = opened.neverSaves,
                    autofillEnabled = opened.autofillEnabled,
                    loading = false,
                    unavailable = null,
                    error = null,
                )
            }
            if (opened.autofillEnabled) {
                registrations.values.forEach { registration ->
                    if (registration.handle == null) {
                        attachRegistration(registration)
                    }
                }
            }
            attachVault?.let { hook ->
                withContext(worker) { hook(opened.backend) }
            }
        }
    }

    fun closeVault() {
        nativeVault?.close()
        nativeVault = null
    }

    @MainThread
    fun stop() {
        foreground = false
        secretClipboard.close()
        sweepJob?.cancel()
    }

    @MainThread
    fun setForeground(isForeground: Boolean) {
        foreground = isForeground
        if (isForeground) {
            secretClipboard.onForeground()
        }
    }

    override fun allocateSurfaceId(): Long = surfaceIds.incrementAndGet()

    @MainThread
    override fun registerSurface(surfaceId: Long, webView: WebView, committedUrl: () -> String?) {
        registerSurfaceInternal(surfaceId, webView, committedUrl)
    }

    internal fun registerSurfaceForTest(surfaceId: Long, committedUrl: () -> String?) {
        registerSurfaceInternal(surfaceId, null, committedUrl)
    }

    private fun registerSurfaceInternal(
        surfaceId: Long,
        webView: WebView?,
        committedUrl: () -> String?,
    ) {
        val existing = registrations.remove(surfaceId)
        existing?.handle?.detach()
        val registration = SurfaceRegistration(surfaceId, webView, committedUrl)
        registrations[surfaceId] = registration
        activeSurfaces.add(surfaceId)
        if (bridge != null && currentState.value.autofillEnabled) {
            attachRegistration(registration)
        }
    }

    @MainThread
    override fun onNewDocument(surfaceId: Long) {
        registrations[surfaceId]?.handle?.onNewDocument()
        if (!currentState.value.autofillEnabled) return
        scope.launch {
            val backend = ready.await() ?: return@launch
            val state = withContext(worker) { backend.onNewDocument(surfaceId.toULong()) }
            if (currentState.value.autofillEnabled) {
                publishSurfaceState(surfaceId, state)
            }
        }
    }

    @MainThread
    override fun unregisterSurface(surfaceId: Long, webView: WebView, scriptClosed: Boolean) {
        val registration = registrations.remove(surfaceId)
        registration?.handle?.detach()
        handleSurfaceClosed(surfaceId, scriptClosed)
    }

    fun setAutofillEnabled(enabled: Boolean) {
        val generation = ++autofillGeneration
        scope.launch {
            val backend = ready.await() ?: return@launch
            try {
                withContext(worker) { backend.setAutofillEnabled(enabled) }
            } catch (error: Exception) {
                if (generation == autofillGeneration) {
                    currentState.update {
                        it.copy(error = error.message ?: "Could not update autofill setting.")
                    }
                }
                return@launch
            }
            if (generation != autofillGeneration) return@launch
            currentState.update { it.copy(autofillEnabled = enabled, error = null) }
            if (!enabled) {
                registrations.values.forEach { registration ->
                    registration.handle?.detach()
                    registration.handle = null
                }
                currentSurfaces.value = emptyMap()
                currentHandedOffSave.value = null
                sweepDeadlines.clear()
                rescheduleSweep()
            } else {
                if (bridge != null) {
                    registrations.values.forEach { registration ->
                        if (registration.handle == null) {
                            attachRegistration(registration)
                        }
                    }
                }
                val refreshed = withContext(worker) { backend.refreshSurfaces() }
                if (generation == autofillGeneration && currentState.value.autofillEnabled) {
                    for (state in refreshed) {
                        val id = state.surfaceId.toLong()
                        if (activeSurfaces.contains(id) && currentHandedOffSave.value?.surfaceId != id) {
                            publishSurfaceState(id, state)
                        }
                    }
                }
            }
        }
    }

    internal fun handleSurfaceClosed(surfaceId: Long, scriptClosed: Boolean) {
        activeSurfaces.remove(surfaceId)
        currentSurfaces.update { it - surfaceId }
        scope.launch {
            val backend = ready.await() ?: return@launch
            if (scriptClosed && currentState.value.autofillEnabled) {
                val offer = withContext(worker) { backend.onPopupScriptClose(surfaceId.toULong()) }
                if (offer != null && currentState.value.autofillEnabled) {
                    val previous = currentHandedOffSave.value
                    if (previous != null && previous.surfaceId != surfaceId) {
                        sweepDeadlines.remove(previous.surfaceId)
                        withContext(worker) { backend.dropSurface(previous.surfaceId.toULong()) }
                    }
                    currentHandedOffSave.value = HandedOffSaveOffer(surfaceId, offer)
                    noteDeadline(surfaceId, clockMs() + OFFER_SWEEP_MS)
                } else {
                    sweepDeadlines.remove(surfaceId)
                    withContext(worker) { backend.dropSurface(surfaceId.toULong()) }
                    rescheduleSweep()
                }
            } else {
                sweepDeadlines.remove(surfaceId)
                withContext(worker) { backend.dropSurface(surfaceId.toULong()) }
                rescheduleSweep()
            }
        }
    }

    internal fun handleBridgeFields(surfaceId: Long, event: LoginBridgeEvent.Fields) {
        activeSurfaces.add(surfaceId)
        if (!currentState.value.autofillEnabled) return
        scope.launch {
            val backend = ready.await() ?: return@launch
            if (!currentState.value.autofillEnabled) return@launch
            val state = withContext(worker) {
                backend.onFields(
                    surfaceId = surfaceId.toULong(),
                    committedUrl = event.committedUrl,
                    username = event.username,
                    password = event.password,
                    asksPassword = event.asksPassword,
                )
            }
            if (currentState.value.autofillEnabled) {
                publishSurfaceState(surfaceId, state)
            }
        }
    }

    internal fun handleBridgeSent(surfaceId: Long, event: LoginBridgeEvent.Sent) {
        if (!currentState.value.autofillEnabled) return
        scope.launch {
            val backend = ready.await() ?: return@launch
            if (!currentState.value.autofillEnabled) return@launch
            withContext(worker) {
                backend.onSent(
                    surfaceId = surfaceId.toULong(),
                    committedUrl = event.committedUrl,
                    origin = event.origin,
                    username = event.username,
                    password = event.password,
                )
            }
            if (currentState.value.autofillEnabled) {
                noteDeadline(surfaceId, clockMs() + SENT_PATIENCE_SWEEP_MS)
            }
        }
    }

    fun pickLogin(surfaceId: Long, offerId: ULong, index: Int) {
        scope.launch {
            val backend = ready.await() ?: return@launch
            val payload = try {
                withContext(worker) {
                    backend.pickLogin(surfaceId.toULong(), offerId, index.toUInt())
                }
            } catch (error: Exception) {
                currentState.update { it.copy(error = error.message ?: "Could not fill login.") }
                return@launch
            }
            val delivered = deliverFillOverride?.invoke(surfaceId, payload)
                ?: registrations[surfaceId]?.handle?.fill(payload.origin, payload.username, payload.password)
                ?: false
            if (!delivered) {
                currentState.update { it.copy(error = "The page changed before the login could be filled.") }
            }
        }
    }

    fun answerSave(surfaceId: Long, offerId: ULong, decision: VaultSaveDecision) {
        scope.launch {
            val backend = ready.await() ?: return@launch
            val updated = try {
                withContext(worker) {
                    backend.answerSave(surfaceId.toULong(), offerId, decision)
                }
            } catch (error: Exception) {
                currentState.update { it.copy(error = error.message ?: "Could not save login.") }
                return@launch
            }
            val handedOff = currentHandedOffSave.value
            if (handedOff?.surfaceId == surfaceId) {
                currentHandedOffSave.value = null
                sweepDeadlines.remove(surfaceId)
                withContext(worker) { backend.dropSurface(surfaceId.toULong()) }
                rescheduleSweep()
            } else {
                publishSurfaceState(surfaceId, updated)
            }
            if (decision == VaultSaveDecision.SAVE || decision == VaultSaveDecision.NEVER) {
                reloadList(backend, currentState.value.query)
            }
        }
    }

    fun searchPasswords(query: String) {
        val generation = ++searchGeneration
        currentState.update { it.copy(query = query, error = null) }
        scope.launch {
            val backend = ready.await() ?: return@launch
            try {
                val (entries, neverSaves) = withContext(worker) {
                    backend.entries(query) to backend.neverSaves()
                }
                if (generation == searchGeneration) {
                    currentState.update {
                        it.copy(
                            entries = entries,
                            neverSaves = neverSaves,
                            loading = false,
                            error = null,
                        )
                    }
                }
            } catch (error: Exception) {
                if (generation == searchGeneration) {
                    currentState.update { it.copy(error = error.message ?: "Could not load passwords.") }
                }
            }
        }
    }

    fun refreshPasswords() {
        searchPasswords(currentState.value.query)
    }

    fun onSyncedLoginsChanged() {
        val generation = ++searchGeneration
        val query = currentState.value.query
        scope.launch {
            val backend = ready.await() ?: return@launch
            try {
                val shouldRefreshSurfaces = currentState.value.autofillEnabled
                val (entries, neverSaves, refreshed) = withContext(worker) {
                    Triple(
                        backend.entries(query),
                        backend.neverSaves(),
                        if (shouldRefreshSurfaces) backend.refreshSurfaces() else emptyList(),
                    )
                }
                if (generation == searchGeneration) {
                    currentState.update {
                        it.copy(
                            entries = entries,
                            neverSaves = neverSaves,
                            loading = false,
                            error = null,
                        )
                    }
                }
                if (currentState.value.autofillEnabled) {
                    for (state in refreshed) {
                        val id = state.surfaceId.toLong()
                        if (activeSurfaces.contains(id) && currentHandedOffSave.value?.surfaceId != id) {
                            publishSurfaceState(id, state)
                        }
                    }
                }
            } catch (error: Exception) {
                if (generation == searchGeneration) {
                    currentState.update { it.copy(error = error.message ?: "Could not load passwords.") }
                }
            }
        }
    }

    suspend fun revealPassword(id: Long): Result<String> {
        val backend = ready.await()
            ?: return Result.failure(IllegalStateException(currentState.value.unavailable ?: "Passwords vault is unavailable."))
        return try {
            val secret = withContext(worker) { backend.revealPassword(id) }
            Result.success(secret)
        } catch (error: Exception) {
            Result.failure(error)
        }
    }

    suspend fun copyPassword(id: Long): Result<Unit> {
        val revealed = revealPassword(id)
        val secret = revealed.getOrElse { return Result.failure(it) }
        copySecret(secret)
        return Result.success(Unit)
    }

    fun copySecret(secret: String) {
        secretClipboard.copy(secret)
    }

    suspend fun addPassword(origin: String, username: String, password: String): Result<VaultLoginEntry> {
        val backend = ready.await()
            ?: return Result.failure(IllegalStateException(currentState.value.unavailable ?: "Passwords vault is unavailable."))
        return try {
            val created = withContext(worker) { backend.add(origin, username, password) }
            reloadList(backend, currentState.value.query)
            Result.success(created)
        } catch (error: Exception) {
            Result.failure(error)
        }
    }

    suspend fun updatePassword(
        id: Long,
        origin: String,
        username: String,
        password: String?,
    ): Result<VaultLoginEntry> {
        val backend = ready.await()
            ?: return Result.failure(IllegalStateException(currentState.value.unavailable ?: "Passwords vault is unavailable."))
        return try {
            val updated = withContext(worker) { backend.update(id, origin, username, password) }
            reloadList(backend, currentState.value.query)
            Result.success(updated)
        } catch (error: Exception) {
            Result.failure(error)
        }
    }

    suspend fun deletePassword(id: Long): Result<ULong> {
        val backend = ready.await()
            ?: return Result.failure(IllegalStateException(currentState.value.unavailable ?: "Passwords vault is unavailable."))
        return try {
            val token = withContext(worker) { backend.delete(id) }
            reloadList(backend, currentState.value.query)
            Result.success(token)
        } catch (error: Exception) {
            Result.failure(error)
        }
    }

    suspend fun undoDelete(token: ULong): Result<VaultLoginEntry> {
        val backend = ready.await()
            ?: return Result.failure(IllegalStateException(currentState.value.unavailable ?: "Passwords vault is unavailable."))
        return try {
            val restored = withContext(worker) { backend.restore(token) }
            reloadList(backend, currentState.value.query)
            Result.success(restored)
        } catch (error: Exception) {
            Result.failure(error)
        }
    }

    suspend fun removeNeverSave(origin: String): Result<Unit> {
        val backend = ready.await()
            ?: return Result.failure(IllegalStateException(currentState.value.unavailable ?: "Passwords vault is unavailable."))
        return try {
            withContext(worker) { backend.allowSave(origin) }
            reloadList(backend, currentState.value.query)
            Result.success(Unit)
        } catch (error: Exception) {
            Result.failure(error)
        }
    }

    suspend fun exportCsvToFd(pfd: ParcelFileDescriptor): Result<UInt> {
        val backend = ready.await()
        if (backend == null) {
            runCatching { pfd.close() }
            return Result.failure(IllegalStateException(currentState.value.unavailable ?: "Passwords vault is unavailable."))
        }
        return try {
            val count = withContext(worker) {
                val fd = pfd.detachFd()
                backend.exportCsvFd(fd)
            }
            Result.success(count)
        } catch (error: Exception) {
            Result.failure(error)
        }
    }

    suspend fun previewCsvImport(csvBytes: ByteArray): Result<VaultCsvImportPreview> {
        val backend = ready.await()
            ?: return Result.failure(IllegalStateException(currentState.value.unavailable ?: "Passwords vault is unavailable."))
        return try {
            val preview = withContext(worker) { backend.previewCsvImport(csvBytes) }
            Result.success(preview)
        } catch (error: Exception) {
            Result.failure(error)
        }
    }

    suspend fun importCsv(
        csvBytes: ByteArray,
        policy: VaultCsvConflictPolicy,
    ): Result<VaultCsvImportOutcome> {
        val backend = ready.await()
            ?: return Result.failure(IllegalStateException(currentState.value.unavailable ?: "Passwords vault is unavailable."))
        return try {
            val outcome = withContext(worker) { backend.importCsv(csvBytes, policy) }
            reloadList(backend, currentState.value.query)
            Result.success(outcome)
        } catch (error: Exception) {
            Result.failure(error)
        }
    }

    fun clearError() {
        currentState.update { it.copy(error = null) }
    }

    internal suspend fun runSweepNow() {
        val backend = ready.await() ?: return
        val changed = withContext(worker) { backend.sweep() }
        val now = clockMs()
        val expiredSurfaces = sweepDeadlines.filterValues { it <= now }.keys.toList()
        expiredSurfaces.forEach { sweepDeadlines.remove(it) }
        for (state in changed) {
            val id = state.surfaceId.toLong()
            val handedOff = currentHandedOffSave.value
            if (handedOff?.surfaceId == id) {
                val updatedOffer = state.saveOffer
                if (updatedOffer == null) {
                    currentHandedOffSave.value = null
                    sweepDeadlines.remove(id)
                    withContext(worker) { backend.dropSurface(id.toULong()) }
                } else {
                    currentHandedOffSave.value = HandedOffSaveOffer(id, updatedOffer)
                }
            } else if (registrations.containsKey(id) || currentSurfaces.value.containsKey(id)) {
                publishSurfaceState(id, state)
            }
        }
        rescheduleSweep()
    }

    private fun attachRegistration(registration: SurfaceRegistration) {
        val surfaceId = registration.surfaceId
        val onFields: (LoginBridgeEvent.Fields) -> Unit = { event -> handleBridgeFields(surfaceId, event) }
        val onSent: (LoginBridgeEvent.Sent) -> Unit = { event -> handleBridgeSent(surfaceId, event) }
        attachBridgeOverride?.let { override ->
            registration.handle = override(surfaceId, registration.committedUrl, onFields, onSent)
            return
        }
        val activeBridge = bridge ?: return
        val webView = registration.webView ?: return
        val handle = activeBridge.attach(
            webView = webView,
            committedUrl = registration.committedUrl,
            onFields = onFields,
            onSent = onSent,
        )
        registration.handle = object : LoginBridgeHandle {
            override fun onNewDocument() = handle.onNewDocument()
            override fun fill(origin: String, username: String, password: String): Boolean =
                handle.fill(origin, username, password)
            override fun detach() = handle.detach(webView)
        }
    }

    private fun publishSurfaceState(surfaceId: Long, state: SurfaceLoginState) {
        if (state.usernames.isEmpty() && state.locked == null && state.saveOffer == null) {
            currentSurfaces.update { it - surfaceId }
            sweepDeadlines.remove(surfaceId)
        } else {
            currentSurfaces.update { it + (surfaceId to state) }
            if (state.saveOffer != null) {
                noteDeadline(surfaceId, clockMs() + OFFER_SWEEP_MS)
                return
            }
        }
        rescheduleSweep()
    }

    private suspend fun reloadList(backend: VaultBackend, query: String) {
        val (entries, neverSaves) = withContext(worker) {
            backend.entries(query) to backend.neverSaves()
        }
        currentState.update {
            it.copy(
                entries = entries,
                neverSaves = neverSaves,
                loading = false,
                error = null,
            )
        }
    }

    private fun noteDeadline(surfaceId: Long, deadlineMs: Long) {
        val existing = sweepDeadlines[surfaceId]
        if (existing == null || deadlineMs < existing) {
            sweepDeadlines[surfaceId] = deadlineMs
        }
        rescheduleSweep()
    }

    private fun rescheduleSweep() {
        sweepJob?.cancel()
        sweepJob = null
        val nextDeadline = sweepDeadlines.values.minOrNull() ?: return
        val waitMs = (nextDeadline - clockMs()).coerceAtLeast(100L)
        sweepJob = scope.launch {
            delay(waitMs)
            runSweepNow()
        }
    }

    companion object {
        internal const val SENT_PATIENCE_SWEEP_MS = 60_500L
        internal const val OFFER_SWEEP_MS = 300_500L
    }
}
