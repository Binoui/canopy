package dev.canopy

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Test
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.BrowserInput

class BrowserControllerTest {
    @Test
    fun mailboxKeepsInputsInOrderWhileTheStoreIsBusy() = runBlocking {
        val mailbox = OrderedMailbox<BrowserInput>()
        val firstReceived = CompletableDeferred<Unit>()
        val resumeFinished = CompletableDeferred<Unit>()
        val allReceived = CompletableDeferred<List<BrowserInput>>()
        val inputs = listOf(
            BrowserInput.Resume,
            BrowserInput.Address("example.org", AddressScope.NEW_TREE),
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
}
