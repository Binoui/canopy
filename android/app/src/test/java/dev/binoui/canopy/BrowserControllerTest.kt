package dev.binoui.canopy

import java.time.Instant
import java.time.ZoneId
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.CaptureTicket
import uniffi.canopy_android.DocumentKey
import uniffi.canopy_android.PageId
import uniffi.canopy_android.ViewKey

class BrowserControllerTest {
    @Test
    fun closingDrainsAcceptedWritesAndRejectsLateCallbacks() = runBlocking {
        val mailbox = OrderedMailbox<BrowserInput>()
        mailbox.send(BrowserInput.Resume)
        mailbox.send(BrowserInput.DetachHost)
        mailbox.close()
        assertFalse(mailbox.send(BrowserInput.Incoming("https://late.example")))
        val received = mutableListOf<BrowserInput>()
        withTimeout(5_000) { mailbox.receiveAll { received.add(it) } }
        assertEquals(listOf(BrowserInput.Resume, BrowserInput.DetachHost), received)
    }

    @Test
    fun mailboxKeepsInputsInOrderWhileTheStoreIsBusy() = runBlocking {
        val mailbox = OrderedMailbox<BrowserInput>()
        val firstReceived = CompletableDeferred<Unit>()
        val resumeFinished = CompletableDeferred<Unit>()
        val allReceived = CompletableDeferred<List<BrowserInput>>()
        val inputs = listOf(
            BrowserInput.LocalZone(localZone(ZoneId.of("UTC"), Instant.parse("2026-04-01T12:00:00Z"))),
            BrowserInput.Resume,
            BrowserInput.Address("example.org", AddressScope.NewTree),
            BrowserInput.DetachHost,
        )
        val worker = launch {
            val handled = mutableListOf<BrowserInput>()
            mailbox.receiveAll { input ->
                if (handled.isEmpty()) {
                    firstReceived.complete(Unit)
                    resumeFinished.await()
                }
                handled.add(input)
                if (handled.size == inputs.size) allReceived.complete(handled.toList())
            }
        }

        try {
            mailbox.send(inputs.first())
            withTimeout(5_000) { firstReceived.await() }
            inputs.drop(1).forEach(mailbox::send)
            resumeFinished.complete(Unit)
            assertEquals(inputs, withTimeout(5_000) { allReceived.await() })
        } finally {
            worker.cancel()
        }
    }

    @Test
    fun replayLineRedactsPrivateCapturePayloads() {
        val doc = DocumentKey(ViewKey(3uL), PageId("01ARZ3NDEKTSV4RRFFQ69G5FAV"), 7uL)
        val secretBody = "CONFIDENTIAL_MEDICAL_RECORD_42"
        val secretTitle = "Private Patient Portal"
        val secretCitation = "https://portal.example/records#secret-9"
        val payload = """{"document_url":"https://portal.example/records","title":"$secretTitle","text":"$secretBody","citation_url":"$secretCitation","blocked":false}"""

        val capturedLine = BrowserInput.Captured(
            ticket = CaptureTicket(doc, "https://portal.example/records", 19uL),
            rawJson = payload,
        ).replayLine()
        assertFalse(capturedLine.contains(secretBody))
        assertFalse(capturedLine.contains(secretTitle))
        assertFalse(capturedLine.contains(secretCitation))
        assertTrue(capturedLine.contains("serial=19"))
        assertTrue(capturedLine.contains("bytes=${payload.length}"))

        val selectionLine = BrowserInput.RememberSelection(
            document = doc,
            rawJson = payload,
        ).replayLine()
        assertFalse(selectionLine.contains(secretBody))
        assertFalse(selectionLine.contains(secretTitle))
        assertFalse(selectionLine.contains(secretCitation))
        assertTrue(selectionLine.contains("bytes=${payload.length}"))
    }

    @Test
    fun captureDeliveryGuardRejectsStaleEpochDeadSlotOrMismatchedUrl() {
        assertTrue(
            shouldDeliverCapture(
                alive = true,
                startEpoch = 4L,
                currentEpoch = 4L,
                expectedUrl = "https://example.org/post",
                currentUrl = "https://example.org/post",
            ),
        )
        assertFalse(
            shouldDeliverCapture(
                alive = false,
                startEpoch = 4L,
                currentEpoch = 4L,
                expectedUrl = "https://example.org/post",
                currentUrl = "https://example.org/post",
            ),
        )
        assertFalse(
            shouldDeliverCapture(
                alive = true,
                startEpoch = 4L,
                currentEpoch = 5L,
                expectedUrl = "https://example.org/post",
                currentUrl = "https://example.org/post",
            ),
        )
        assertFalse(
            shouldDeliverCapture(
                alive = true,
                startEpoch = 4L,
                currentEpoch = 4L,
                expectedUrl = "https://example.org/post",
                currentUrl = "https://example.org/other",
            ),
        )
        assertFalse(
            shouldDeliverCapture(
                alive = true,
                startEpoch = 4L,
                currentEpoch = 4L,
                expectedUrl = null,
                currentUrl = null,
            ),
        )
    }
}
