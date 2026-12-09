package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WebViewLoginBridgeTest {
    @Test
    fun canonicalWebOriginNormalizesValidOriginsAndRejectsOthers() {
        assertEquals("https://example.org", canonicalWebOrigin("https://user:pw@Example.ORG:443/login?a=1#frag"))
        assertEquals("http://example.org", canonicalWebOrigin("http://example.org:80/a"))
        assertEquals("https://example.org:8443", canonicalWebOrigin("https://example.org:8443/oauth"))
        assertEquals("http://[::1]:8080", canonicalWebOrigin("http://[::1]:8080/sign-in"))
        assertEquals("http://127.0.0.1:9999", canonicalWebOrigin("http://127.0.0.1:9999"))

        assertNull(canonicalWebOrigin(null))
        assertNull(canonicalWebOrigin(""))
        assertNull(canonicalWebOrigin("   "))
        assertNull(canonicalWebOrigin("null"))
        assertNull(canonicalWebOrigin("about:blank"))
        assertNull(canonicalWebOrigin("javascript:alert(1)"))
        assertNull(canonicalWebOrigin("file:///etc/passwd"))
        assertNull(canonicalWebOrigin("data:text/html,hi"))
        assertNull(canonicalWebOrigin("not a uri"))
    }

    @Test
    fun parseLoginBridgeMessageHandlesValidAndInvalidEnvelopes() {
        val fields = parseLoginBridgeMessage(
            """{"t":"fields","nonce":"abc123","state":{"url":"https://example.org/login","username":true,"password":true,"asks":true}}""",
        )
        assertEquals(
            LoginBridgeMessage.Fields(
                nonce = "abc123",
                url = "https://example.org/login",
                username = true,
                password = true,
                asksPassword = true,
            ),
            fields,
        )

        val sent = parseLoginBridgeMessage(
            """{"t":"sent","nonce":"def456","origin":"https://example.org","username":"alice","password":"p\"a\\s\ns\u0021"}""",
        )
        assertEquals(
            LoginBridgeMessage.Sent(
                nonce = "def456",
                origin = "https://example.org",
                username = "alice",
                password = "p\"a\\s\ns!",
            ),
            sent,
        )

        assertNull(parseLoginBridgeMessage(null))
        assertNull(parseLoginBridgeMessage(""))
        assertNull(parseLoginBridgeMessage("not json"))
        assertNull(parseLoginBridgeMessage("""{"t":"fields","nonce":"","state":{"url":"https://a.test","username":true,"password":true,"asks":true}}"""))
        assertNull(parseLoginBridgeMessage("""{"t":"unknown","nonce":"abc"}"""))
        assertNull(parseLoginBridgeMessage("""{"t":"fields","nonce":"abc","state":{"url":"https://a.test","username":"yes","password":true,"asks":true}}"""))
        assertNull(parseLoginBridgeMessage("""{"t":"sent","nonce":"abc","origin":"https://a.test","username":"a"}"""))
        assertNull(parseLoginBridgeMessage("""{"t":"sent","nonce":"abc","origin":"https://a.test","username":"a","password":"b"} trailing"""))
        assertNull(parseLoginBridgeMessage(" ".repeat(20_000)))
    }

    @Test
    fun formatFillEnvelopeEscapesSpecialCharacters() {
        val envelope = formatFillEnvelope(
            nonce = "n-1",
            origin = "https://example.org",
            username = "a\"b\\c",
            password = "line1\nline2\t\u0007\u2028",
        )
        assertEquals(
            """{"t":"fill","nonce":"n-1","origin":"https://example.org","username":"a\"b\\c","password":"line1\nline2\t\u0007\u2028"}""",
            envelope,
        )
    }

    @Test
    fun sessionRejectsSubframesAndOriginMismatches() {
        val session = LoginBridgeSession()
        val replies = mutableListOf<String>()
        val msg = """{"t":"fields","nonce":"n1","state":{"url":"https://example.org/login","username":true,"password":true,"asks":true}}"""

        assertNull(
            session.onMessage(
                raw = msg,
                sourceOrigin = "https://example.org",
                isMainFrame = false,
                committedUrl = "https://example.org/login",
                reply = replies::add,
            ),
        )
        assertNull(
            session.onMessage(
                raw = msg,
                sourceOrigin = "https://evil.org",
                isMainFrame = true,
                committedUrl = "https://example.org/login",
                reply = replies::add,
            ),
        )
        assertNull(
            session.onMessage(
                raw = """{"t":"fields","nonce":"n1","state":{"url":"https://evil.org/login","username":true,"password":true,"asks":true}}""",
                sourceOrigin = "https://example.org",
                isMainFrame = true,
                committedUrl = "https://example.org/login",
                reply = replies::add,
            ),
        )
        assertNull(
            session.onMessage(
                raw = """{"t":"sent","nonce":"n1","origin":"https://evil.org","username":"alice","password":"pw"}""",
                sourceOrigin = "https://example.org",
                isMainFrame = true,
                committedUrl = "https://example.org/login",
                reply = replies::add,
            ),
        )
        assertNull(
            session.onMessage(
                raw = """{"t":"sent","nonce":"n1","origin":"https://example.org","username":"alice","password":""}""",
                sourceOrigin = "https://example.org",
                isMainFrame = true,
                committedUrl = "https://example.org/login",
                reply = replies::add,
            ),
        )
        assertFalse(session.fill("https://example.org", "alice", "pw", "https://example.org/login"))
        assertTrue(replies.isEmpty())
    }

    @Test
    fun sessionBindsNonceAndProxyAndRejectsStaleDocuments() {
        val session = LoginBridgeSession()
        val firstReplies = mutableListOf<String>()
        val staleReplies = mutableListOf<String>()
        val nextReplies = mutableListOf<String>()

        val firstEvent = session.onMessage(
            raw = """{"t":"fields","nonce":"doc-1","state":{"url":"https://example.org/login","username":true,"password":true,"asks":true}}""",
            sourceOrigin = "https://example.org",
            isMainFrame = true,
            committedUrl = "https://example.org/login",
            reply = firstReplies::add,
        )
        assertEquals(
            LoginBridgeEvent.Fields("https://example.org/login", true, true, true),
            firstEvent,
        )

        val rogueEvent = session.onMessage(
            raw = """{"t":"fields","nonce":"doc-rogue","state":{"url":"https://example.org/login","username":true,"password":true,"asks":true}}""",
            sourceOrigin = "https://example.org",
            isMainFrame = true,
            committedUrl = "https://example.org/login",
            reply = staleReplies::add,
        )
        assertNull(rogueEvent)

        assertFalse(session.fill("https://other.org", "alice", "secret", "https://example.org/login"))
        assertFalse(session.fill("https://example.org", "alice", "secret", "https://other.org/login"))
        assertTrue(firstReplies.isEmpty())

        assertTrue(session.fill("https://example.org", "alice", "secret", "https://example.org/login"))
        assertEquals(
            listOf("""{"t":"fill","nonce":"doc-1","origin":"https://example.org","username":"alice","password":"secret"}"""),
            firstReplies,
        )
        assertTrue(staleReplies.isEmpty())

        val sentEvent = session.onMessage(
            raw = """{"t":"sent","nonce":"doc-1","origin":"https://example.org","username":"alice","password":"secret"}""",
            sourceOrigin = "https://example.org",
            isMainFrame = true,
            committedUrl = "https://example.org/login",
            reply = firstReplies::add,
        )
        assertEquals(
            LoginBridgeEvent.Sent("https://example.org/login", "https://example.org", "alice", "secret"),
            sentEvent,
        )

        session.onNewDocument()
        assertFalse(session.fill("https://example.org", "alice", "secret", "https://example.org/login"))

        val secondEvent = session.onMessage(
            raw = """{"t":"fields","nonce":"doc-2","state":{"url":"https://example.org/step2","username":false,"password":true,"asks":true}}""",
            sourceOrigin = "https://example.org",
            isMainFrame = true,
            committedUrl = "https://example.org/step2",
            reply = nextReplies::add,
        )
        assertEquals(
            LoginBridgeEvent.Fields("https://example.org/step2", false, true, true),
            secondEvent,
        )

        assertNull(
            session.onMessage(
                raw = """{"t":"sent","nonce":"doc-1","origin":"https://example.org","username":"alice","password":"old"}""",
                sourceOrigin = "https://example.org",
                isMainFrame = true,
                committedUrl = "https://example.org/step2",
                reply = firstReplies::add,
            ),
        )

        assertTrue(session.fill("https://example.org", "alice", "secret", "https://example.org/step2"))
        assertEquals(
            listOf("""{"t":"fill","nonce":"doc-2","origin":"https://example.org","username":"alice","password":"secret"}"""),
            nextReplies,
        )

        session.detach()
        assertFalse(session.fill("https://example.org", "alice", "secret", "https://example.org/step2"))
    }
}
