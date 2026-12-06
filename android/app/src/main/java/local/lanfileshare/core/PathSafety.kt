package local.lanfileshare.core

/** Receiver-side filename checks and collision-free naming. Never overwrites. */
internal object PathSafety {
    private val WINDOWS_RESERVED = setOf(
        "CON", "PRN", "AUX", "NUL",
        "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9",
        "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    )
    private const val MAX_BYTES = 255
    private const val PAREN_NUMBER_LIMIT = 1000

    fun isValidFileName(name: String): Boolean {
        if (name.isEmpty() || name.length > MAX_BYTES) return false
        val utf8 = name.toByteArray(Charsets.UTF_8)
        if (utf8.size > MAX_BYTES || utf8.toString(Charsets.UTF_8) != name) return false
        if (name == "." || name == "..") return false
        if (name.first() == ' ' || name.last() == ' ' || name.last() == '.') return false
        if (name.any { it == '/' || it == '\\' || it.code < 0x20 || it.code == 0x7f }) return false
        val base = name.substringBefore('.').uppercase()
        if (base in WINDOWS_RESERVED) return false
        return true
    }

    fun uniqueName(desired: String, existing: Set<String>): String {
        requireArg(isValidFileName(desired), ErrorCode.BAD_REQUEST, "unsafe file name")
        val used = existing.map { it.lowercase() }.toHashSet()
        if (desired.lowercase() !in used) return desired

        val dot = desired.lastIndexOf('.')
        val hasExtension = dot in 1 until desired.length - 1
        val base = if (hasExtension) desired.substring(0, dot) else desired
        val extension = if (hasExtension) desired.substring(dot) else ""

        val extensionBytes = extension.toByteArray(Charsets.UTF_8).size

        // Each index produces a different candidate. Only compact numbers that spell a
        // reserved basename can be invalid, so allow one extra attempt per reserved name.
        for (index in 1L..(used.size.toLong() + WINDOWS_RESERVED.size + 1)) {
            val suffix = if (index <= PAREN_NUMBER_LIMIT) " ($index)" else "-$index"
            val stem = prefixWithinBytes(base, MAX_BYTES - suffix.length - extensionBytes)
            val candidate = if (stem.isNotEmpty()) {
                stem + suffix + extension
            } else {
                val number = index.toString(36)
                // Keep the full extension unless even the compact number cannot fit with it.
                number + prefixWithinBytes(extension, MAX_BYTES - number.length).trimEnd(' ', '.')
            }
            if (isValidFileName(candidate) && candidate.lowercase() !in used) return candidate
        }
        throw CoreException(ErrorCode.DIRECTORY_PUBLISH, "cannot allocate a unique file name")
    }

    private fun prefixWithinBytes(text: String, limit: Int): String {
        var end = 0
        var bytes = 0
        while (end < text.length) {
            val codePoint = text.codePointAt(end)
            bytes += when {
                codePoint < 0x80 -> 1
                codePoint < 0x800 -> 2
                codePoint < 0x10000 -> 3
                else -> 4
            }
            if (bytes > limit) break
            end += Character.charCount(codePoint)
        }
        return text.substring(0, end)
    }
}
