package dev.binoui.canopy

import android.webkit.WebView
import androidx.annotation.MainThread
import androidx.webkit.JavaScriptExecutionWorld
import androidx.webkit.ScriptHandler
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.net.URI
import java.net.URISyntaxException
import java.util.Locale

internal const val LOGIN_BRIDGE_NAME = "canopyLoginBridge"
internal const val LOGIN_EXECUTION_WORLD = "canopy-logins-v1"

private const val MAX_BRIDGE_MESSAGE_CHARS = 16_384
private const val MAX_NONCE_CHARS = 128
private const val MAX_CREDENTIAL_CHARS = 4_096
private val ALLOWED_ORIGIN_RULES = setOf("*")

internal enum class LoginBridgeMode {
    ISOLATED_WORLD,
    PAGE_WORLD_FALLBACK,
    UNSUPPORTED,
}

internal sealed interface LoginBridgeMessage {
    val nonce: String

    data class Fields(
        override val nonce: String,
        val url: String,
        val username: Boolean,
        val password: Boolean,
        val asksPassword: Boolean,
    ) : LoginBridgeMessage

    data class Sent(
        override val nonce: String,
        val origin: String,
        val username: String,
        val password: String,
    ) : LoginBridgeMessage
}

internal sealed interface LoginBridgeEvent {
    data class Fields(
        val committedUrl: String,
        val username: Boolean,
        val password: Boolean,
        val asksPassword: Boolean,
    ) : LoginBridgeEvent

    data class Sent(
        val committedUrl: String,
        val origin: String,
        val username: String,
        val password: String,
    ) : LoginBridgeEvent
}

internal fun canonicalWebOrigin(url: String?): String? {
    val raw = url?.trim()
    if (raw.isNullOrEmpty() || raw.equals("null", ignoreCase = true)) return null
    val uri = try {
        URI(raw)
    } catch (_: URISyntaxException) {
        return null
    }
    val scheme = uri.scheme?.lowercase(Locale.ROOT) ?: return null
    if (scheme != "http" && scheme != "https") return null
    val host = uri.host?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() } ?: return null
    val port = uri.port
    val defaultPort = if (scheme == "http") 80 else 443
    return if (port > 0 && port != defaultPort) {
        "$scheme://$host:$port"
    } else {
        "$scheme://$host"
    }
}

internal fun parseLoginBridgeMessage(raw: String?): LoginBridgeMessage? {
    if (raw.isNullOrEmpty() || raw.length > MAX_BRIDGE_MESSAGE_CHARS) return null
    val obj = JsonReader(raw).parseObject() ?: return null
    val type = obj["t"] as? String ?: return null
    val nonce = (obj["nonce"] as? String)?.takeIf { it.isNotEmpty() && it.length <= MAX_NONCE_CHARS } ?: return null
    return when (type) {
        "fields" -> {
            val state = obj["state"] as? Map<*, *> ?: return null
            val url = state["url"] as? String ?: return null
            val username = state["username"] as? Boolean ?: return null
            val password = state["password"] as? Boolean ?: return null
            val asks = state["asks"] as? Boolean ?: return null
            LoginBridgeMessage.Fields(
                nonce = nonce,
                url = url,
                username = username,
                password = password,
                asksPassword = asks,
            )
        }
        "sent" -> {
            val origin = obj["origin"] as? String ?: return null
            val username = obj["username"] as? String ?: return null
            val password = obj["password"] as? String ?: return null
            LoginBridgeMessage.Sent(
                nonce = nonce,
                origin = origin,
                username = username,
                password = password,
            )
        }
        else -> null
    }
}

internal fun formatFillEnvelope(
    nonce: String,
    origin: String,
    username: String,
    password: String,
): String = buildString(64 + nonce.length + origin.length + username.length + password.length) {
    append("{\"t\":\"fill\",\"nonce\":")
    appendJsonString(this, nonce)
    append(",\"origin\":")
    appendJsonString(this, origin)
    append(",\"username\":")
    appendJsonString(this, username)
    append(",\"password\":")
    appendJsonString(this, password)
    append('}')
}

internal class LoginBridgeSession {
    private data class BoundDocument(
        val generation: Long,
        val origin: String,
        val nonce: String,
        val reply: (String) -> Unit,
    )

    private var generation = 0L
    private var activeDocument: BoundDocument? = null

    fun onNewDocument() {
        generation++
        activeDocument = null
    }

    fun onMessage(
        raw: String?,
        sourceOrigin: String?,
        isMainFrame: Boolean,
        committedUrl: String?,
        reply: (String) -> Unit,
    ): LoginBridgeEvent? {
        if (!isMainFrame) return null
        val committed = committedUrl ?: return null
        val expectedOrigin = canonicalWebOrigin(committed) ?: return null
        val senderOrigin = canonicalWebOrigin(sourceOrigin) ?: return null
        if (senderOrigin != expectedOrigin) return null
        val message = parseLoginBridgeMessage(raw) ?: return null

        val event = when (message) {
            is LoginBridgeMessage.Fields -> {
                if (canonicalWebOrigin(message.url) != expectedOrigin) return null
                LoginBridgeEvent.Fields(
                    committedUrl = committed,
                    username = message.username,
                    password = message.password,
                    asksPassword = message.asksPassword,
                )
            }
            is LoginBridgeMessage.Sent -> {
                if (canonicalWebOrigin(message.origin) != expectedOrigin) return null
                if (message.password.isEmpty() ||
                    message.password.length > MAX_CREDENTIAL_CHARS ||
                    message.username.length > MAX_CREDENTIAL_CHARS
                ) {
                    return null
                }
                LoginBridgeEvent.Sent(
                    committedUrl = committed,
                    origin = expectedOrigin,
                    username = message.username,
                    password = message.password,
                )
            }
        }

        val bound = activeDocument
        if (bound != null && bound.generation == generation && bound.origin == expectedOrigin) {
            if (bound.nonce != message.nonce) return null
            activeDocument = bound.copy(reply = reply)
        } else {
            activeDocument = BoundDocument(generation, expectedOrigin, message.nonce, reply)
        }
        return event
    }

    fun fill(origin: String, username: String, password: String, committedUrl: String?): Boolean {
        val bound = activeDocument ?: return false
        val expectedOrigin = canonicalWebOrigin(committedUrl) ?: return false
        val payloadOrigin = canonicalWebOrigin(origin) ?: return false
        if (bound.generation != generation ||
            bound.origin != expectedOrigin ||
            payloadOrigin != expectedOrigin
        ) {
            return false
        }
        bound.reply(formatFillEnvelope(bound.nonce, payloadOrigin, username, password))
        return true
    }

    fun detach() {
        generation++
        activeDocument = null
    }
}

@MainThread
internal class WebViewLoginBridge(private val script: String) {
    internal class Handle internal constructor(
        val mode: LoginBridgeMode,
        private val committedUrl: () -> String?,
        private val session: LoginBridgeSession,
        private var scriptHandler: ScriptHandler?,
        private var executionWorld: JavaScriptExecutionWorld?,
    ) {
        private var detached = false

        fun onNewDocument() {
            if (!detached) session.onNewDocument()
        }

        fun fill(origin: String, username: String, password: String): Boolean {
            if (detached) return false
            return session.fill(origin, username, password, committedUrl())
        }

        fun detach(webView: WebView) {
            if (detached) return
            detached = true
            session.detach()
            scriptHandler?.remove()
            scriptHandler = null
            val world = executionWorld
            executionWorld = null
            try {
                when (mode) {
                    LoginBridgeMode.ISOLATED_WORLD -> {
                        if (world != null) {
                            WebViewCompat.removeWebMessageListener(webView, world, LOGIN_BRIDGE_NAME)
                        }
                    }
                    LoginBridgeMode.PAGE_WORLD_FALLBACK -> {
                        WebViewCompat.removeWebMessageListener(webView, LOGIN_BRIDGE_NAME)
                    }
                    LoginBridgeMode.UNSUPPORTED -> Unit
                }
            } catch (_: UnsupportedOperationException) {
            }
        }
    }

    fun attach(
        webView: WebView,
        committedUrl: () -> String?,
        onFields: (LoginBridgeEvent.Fields) -> Unit,
        onSent: (LoginBridgeEvent.Sent) -> Unit,
    ): Handle {
        val session = LoginBridgeSession()
        val listener = WebViewCompat.WebMessageListener { _, message, sourceOrigin, isMainFrame, replyProxy ->
            val event = session.onMessage(
                raw = message.data,
                sourceOrigin = sourceOrigin.toString(),
                isMainFrame = isMainFrame,
                committedUrl = committedUrl(),
                reply = { payload -> replyProxy.postMessage(payload) },
            ) ?: return@WebMessageListener
            when (event) {
                is LoginBridgeEvent.Fields -> onFields(event)
                is LoginBridgeEvent.Sent -> onSent(event)
            }
        }

        if (WebViewFeature.isFeatureSupported(WebViewFeature.JS_INJECTION_IN_FRAME_AND_WORLD)) {
            var world: JavaScriptExecutionWorld? = null
            var listenerAdded = false
            try {
                val isolated = WebViewCompat.getExecutionWorld(webView, LOGIN_EXECUTION_WORLD)
                world = isolated
                WebViewCompat.addWebMessageListener(
                    webView,
                    LOGIN_BRIDGE_NAME,
                    ALLOWED_ORIGIN_RULES,
                    isolated,
                    listener,
                )
                listenerAdded = true
                val handler = WebViewCompat.addJavaScriptOnEvent(
                    webView,
                    script,
                    WebViewCompat.INJECTION_EVENT_DOCUMENT_START,
                    ALLOWED_ORIGIN_RULES,
                    isolated,
                )
                return Handle(
                    mode = LoginBridgeMode.ISOLATED_WORLD,
                    committedUrl = committedUrl,
                    session = session,
                    scriptHandler = handler,
                    executionWorld = isolated,
                )
            } catch (_: UnsupportedOperationException) {
                if (listenerAdded && world != null) {
                    try {
                        WebViewCompat.removeWebMessageListener(webView, world, LOGIN_BRIDGE_NAME)
                    } catch (_: UnsupportedOperationException) {
                    }
                }
            }
        }

        if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT) &&
            WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)
        ) {
            var listenerAdded = false
            try {
                WebViewCompat.addWebMessageListener(
                    webView,
                    LOGIN_BRIDGE_NAME,
                    ALLOWED_ORIGIN_RULES,
                    listener,
                )
                listenerAdded = true
                val handler = WebViewCompat.addDocumentStartJavaScript(
                    webView,
                    script,
                    ALLOWED_ORIGIN_RULES,
                )
                return Handle(
                    mode = LoginBridgeMode.PAGE_WORLD_FALLBACK,
                    committedUrl = committedUrl,
                    session = session,
                    scriptHandler = handler,
                    executionWorld = null,
                )
            } catch (_: UnsupportedOperationException) {
                if (listenerAdded) {
                    try {
                        WebViewCompat.removeWebMessageListener(webView, LOGIN_BRIDGE_NAME)
                    } catch (_: UnsupportedOperationException) {
                    }
                }
            }
        }

        return Handle(
            mode = LoginBridgeMode.UNSUPPORTED,
            committedUrl = committedUrl,
            session = session,
            scriptHandler = null,
            executionWorld = null,
        )
    }
}

private fun appendJsonString(out: StringBuilder, value: String) {
    out.append('"')
    for (ch in value) {
        when (ch) {
            '"' -> out.append("\\\"")
            '\\' -> out.append("\\\\")
            '\b' -> out.append("\\b")
            '\u000C' -> out.append("\\f")
            '\n' -> out.append("\\n")
            '\r' -> out.append("\\r")
            '\t' -> out.append("\\t")
            '\u2028' -> out.append("\\u2028")
            '\u2029' -> out.append("\\u2029")
            else -> if (ch.code < 0x20) {
                out.append("\\u")
                out.append(ch.code.toString(16).padStart(4, '0'))
            } else {
                out.append(ch)
            }
        }
    }
    out.append('"')
}

private class JsonReader(private val text: String) {
    private var index = 0

    fun parseObject(): Map<String, Any?>? {
        skipWhitespace()
        val result = readObject(depth = 0) ?: return null
        skipWhitespace()
        return if (index == text.length) result else null
    }

    private fun readValue(depth: Int): Any? {
        if (depth > 8) return PARSE_ERROR
        skipWhitespace()
        if (index >= text.length) return PARSE_ERROR
        return when (text[index]) {
            '{' -> readObject(depth + 1) ?: PARSE_ERROR
            '[' -> readArray(depth + 1) ?: PARSE_ERROR
            '"' -> readString() ?: PARSE_ERROR
            't' -> if (consumeLiteral("true")) true else PARSE_ERROR
            'f' -> if (consumeLiteral("false")) false else PARSE_ERROR
            'n' -> if (consumeLiteral("null")) null else PARSE_ERROR
            '-', in '0'..'9' -> readNumber() ?: PARSE_ERROR
            else -> PARSE_ERROR
        }
    }

    private fun readObject(depth: Int): Map<String, Any?>? {
        if (depth > 8 || index >= text.length || text[index] != '{') return null
        index++
        skipWhitespace()
        val map = LinkedHashMap<String, Any?>()
        if (index < text.length && text[index] == '}') {
            index++
            return map
        }
        while (index < text.length) {
            skipWhitespace()
            val key = readString() ?: return null
            skipWhitespace()
            if (index >= text.length || text[index] != ':') return null
            index++
            val value = readValue(depth)
            if (value === PARSE_ERROR) return null
            map[key] = value
            skipWhitespace()
            if (index >= text.length) return null
            when (text[index]) {
                ',' -> index++
                '}' -> {
                    index++
                    return map
                }
                else -> return null
            }
        }
        return null
    }

    private fun readArray(depth: Int): List<Any?>? {
        if (depth > 8 || index >= text.length || text[index] != '[') return null
        index++
        skipWhitespace()
        val list = ArrayList<Any?>()
        if (index < text.length && text[index] == ']') {
            index++
            return list
        }
        while (index < text.length) {
            val value = readValue(depth)
            if (value === PARSE_ERROR) return null
            list.add(value)
            skipWhitespace()
            if (index >= text.length) return null
            when (text[index]) {
                ',' -> index++
                ']' -> {
                    index++
                    return list
                }
                else -> return null
            }
        }
        return null
    }

    private fun readString(): String? {
        if (index >= text.length || text[index] != '"') return null
        index++
        val out = StringBuilder()
        while (index < text.length) {
            val ch = text[index++]
            when (ch) {
                '"' -> return out.toString()
                '\\' -> {
                    if (index >= text.length) return null
                    when (val esc = text[index++]) {
                        '"', '\\', '/' -> out.append(esc)
                        'b' -> out.append('\b')
                        'f' -> out.append('\u000C')
                        'n' -> out.append('\n')
                        'r' -> out.append('\r')
                        't' -> out.append('\t')
                        'u' -> {
                            if (index + 4 > text.length) return null
                            val hex = text.substring(index, index + 4)
                            val code = hex.toIntOrNull(16) ?: return null
                            out.append(code.toChar())
                            index += 4
                        }
                        else -> return null
                    }
                }
                else -> {
                    if (ch.code < 0x20) return null
                    out.append(ch)
                }
            }
        }
        return null
    }

    private fun readNumber(): Number? {
        val start = index
        if (index < text.length && text[index] == '-') index++
        if (index >= text.length) return null
        if (text[index] == '0') {
            index++
        } else if (text[index] in '1'..'9') {
            while (index < text.length && text[index] in '0'..'9') index++
        } else {
            return null
        }
        var isFloat = false
        if (index < text.length && text[index] == '.') {
            isFloat = true
            index++
            if (index >= text.length || text[index] !in '0'..'9') return null
            while (index < text.length && text[index] in '0'..'9') index++
        }
        if (index < text.length && (text[index] == 'e' || text[index] == 'E')) {
            isFloat = true
            index++
            if (index < text.length && (text[index] == '+' || text[index] == '-')) index++
            if (index >= text.length || text[index] !in '0'..'9') return null
            while (index < text.length && text[index] in '0'..'9') index++
        }
        val slice = text.substring(start, index)
        return if (isFloat) slice.toDoubleOrNull() else slice.toLongOrNull() ?: slice.toDoubleOrNull()
    }

    private fun consumeLiteral(literal: String): Boolean {
        if (!text.regionMatches(index, literal, 0, literal.length)) return false
        index += literal.length
        return true
    }

    private fun skipWhitespace() {
        while (index < text.length && text[index] in " \t\r\n") index++
    }

    private companion object {
        val PARSE_ERROR = Any()
    }
}
