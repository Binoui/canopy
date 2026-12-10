package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class LocalNetworkHostTest {
    @Test
    fun allowsLoopbackPrivateLinkLocalUlaAndLocalDomains() {
        val allowedUrls = listOf(
            "https://localhost:8443/app",
            "https://dev.localhost/login",
            "https://localhost./",
            "https://printer.local/",
            "https://nas.home.local:5001/",
            "https://box.local./",
            "https://127.0.0.1:8443/",
            "https://127.255.255.254/",
            "https://10.0.0.1/",
            "https://10.255.255.254:9443/",
            "https://172.16.0.1/",
            "https://172.31.255.254/",
            "https://192.168.0.1/",
            "https://192.168.1.42:8080/",
            "https://169.254.1.10/",
            "https://[::1]:8443/",
            "https://[fc00::1]/",
            "https://[fd12:3456:789a::1]:8443/",
            "https://[fe80::1]/",
            "https://[::ffff:192.168.1.1]/",
            "https://[::ffff:127.0.0.1]/",
            "https://[::ffff:10.0.0.5]/",
        )
        for (url in allowedUrls) {
            assertTrue("Expected local/private URL to be allowed: $url", isLocalOrPrivateUrl(url))
        }
        assertTrue(isLocalOrPrivateHost("fe80::1%eth0"))
    }

    @Test
    fun rejectsPublicAndMalformedHosts() {
        val rejectedUrls = listOf(
            null,
            "",
            "   ",
            "not a url",
            "https://example.com/",
            "https://google.com:443/",
            "https://notlocalhost/",
            "https://localhost.example.com/",
            "https://local/",
            "https://.local/",
            "https://foo.local../",
            "https://my.local.example.com/",
            "https://8.8.8.8/",
            "https://1.1.1.1/",
            "https://172.15.255.255/",
            "https://172.32.0.1/",
            "https://192.167.1.1/",
            "https://192.169.1.1/",
            "https://169.253.1.1/",
            "https://100.64.0.1/",
            "https://0.0.0.0/",
            "https://010.0.0.1/",
            "https://[2001:4860:4860::8888]/",
            "https://[2606:4700::1111]/",
            "https://[::]/",
            "https://[::ffff:8.8.8.8]/",
        )
        for (url in rejectedUrls) {
            assertFalse("Expected public/invalid URL to be rejected: $url", isLocalOrPrivateUrl(url))
        }
    }

    @Test
    fun classifiesMainFrameVsSubresourceSslErrors() {
        assertEquals(
            SslErrorAction.PROMPT_LOCAL_BYPASS,
            classifySslError("https://192.168.1.1:8443/login", "https://192.168.1.1:8443/"),
        )
        assertEquals(
            SslErrorAction.PROMPT_LOCAL_BYPASS,
            classifySslError("https://localhost/", "https://LOCALHOST:443/app#section"),
        )
        assertEquals(
            SslErrorAction.PROMPT_LOCAL_BYPASS,
            classifySslError("https://[::1]:8443/", "https://[::1]:8443/dashboard"),
        )

        assertEquals(
            SslErrorAction.SILENT_CANCEL,
            classifySslError("https://192.168.1.1/pixel.png", "https://example.com/"),
        )
        assertEquals(
            SslErrorAction.SILENT_CANCEL,
            classifySslError("https://192.168.1.2/api", "https://192.168.1.1/"),
        )
        assertEquals(
            SslErrorAction.SILENT_CANCEL,
            classifySslError("https://192.168.1.1:9443/api", "https://192.168.1.1:8443/"),
        )
        assertEquals(
            SslErrorAction.SILENT_CANCEL,
            classifySslError("https://192.168.1.1/secret.png", "http://192.168.1.1/"),
        )
        assertEquals(
            SslErrorAction.SILENT_CANCEL,
            classifySslError("https://expired.badssl.com/a.png", "https://example.com/"),
        )
        assertEquals(
            SslErrorAction.SILENT_CANCEL,
            classifySslError("https://192.168.1.1/", null),
        )

        assertEquals(
            SslErrorAction.FAIL_PAGE,
            classifySslError("https://expired.badssl.com/", "https://expired.badssl.com/"),
        )
    }
}
