package dev.binoui.canopy

import android.Manifest
import android.net.Uri
import android.webkit.PermissionRequest
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.ViewKey

class PageRequestsTest {
    private class FakeActivityPort(
        private val pregranted: MutableSet<String> = mutableSetOf(),
    ) : ActivityPort {
        val canceledKeys = mutableListOf<String>()
        val fileRequests = linkedMapOf<String, (Array<Uri>?) -> Unit>()
        val permissionRequests = linkedMapOf<String, Pair<List<String>, (Set<String>) -> Unit>>()

        override fun granted(permission: String): Boolean = permission in pregranted

        override fun requestPermissions(
            requestKey: String,
            permissions: List<String>,
            answer: (Set<String>) -> Unit,
        ) {
            permissionRequests[requestKey] = permissions to answer
        }

        override fun pickFiles(
            requestKey: String,
            order: FileOrder,
            answer: (Array<Uri>?) -> Unit,
        ) {
            fileRequests[requestKey] = answer
        }

        override fun cancelRequest(requestKey: String) {
            canceledKeys.add(requestKey)
        }
    }

    @Test
    fun onceRunsCallbackAtMostOnce() {
        val seen = mutableListOf<Int>()
        val once = Once<Int> { seen.add(it) }

        assertTrue(once.finish(1))
        assertFalse(once.finish(2))
        assertEquals(listOf(1), seen)
    }

    @Test
    fun normalizeAcceptTypesMapsExtensionsDeduplicatesAndHandlesWildcard() {
        val mapper: (String) -> String? = { ext ->
            when (ext) {
                "jpg" -> "image/jpeg"
                "pdf" -> "application/pdf"
                else -> null
            }
        }

        assertEquals(
            listOf("image/png", "image/jpeg", "application/pdf"),
            normalizeAcceptTypes(arrayOf(" image/png , .JPG ", ".pdf", "image/png", "invalid", ".unknown"), mapper),
        )
        assertEquals(
            emptyList<String>(),
            normalizeAcceptTypes(arrayOf("image/png", "*/*"), mapper),
        )
        assertEquals(
            emptyList<String>(),
            normalizeAcceptTypes(arrayOf("", "   ", ".unknown"), mapper),
        )
    }

    @Test
    fun filterSelectedUrisKeepsExternalContentUrisAndRejectsPrivateAndFileUris() {
        val uris = listOf(
            "content://com.android.providers.media.documents/document/image%3A1",
            "file:///data/data/dev.binoui.canopy.debug/files/forest.sqlite3",
            "content://dev.binoui.canopy.debug/files/secret",
            "content://dev.binoui.canopy.debug.fileprovider/cache/a.png",
            "content://com.android.providers.downloads.documents/document/42",
            "content://com.android.providers.media.documents/document/image%3A1",
            "content:///missing-authority",
            "https://example.org/file.png",
        )

        assertEquals(
            listOf(
                "content://com.android.providers.media.documents/document/image%3A1",
                "content://com.android.providers.downloads.documents/document/42",
            ),
            filterSelectedUris(uris, "dev.binoui.canopy.debug"),
        )
    }

    @Test
    fun fileChooserReplacementCancelsOldKeyAndIgnoresStaleOutOfOrderResult() {
        val port = FakeActivityPort()
        val view = ViewKey(1uL)
        val requests = PageRequests(port, isVisible = { it == view }, publish = {})

        val firstResults = mutableListOf<Array<Uri>?>()
        val secondResults = mutableListOf<Array<Uri>?>()

        assertTrue(requests.openFileChooser(view, FileOrder(listOf("image/png"), false)) { firstResults.add(it) })
        val firstKey = port.fileRequests.keys.single()

        assertTrue(requests.openFileChooser(view, FileOrder(listOf("application/pdf"), true)) { secondResults.add(it) })
        val secondKey = port.fileRequests.keys.last()

        assertEquals(listOf(firstKey), port.canceledKeys)
        assertEquals(1, firstResults.size)
        assertNull(firstResults.single())
        assertTrue(secondResults.isEmpty())

        val staleSelection = emptyArray<Uri>()
        port.fileRequests.getValue(firstKey)(staleSelection)
        assertEquals(1, firstResults.size)
        assertTrue(secondResults.isEmpty())

        val freshSelection = emptyArray<Uri>()
        port.fileRequests.getValue(secondKey)(freshSelection)
        assertEquals(1, secondResults.size)
        assertTrue(secondResults.single() === freshSelection)
    }

    @Test
    fun fileChooserRejectsNonVisibleView() {
        val port = FakeActivityPort()
        val requests = PageRequests(port, isVisible = { false }, publish = {})
        val results = mutableListOf<Array<Uri>?>()

        // WebChromeClient.onShowFileChooser requires returning true after canceling via onReceiveValue(null),
        // otherwise Chromium invokes the callback a second time and throws IllegalStateException.
        assertTrue(requests.openFileChooser(ViewKey(2uL), FileOrder(emptyList(), false)) { results.add(it) })
        assertEquals(1, results.size)
        assertNull(results.single())
        assertTrue(port.fileRequests.isEmpty())
    }

    @Test
    fun mediaPromptDenyCallsDenyOnce() {
        val port = FakeActivityPort()
        val view = ViewKey(1uL)
        var published: SitePrompt? = null
        val requests = PageRequests(port, isVisible = { it == view }, publish = { published = it })

        var granted: Array<String>? = null
        var denies = 0
        requests.requestMedia(
            view = view,
            origin = "https://meet.example.org",
            resources = setOf(PermissionRequest.RESOURCE_VIDEO_CAPTURE),
            grant = { granted = it },
            deny = { denies++ },
        )

        val prompt = published as SitePrompt.Media
        assertTrue(prompt.camera)
        assertFalse(prompt.microphone)

        requests.answer(prompt.id, allow = false)
        requests.answer(prompt.id, allow = false)

        assertNull(granted)
        assertEquals(1, denies)
        assertNull(published)
        assertTrue(port.permissionRequests.isEmpty())
    }

    @Test
    fun mediaPromptAllowGrantsOnlyGrantedSubsetOrDeniesWhenEmpty() {
        val port = FakeActivityPort()
        val view = ViewKey(1uL)
        var published: SitePrompt? = null
        val requests = PageRequests(port, isVisible = { it == view }, publish = { published = it })

        var granted: Array<String>? = null
        var denies = 0
        requests.requestMedia(
            view = view,
            origin = "https://call.example.org",
            resources = setOf(
                PermissionRequest.RESOURCE_VIDEO_CAPTURE,
                PermissionRequest.RESOURCE_AUDIO_CAPTURE,
                "android.webkit.resource.UNKNOWN_FUTURE",
            ),
            grant = { granted = it },
            deny = { denies++ },
        )

        val prompt = published as SitePrompt.Media
        requests.answer(prompt.id, allow = true)
        assertNull(published)

        val (requestedPerms, reply) = port.permissionRequests.values.single()
        assertEquals(listOf(Manifest.permission.CAMERA, Manifest.permission.RECORD_AUDIO), requestedPerms)

        reply(setOf(Manifest.permission.RECORD_AUDIO))
        assertArrayEquals(arrayOf(PermissionRequest.RESOURCE_AUDIO_CAPTURE), granted)
        assertEquals(0, denies)

        var secondGranted: Array<String>? = null
        var secondDenies = 0
        requests.requestMedia(
            view = view,
            origin = "https://video.example.org",
            resources = setOf(PermissionRequest.RESOURCE_VIDEO_CAPTURE),
            grant = { secondGranted = it },
            deny = { secondDenies++ },
        )
        val secondPrompt = published as SitePrompt.Media
        requests.answer(secondPrompt.id, allow = true)
        port.permissionRequests.values.last().second(emptySet())

        assertNull(secondGranted)
        assertEquals(1, secondDenies)
    }

    @Test
    fun mediaPromptMidiAndProtectedMediaGrantWithoutRuntimePermissionAndIgnoreUnknown() {
        val port = FakeActivityPort()
        val view = ViewKey(1uL)
        var published: SitePrompt? = null
        val requests = PageRequests(port, isVisible = { it == view }, publish = { published = it })

        var unknownDenies = 0
        requests.requestMedia(
            view = view,
            origin = "https://unknown.example.org",
            resources = setOf("android.webkit.resource.CUSTOM"),
            grant = { throw AssertionError("unexpected grant") },
            deny = { unknownDenies++ },
        )
        assertEquals(1, unknownDenies)
        assertNull(published)

        var granted: Array<String>? = null
        requests.requestMedia(
            view = view,
            origin = "https://synth.example.org",
            resources = setOf(
                PermissionRequest.RESOURCE_MIDI_SYSEX,
                PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID,
                "android.webkit.resource.CUSTOM",
            ),
            grant = { granted = it },
            deny = { throw AssertionError("unexpected deny") },
        )
        val prompt = published as SitePrompt.Media
        assertTrue(prompt.other)
        requests.answer(prompt.id, allow = true)

        assertTrue(port.permissionRequests.isEmpty())
        assertArrayEquals(
            arrayOf(PermissionRequest.RESOURCE_MIDI_SYSEX, PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID),
            granted,
        )
    }

    @Test
    fun cancelMediaDropsPromptWithoutInvokingCallback() {
        val port = FakeActivityPort()
        val view = ViewKey(1uL)
        var published: SitePrompt? = null
        val requests = PageRequests(port, isVisible = { it == view }, publish = { published = it })

        requests.requestMedia(
            view = view,
            origin = "https://cam.example.org",
            resources = setOf(PermissionRequest.RESOURCE_VIDEO_CAPTURE),
            grant = { throw AssertionError("grant must not run after cancel") },
            deny = { throw AssertionError("deny must not run after cancel") },
        )
        val prompt = published as SitePrompt.Media
        requests.answer(prompt.id, allow = true)
        val runtimeKey = port.permissionRequests.keys.single()

        requests.cancelMedia("https://cam.example.org")
        port.permissionRequests.getValue(runtimeKey).second(setOf(Manifest.permission.CAMERA))

        assertEquals(listOf(runtimeKey), port.canceledKeys)
        assertNull(published)
    }

    @Test
    fun locationPromptAllowsApproximateLocationAndSupportsCancel() {
        val port = FakeActivityPort()
        val view = ViewKey(1uL)
        var published: SitePrompt? = null
        val requests = PageRequests(port, isVisible = { it == view }, publish = { published = it })

        var answer: Boolean? = null
        requests.requestLocation(view, "https://maps.example.org") { answer = it }
        val prompt = published as SitePrompt.Location
        requests.answer(prompt.id, allow = true)

        val (perms, reply) = port.permissionRequests.values.single()
        assertEquals(
            listOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION),
            perms,
        )
        reply(setOf(Manifest.permission.ACCESS_COARSE_LOCATION))
        assertEquals(true, answer)

        requests.requestLocation(view, "https://weather.example.org") {
            throw AssertionError("callback must not run after cancelLocation")
        }
        assertNotNull(published)
        requests.cancelLocation()
        assertNull(published)
    }

    @Test
    fun retireAndCloseCompleteAllPendingRequestsExactlyOnce() {
        val port = FakeActivityPort()
        val viewA = ViewKey(1uL)
        val viewB = ViewKey(2uL)
        var published: SitePrompt? = null
        val requests = PageRequests(port, isVisible = { true }, publish = { published = it })

        var fileACount = 0
        var fileBCount = 0
        var mediaADenies = 0
        var locBAnswers = mutableListOf<Boolean>()

        requests.openFileChooser(viewA, FileOrder(emptyList(), false)) {
            assertNull(it)
            fileACount++
        }
        requests.openFileChooser(viewB, FileOrder(emptyList(), false)) {
            assertNull(it)
            fileBCount++
        }
        requests.requestMedia(
            view = viewA,
            origin = "https://a.example.org",
            resources = setOf(PermissionRequest.RESOURCE_VIDEO_CAPTURE),
            grant = { throw AssertionError("unexpected grant") },
            deny = { mediaADenies++ },
        )
        requests.requestLocation(viewB, "https://b.example.org") { locBAnswers.add(it) }

        requests.retire(viewA)
        assertEquals(1, fileACount)
        assertEquals(1, mediaADenies)
        assertEquals(0, fileBCount)
        assertTrue(locBAnswers.isEmpty())
        assertTrue(published is SitePrompt.Location)

        requests.close()
        requests.close()
        assertEquals(1, fileACount)
        assertEquals(1, fileBCount)
        assertEquals(1, mediaADenies)
        assertEquals(listOf(false), locBAnswers)
        assertNull(published)
    }
}
