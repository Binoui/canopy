package dev.binoui.canopy

import androidx.annotation.MainThread
import uniffi.canopy_android.ViewKey

internal sealed interface DialogOwner {
    data class Page(val view: ViewKey) : DialogOwner
    data class Popup(val id: Long) : DialogOwner
}

internal sealed interface WebDialog {
    val id: Long
    val origin: String

    data class Alert(
        override val id: Long,
        override val origin: String,
        val message: String,
    ) : WebDialog

    data class Confirm(
        override val id: Long,
        override val origin: String,
        val message: String,
    ) : WebDialog

    data class Prompt(
        override val id: Long,
        override val origin: String,
        val message: String,
        val defaultValue: String,
    ) : WebDialog

    data class BeforeUnload(
        override val id: Long,
        override val origin: String,
        val message: String,
    ) : WebDialog

    data class HttpAuth(
        override val id: Long,
        override val origin: String,
        val host: String,
        val realm: String,
    ) : WebDialog

    data class LocalSslWarning(
        override val id: Long,
        override val origin: String,
        val url: String,
        val host: String,
        val primaryError: Int,
    ) : WebDialog
}

internal sealed interface WebDialogAnswer {
    data object Dismiss : WebDialogAnswer
    data object Confirm : WebDialogAnswer
    data class Prompt(val value: String) : WebDialogAnswer
    data class HttpAuth(val username: String, val password: String) : WebDialogAnswer
    data object ProceedSsl : WebDialogAnswer
}

@MainThread
internal class WebDialogs(
    private val isOwnerActive: (DialogOwner) -> Boolean,
    private val publish: (WebDialog?) -> Unit,
) {
    private sealed class PendingDialog(
        val id: Long,
        val owner: DialogOwner,
        val dialog: WebDialog,
    ) {
        abstract fun settle(answer: WebDialogAnswer)
        abstract fun cancelFromLifecycle()

        class JsBoolean(
            id: Long,
            owner: DialogOwner,
            dialog: WebDialog,
            private val once: Once<Boolean>,
        ) : PendingDialog(id, owner, dialog) {
            override fun settle(answer: WebDialogAnswer) {
                once.finish(answer is WebDialogAnswer.Confirm)
            }

            override fun cancelFromLifecycle() {
                once.finish(false)
            }
        }

        class JsPrompt(
            id: Long,
            owner: DialogOwner,
            dialog: WebDialog.Prompt,
            private val once: Once<String?>,
        ) : PendingDialog(id, owner, dialog) {
            override fun settle(answer: WebDialogAnswer) {
                val value = (answer as? WebDialogAnswer.Prompt)?.value
                once.finish(value)
            }

            override fun cancelFromLifecycle() {
                once.finish(null)
            }
        }

        class HttpAuth(
            id: Long,
            owner: DialogOwner,
            dialog: WebDialog.HttpAuth,
            private val once: Once<Pair<String, String>?>,
        ) : PendingDialog(id, owner, dialog) {
            override fun settle(answer: WebDialogAnswer) {
                val credentials = (answer as? WebDialogAnswer.HttpAuth)?.let { it.username to it.password }
                once.finish(credentials)
            }

            override fun cancelFromLifecycle() {
                once.finish(null)
            }
        }

        class LocalSsl(
            id: Long,
            owner: DialogOwner,
            dialog: WebDialog.LocalSslWarning,
            private val once: Once<SslDecision>,
        ) : PendingDialog(id, owner, dialog) {
            override fun settle(answer: WebDialogAnswer) {
                val decision = if (answer is WebDialogAnswer.ProceedSsl) {
                    SslDecision.PROCEED
                } else {
                    SslDecision.CANCEL_AND_REPORT
                }
                once.finish(decision)
            }

            override fun cancelFromLifecycle() {
                once.finish(SslDecision.CANCEL_SILENT)
            }
        }
    }

    private enum class SslDecision {
        PROCEED,
        CANCEL_AND_REPORT,
        CANCEL_SILENT,
    }

    private var nextId = 0L
    private val queue = ArrayDeque<PendingDialog>()

    fun showAlert(
        owner: DialogOwner,
        origin: String,
        message: String,
        confirm: () -> Unit,
        cancel: () -> Unit,
    ) {
        val once = Once<Boolean> { ok -> if (ok) confirm() else cancel() }
        if (!isOwnerActive(owner)) {
            once.finish(false)
            return
        }
        val id = ++nextId
        queue.addLast(
            PendingDialog.JsBoolean(
                id = id,
                owner = owner,
                dialog = WebDialog.Alert(id = id, origin = origin, message = message),
                once = once,
            ),
        )
        publishFront()
    }

    fun showConfirm(
        owner: DialogOwner,
        origin: String,
        message: String,
        confirm: () -> Unit,
        cancel: () -> Unit,
    ) {
        val once = Once<Boolean> { ok -> if (ok) confirm() else cancel() }
        if (!isOwnerActive(owner)) {
            once.finish(false)
            return
        }
        val id = ++nextId
        queue.addLast(
            PendingDialog.JsBoolean(
                id = id,
                owner = owner,
                dialog = WebDialog.Confirm(id = id, origin = origin, message = message),
                once = once,
            ),
        )
        publishFront()
    }

    fun showPrompt(
        owner: DialogOwner,
        origin: String,
        message: String,
        defaultValue: String,
        confirm: (String) -> Unit,
        cancel: () -> Unit,
    ) {
        val once = Once<String?> { value -> if (value != null) confirm(value) else cancel() }
        if (!isOwnerActive(owner)) {
            once.finish(null)
            return
        }
        val id = ++nextId
        queue.addLast(
            PendingDialog.JsPrompt(
                id = id,
                owner = owner,
                dialog = WebDialog.Prompt(
                    id = id,
                    origin = origin,
                    message = message,
                    defaultValue = defaultValue,
                ),
                once = once,
            ),
        )
        publishFront()
    }

    fun showBeforeUnload(
        owner: DialogOwner,
        origin: String,
        message: String,
        confirm: () -> Unit,
        cancel: () -> Unit,
    ) {
        val once = Once<Boolean> { leave -> if (leave) confirm() else cancel() }
        if (!isOwnerActive(owner)) {
            once.finish(false)
            return
        }
        val id = ++nextId
        queue.addLast(
            PendingDialog.JsBoolean(
                id = id,
                owner = owner,
                dialog = WebDialog.BeforeUnload(id = id, origin = origin, message = message),
                once = once,
            ),
        )
        publishFront()
    }

    fun showHttpAuth(
        owner: DialogOwner,
        origin: String,
        host: String,
        realm: String,
        proceed: (String, String) -> Unit,
        cancel: () -> Unit,
    ) {
        val once = Once<Pair<String, String>?> { creds ->
            if (creds != null) proceed(creds.first, creds.second) else cancel()
        }
        if (!isOwnerActive(owner)) {
            once.finish(null)
            return
        }
        val id = ++nextId
        queue.addLast(
            PendingDialog.HttpAuth(
                id = id,
                owner = owner,
                dialog = WebDialog.HttpAuth(
                    id = id,
                    origin = origin,
                    host = host,
                    realm = realm,
                ),
                once = once,
            ),
        )
        publishFront()
    }

    fun showLocalSslWarning(
        owner: DialogOwner,
        origin: String,
        url: String,
        host: String,
        primaryError: Int,
        proceed: () -> Unit,
        cancel: (reportFailure: Boolean) -> Unit,
    ) {
        val once = Once<SslDecision> { decision ->
            when (decision) {
                SslDecision.PROCEED -> proceed()
                SslDecision.CANCEL_AND_REPORT -> cancel(true)
                SslDecision.CANCEL_SILENT -> cancel(false)
            }
        }
        if (!isOwnerActive(owner)) {
            once.finish(SslDecision.CANCEL_SILENT)
            return
        }
        val id = ++nextId
        queue.addLast(
            PendingDialog.LocalSsl(
                id = id,
                owner = owner,
                dialog = WebDialog.LocalSslWarning(
                    id = id,
                    origin = origin,
                    url = url,
                    host = host,
                    primaryError = primaryError,
                ),
                once = once,
            ),
        )
        publishFront()
    }

    fun answer(id: Long, answer: WebDialogAnswer) {
        val front = queue.firstOrNull() ?: return
        if (front.id != id) return
        queue.removeFirst()
        front.settle(answer)
        publishFront()
    }

    fun cancelOwner(owner: DialogOwner) {
        val removed = mutableListOf<PendingDialog>()
        val iterator = queue.iterator()
        while (iterator.hasNext()) {
            val next = iterator.next()
            if (next.owner == owner) {
                iterator.remove()
                removed.add(next)
            }
        }
        if (removed.isEmpty()) return
        for (pending in removed) {
            pending.cancelFromLifecycle()
        }
        publishFront()
    }

    fun close() {
        val active = queue.toList()
        queue.clear()
        for (pending in active) {
            pending.cancelFromLifecycle()
        }
        publish(null)
    }

    private fun publishFront() {
        publish(queue.firstOrNull()?.dialog)
    }
}
