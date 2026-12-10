package dev.binoui.canopy

import java.net.URI
import java.net.URISyntaxException
import java.util.Locale

internal enum class SslErrorAction {
    SILENT_CANCEL,
    FAIL_PAGE,
    PROMPT_LOCAL_BYPASS,
}

internal fun isSameHttpsOrigin(firstUrl: String?, secondUrl: String?): Boolean {
    val first = parseHttpsOrigin(firstUrl) ?: return false
    val second = parseHttpsOrigin(secondUrl) ?: return false
    return first == second
}

internal fun classifySslError(errorUrl: String?, mainFrameUrl: String?): SslErrorAction {
    if (!isSameHttpsOrigin(errorUrl, mainFrameUrl)) {
        return SslErrorAction.SILENT_CANCEL
    }
    return if (isLocalOrPrivateUrl(errorUrl)) {
        SslErrorAction.PROMPT_LOCAL_BYPASS
    } else {
        SslErrorAction.FAIL_PAGE
    }
}

private data class HttpsOrigin(
    val host: String,
    val port: Int,
)

private fun parseHttpsOrigin(url: String?): HttpsOrigin? {
    val raw = url?.trim()
    if (raw.isNullOrEmpty()) return null
    val uri = try {
        URI(raw)
    } catch (_: URISyntaxException) {
        return null
    }
    if (!uri.scheme.equals("https", ignoreCase = true)) return null
    val host = uri.host?.trim()?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() } ?: return null
    val port = if (uri.port > 0) uri.port else 443
    return HttpsOrigin(host, port)
}

internal fun extractHostFromUrl(url: String?): String? {
    val raw = url?.trim()
    if (raw.isNullOrEmpty()) return null
    val uri = try {
        URI(raw)
    } catch (_: URISyntaxException) {
        return null
    }
    return uri.host?.takeIf { it.isNotBlank() }
}

internal fun isLocalOrPrivateUrl(url: String?): Boolean =
    isLocalOrPrivateHost(extractHostFromUrl(url))

internal fun isLocalOrPrivateHost(rawHost: String?): Boolean {
    val trimmed = rawHost?.trim()?.lowercase(Locale.ROOT)
    if (trimmed.isNullOrEmpty()) return false

    if (trimmed.startsWith("[") && trimmed.endsWith("]")) {
        return isLocalOrPrivateIpv6(trimmed.substring(1, trimmed.length - 1))
    }
    if (trimmed.contains(':')) {
        return isLocalOrPrivateIpv6(trimmed)
    }

    val normalized = if (trimmed.endsWith('.')) {
        val stripped = trimmed.dropLast(1)
        if (stripped.isEmpty() || stripped.endsWith('.')) return false
        stripped
    } else {
        trimmed
    }

    if (normalized == "localhost" || normalized.endsWith(".localhost")) {
        return isValidDomainLabels(normalized)
    }
    if (normalized.endsWith(".local") && normalized.length > ".local".length) {
        return isValidDomainLabels(normalized)
    }

    val ipv4 = parseIpv4(normalized) ?: return false
    return isLocalOrPrivateIpv4(ipv4)
}

private fun isValidDomainLabels(host: String): Boolean {
    val labels = host.split('.')
    if (labels.isEmpty()) return false
    for (label in labels) {
        if (label.isEmpty() || label.length > 63) return false
        if (label.first() == '-' || label.last() == '-') return false
        if (!label.all { it in 'a'..'z' || it in '0'..'9' || it == '-' }) return false
    }
    return true
}

private fun parseIpv4(text: String): ByteArray? {
    val parts = text.split('.')
    if (parts.size != 4) return null
    val bytes = ByteArray(4)
    for (i in 0 until 4) {
        val part = parts[i]
        if (part.isEmpty() || part.length > 3) return null
        if (part.length > 1 && part[0] == '0') return null
        if (!part.all { it in '0'..'9' }) return null
        val value = part.toIntOrNull() ?: return null
        if (value !in 0..255) return null
        bytes[i] = value.toByte()
    }
    return bytes
}

private fun isLocalOrPrivateIpv4(bytes: ByteArray): Boolean {
    val a = bytes[0].toInt() and 0xFF
    val b = bytes[1].toInt() and 0xFF
    return when {
        a == 127 -> true
        a == 10 -> true
        a == 172 && b in 16..31 -> true
        a == 192 && b == 168 -> true
        a == 169 && b == 254 -> true
        else -> false
    }
}

private fun isLocalOrPrivateIpv6(raw: String): Boolean {
    val withoutZone = raw.substringBefore('%')
    val bytes = parseIpv6(withoutZone) ?: return false
    if (isIpv6Loopback(bytes)) return true
    val b0 = bytes[0].toInt() and 0xFF
    val b1 = bytes[1].toInt() and 0xFF
    if ((b0 and 0xFE) == 0xFC) return true
    if (b0 == 0xFE && (b1 and 0xC0) == 0x80) return true
    if (isIpv4MappedIpv6(bytes)) {
        return isLocalOrPrivateIpv4(bytes.copyOfRange(12, 16))
    }
    return false
}

private fun isIpv6Loopback(bytes: ByteArray): Boolean {
    for (i in 0 until 15) {
        if (bytes[i].toInt() != 0) return false
    }
    return bytes[15].toInt() == 1
}

private fun isIpv4MappedIpv6(bytes: ByteArray): Boolean {
    for (i in 0 until 10) {
        if (bytes[i].toInt() != 0) return false
    }
    return (bytes[10].toInt() and 0xFF) == 0xFF && (bytes[11].toInt() and 0xFF) == 0xFF
}

private fun parseIpv6(text: String): ByteArray? {
    if (text.isEmpty()) return null
    val doubleColon = text.indexOf("::")
    if (doubleColon >= 0 && text.indexOf("::", doubleColon + 2) >= 0) return null

    val headGroups: List<Int>
    val tailGroups: List<Int>
    if (doubleColon >= 0) {
        val headText = text.substring(0, doubleColon)
        val tailText = text.substring(doubleColon + 2)
        headGroups = if (headText.isEmpty()) emptyList() else parseIpv6Groups(headText, allowIpv4Tail = false) ?: return null
        tailGroups = if (tailText.isEmpty()) emptyList() else parseIpv6Groups(tailText, allowIpv4Tail = true) ?: return null
        if (headGroups.size + tailGroups.size >= 8) return null
    } else {
        headGroups = parseIpv6Groups(text, allowIpv4Tail = true) ?: return null
        tailGroups = emptyList()
        if (headGroups.size != 8) return null
    }

    val zeros = 8 - headGroups.size - tailGroups.size
    val bytes = ByteArray(16)
    var index = 0
    for (group in headGroups) {
        bytes[index++] = (group ushr 8).toByte()
        bytes[index++] = (group and 0xFF).toByte()
    }
    index += zeros * 2
    for (group in tailGroups) {
        bytes[index++] = (group ushr 8).toByte()
        bytes[index++] = (group and 0xFF).toByte()
    }
    return bytes
}

private fun parseIpv6Groups(segment: String, allowIpv4Tail: Boolean): List<Int>? {
    val parts = segment.split(':')
    val groups = ArrayList<Int>(parts.size + 1)
    for (i in parts.indices) {
        val part = parts[i]
        if (part.isEmpty()) return null
        if (part.contains('.')) {
            if (!allowIpv4Tail || i != parts.lastIndex) return null
            val ipv4 = parseIpv4(part) ?: return null
            val hi = ((ipv4[0].toInt() and 0xFF) shl 8) or (ipv4[1].toInt() and 0xFF)
            val lo = ((ipv4[2].toInt() and 0xFF) shl 8) or (ipv4[3].toInt() and 0xFF)
            groups.add(hi)
            groups.add(lo)
        } else {
            if (part.length > 4) return null
            val value = part.toIntOrNull(16) ?: return null
            if (value !in 0..0xFFFF) return null
            groups.add(value)
        }
    }
    return groups
}
