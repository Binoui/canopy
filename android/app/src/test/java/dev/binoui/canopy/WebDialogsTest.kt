package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.ViewKey

class WebDialogsTest {
    @Test
    fun jsDialogsAndHttpAuthSettleExactlyOnce() {
        val owner = DialogOwner.Page(ViewKey(1uL))
        val published = mutableListOf<WebDialog?>()
        val dialogs = WebDialogs(isOwnerActive = { it == owner }, publish = { published.add(it) })

        val events = mutableListOf<String>()
        dialogs.showAlert(
            owner = owner,
            origin = "https://example.test",
            message = "Hello",
            confirm = { events.add("alert:confirm") },
            cancel = { events.add("alert:cancel") },
        )
        val alert = published.last() as WebDialog.Alert
        dialogs.answer(alert.id + 99, WebDialogAnswer.Confirm)
        assertTrue(events.isEmpty())
        dialogs.answer(alert.id, WebDialogAnswer.Confirm)
        dialogs.answer(alert.id, WebDialogAnswer.Dismiss)
        assertEquals(listOf("alert:confirm"), events)
        assertNull(published.last())

        dialogs.showConfirm(
            owner = owner,
            origin = "https://example.test",
            message = "Continue?",
            confirm = { events.add("confirm:ok") },
            cancel = { events.add("confirm:cancel") },
        )
        val confirm = published.last() as WebDialog.Confirm
        dialogs.answer(confirm.id, WebDialogAnswer.Dismiss)
        assertEquals(listOf("alert:confirm", "confirm:cancel"), events)

        dialogs.showPrompt(
            owner = owner,
            origin = "https://example.test",
            message = "Name?",
            defaultValue = "Ada",
            confirm = { events.add("prompt:$it") },
            cancel = { events.add("prompt:cancel") },
        )
        val prompt = published.last() as WebDialog.Prompt
        dialogs.answer(prompt.id, WebDialogAnswer.Prompt("Grace"))
        assertEquals("prompt:Grace", events.last())

        dialogs.showBeforeUnload(
            owner = owner,
            origin = "https://example.test",
            message = "Unsaved",
            confirm = { events.add("leave") },
            cancel = { events.add("stay") },
        )
        val beforeUnload = published.last() as WebDialog.BeforeUnload
        dialogs.answer(beforeUnload.id, WebDialogAnswer.Confirm)
        assertEquals("leave", events.last())

        dialogs.showHttpAuth(
            owner = owner,
            origin = "https://router.local",
            host = "router.local",
            realm = "Admin",
            proceed = { u, p -> events.add("auth:$u:$p") },
            cancel = { events.add("auth:cancel") },
        )
        val auth = published.last() as WebDialog.HttpAuth
        dialogs.answer(auth.id, WebDialogAnswer.HttpAuth("admin", "secret"))
        assertEquals("auth:admin:secret", events.last())
        assertNull(published.last())
    }

    @Test
    fun inactiveOwnerCancelsImmediatelyWithoutPublishing() {
        val active = DialogOwner.Page(ViewKey(1uL))
        val inactive = DialogOwner.Page(ViewKey(2uL))
        val published = mutableListOf<WebDialog?>()
        val dialogs = WebDialogs(isOwnerActive = { it == active }, publish = { published.add(it) })

        var cancelled = 0
        dialogs.showAlert(inactive, "https://example.test", "Hi", confirm = {}, cancel = { cancelled++ })
        dialogs.showHttpAuth(inactive, "https://example.test", "example.test", "", proceed = { _, _ -> }, cancel = { cancelled++ })
        dialogs.showLocalSslWarning(
            owner = inactive,
            origin = "https://localhost:8443",
            url = "https://localhost:8443/",
            host = "localhost",
            primaryError = 3,
            proceed = {},
            cancel = { report -> if (!report) cancelled++ },
        )

        assertEquals(3, cancelled)
        assertTrue(published.isEmpty())
    }

    @Test
    fun localSslWarningDistinguishesUserCancelFromLifecycleCancel() {
        val pageOwner = DialogOwner.Page(ViewKey(1uL))
        val popupOwner = DialogOwner.Popup(7L)
        val published = mutableListOf<WebDialog?>()
        val dialogs = WebDialogs(isOwnerActive = { true }, publish = { published.add(it) })

        val outcomes = mutableListOf<String>()
        dialogs.showLocalSslWarning(
            owner = pageOwner,
            origin = "https://192.168.1.1",
            url = "https://192.168.1.1/",
            host = "192.168.1.1",
            primaryError = 3,
            proceed = { outcomes.add("page:proceed") },
            cancel = { report -> outcomes.add("page:cancel:$report") },
        )
        dialogs.showLocalSslWarning(
            owner = popupOwner,
            origin = "https://localhost:8443",
            url = "https://localhost:8443/",
            host = "localhost",
            primaryError = 1,
            proceed = { outcomes.add("popup:proceed") },
            cancel = { report -> outcomes.add("popup:cancel:$report") },
        )

        dialogs.cancelOwner(popupOwner)
        assertEquals(listOf("popup:cancel:false"), outcomes)

        val pageSsl = published.last() as WebDialog.LocalSslWarning
        dialogs.answer(pageSsl.id, WebDialogAnswer.Dismiss)
        assertEquals(listOf("popup:cancel:false", "page:cancel:true"), outcomes)
        assertNull(published.last())
    }

    @Test
    fun closeCancelsEveryQueuedDialog() {
        val owner = DialogOwner.Page(ViewKey(1uL))
        var current: WebDialog? = null
        val dialogs = WebDialogs(isOwnerActive = { true }, publish = { current = it })

        var settled = 0
        dialogs.showAlert(owner, "https://a.test", "1", confirm = {}, cancel = { settled++ })
        dialogs.showConfirm(owner, "https://a.test", "2", confirm = {}, cancel = { settled++ })
        dialogs.showPrompt(owner, "https://a.test", "3", "", confirm = {}, cancel = { settled++ })
        dialogs.showHttpAuth(owner, "https://a.test", "a.test", "r", proceed = { _, _ -> }, cancel = { settled++ })

        dialogs.close()
        assertEquals(4, settled)
        assertNull(current)
    }
}
